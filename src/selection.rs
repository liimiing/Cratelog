use super::*;
use catalog::field;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use native::list;

pub struct Selection {
    parent: WeakEntity<Library>,
    data: Value,
    input: Entity<InputState>,
    focus: FocusHandle,
    results: Vec<Value>,
    selected: Option<usize>,
    detail: Value,
    cover: Option<PathBuf>,
    status: String,
    problem: String,
    searching: bool,
    loading: bool,
    cover_loading: bool,
    generation: u64,
    split: f32,
    dragging: bool,
    scroll: ScrollHandle,
    details: ScrollHandle,
    cache: std::collections::HashMap<u64, (Value, Option<PathBuf>)>,
}
fn titles(hit: &Value) -> (&str, &str) {
    let title = hit["title"].as_str().unwrap_or("");
    let (a, b) = title.split_once(" - ").unwrap_or(("", title));
    (a.trim(), b.trim())
}
fn color(score: f64) -> u32 {
    let p = ((score - 0.4) / 0.3).clamp(0., 2.);
    let (a, b, f) = if p <= 1. {
        ([244., 80., 70.], [255., 210., 65.], p)
    } else {
        ([255., 210., 65.], [76., 175., 80.], p - 1.)
    };
    (0..3).fold(0, |n, i| {
        (n << 8) | ((a[i] + (b[i] - a[i]) * f).round() as u32)
    })
}
fn names(v: &Value, k: &str) -> String {
    if !v.is_array() {
        return field(v);
    }
    list(v)
        .iter()
        .map(|x| {
            if x.is_object() {
                field(&x[k])
            } else {
                field(x)
            }
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}
impl Selection {
    pub fn new(
        data: Value,
        parent: WeakEntity<Library>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx).default_value(txt(&data["folder"])));
        cx.subscribe(&input, |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                s.search(cx)
            }
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let mut s = Self {
            parent,
            data,
            input,
            focus,
            results: vec![],
            selected: None,
            detail: Value::Null,
            cover: None,
            status: String::new(),
            problem: String::new(),
            searching: false,
            loading: false,
            cover_loading: false,
            generation: 0,
            split: 0.47,
            dragging: false,
            scroll: ScrollHandle::new(),
            details: ScrollHandle::new(),
            cache: Default::default(),
        };
        s.search(cx);
        s
    }
    fn l(&self, k: &str) -> String {
        txt(&self.data["labels"][k])
    }
    fn search(&mut self, cx: &mut Context<Self>) {
        let q = self.input.read(cx).value().trim().to_owned();
        if self.searching || q.is_empty() {
            return;
        }
        self.generation += 1;
        let ticket = self.generation;
        self.results.clear();
        self.selected = None;
        self.cover = None;
        self.detail = Value::Null;
        self.problem.clear();
        self.searching = true;
        self.loading = false;
        self.cover_loading = false;
        self.status = self.l("searching") + "…";
        self.scroll = ScrollHandle::new();
        cx.notify();
        let path = PathBuf::from(txt(&self.data["path"]));
        let task = cx
            .background_executor()
            .spawn(async move { organizer::results(&path, &q).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.generation != ticket {
                    return;
                }
                s.searching = false;
                match result {
                    Ok(rows) if !rows.is_empty() => {
                        s.status = s
                            .l("found_results")
                            .replace("{count}", &rows.len().to_string());
                        s.results = rows;
                        s.choose(0, cx)
                    }
                    Ok(_) => s.status = s.l("no_results"),
                    Err(e) => {
                        s.status = if e == "Discogs Token" {
                            s.l("configure_token")
                        } else {
                            format!("{} · {e}", s.l("search_failed"))
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.selected == Some(index) || index >= self.results.len() {
            return;
        }
        self.generation += 1;
        let ticket = self.generation;
        self.selected = Some(index);
        self.problem.clear();
        self.cover = None;
        self.detail = Value::Null;
        self.loading = false;
        self.cover_loading = false;
        self.details = ScrollHandle::new();
        cx.notify();
        let hit = self.results[index].clone();
        let Some(id) = hit["id"].as_u64() else { return };
        if let Some((detail, cover)) = self.cache.get(&id) {
            self.detail = detail.clone();
            self.cover = cover.clone();
            return;
        }
        self.loading = true;
        self.cover_loading = true;
        let path = PathBuf::from(txt(&self.data["path"]));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            if !this
                .update(cx, |s, _| s.generation == ticket)
                .unwrap_or(false)
            {
                return;
            }
            let p = path.clone();
            let picture = cx
                .background_executor()
                .spawn(async move { organizer::preview(&p, &hit).ok() });
            let details = cx
                .background_executor()
                .spawn(async move { organizer::details(&path, id).map_err(|e| e.to_string()) });
            let updater = this.clone();
            cx.spawn(async move |cx| {
                let cover = picture.await;
                let _ = updater.update(cx, |s, cx| {
                    if s.generation == ticket {
                        s.cover_loading = false;
                        s.cover = cover;
                        if s.detail.is_object() {
                            s.cache.insert(id, (s.detail.clone(), s.cover.clone()));
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
            let result = details.await;
            let _ = this.update(cx, |s, cx| {
                if s.generation != ticket {
                    return;
                }
                s.loading = false;
                match result {
                    Ok(v) => s.detail = v,
                    Err(e) => s.problem = e,
                }
                if !s.cover_loading && s.detail.is_object() {
                    s.cache.insert(id, (s.detail.clone(), s.cover.clone()));
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn finish(&mut self, action: &str, w: &mut Window, cx: &mut Context<Self>) {
        if action == "cancel" {
            w.remove_window();
            return;
        }
        if action == "re_search" {
            self.search(cx);
            return;
        }
        let mut data = self.data["data"].clone();
        let op = if action == "manual_input" {
            "manual_input"
        } else {
            let Some(id) = self.selected.and_then(|i| self.results[i]["id"].as_u64()) else {
                return;
            };
            data["id"] = json!(id);
            "release_apply"
        };
        if self
            .parent
            .update(cx, |s, _| {
                if flag(&s.state["busy"]) {
                    return false;
                }
                s.send(op, data);
                true
            })
            .unwrap_or(true)
        {
            w.remove_window()
        }
    }
    fn button(&self, k: &'static str, cx: &Context<Self>) -> impl IntoElement {
        let enabled = match k {
            "confirm" => self
                .selected
                .is_some_and(|i| self.results[i]["id"].is_u64()),
            "re_search" => !self.searching,
            _ => true,
        };
        row()
            .id(k)
            .h(px(32.))
            .px_4()
            .rounded_md()
            .justify_center()
            .flex_shrink_0()
            .bg(rgb(if enabled && k == "confirm" {
                0x98521c
            } else {
                0x343b44
            }))
            .child(self.l(k))
            .when(!enabled, |d| d.opacity(0.45))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|r| r.bg(rgb(0x79512f)))
                    .on_click(cx.listener(move |s, _, w, cx| s.finish(k, w, cx)))
            })
    }
    fn columns(&self, index: Option<usize>) -> Div {
        let (a, b, year, score, c) = if let Some(i) = index {
            let hit = &self.results[i];
            let (a, b) = titles(hit);
            let score = num(&hit["_score"]);
            (
                a.to_string(),
                b.to_string(),
                field(&hit["year"]),
                format!("{:.0}%", score * 100.),
                color(score),
            )
        } else {
            (
                self.l("artist"),
                self.l("album_name"),
                self.l("year"),
                "%".into(),
                DIM,
            )
        };
        row()
            .gap_2()
            .w_full()
            .px_2()
            .h(px(30.))
            .text_size(px(13.))
            .child(div().w(relative(0.32)).truncate().child(a))
            .child(div().flex_1().min_w_0().truncate().child(b))
            .child(div().w(px(48.)).truncate().child(year))
            .child(
                div()
                    .w(px(48.))
                    .text_right()
                    .text_color(rgb(c))
                    .child(score),
            )
    }
    fn preview(&self, w: &Window) -> AnyElement {
        let Some(i) = self.selected else {
            return div().into_any_element();
        };
        let h = &self.results[i];
        let r = &self.detail;
        let (artist, album) = titles(h);
        let fallback = |a: String, b: String| if a.is_empty() { b } else { a };
        let rows = [
            (
                "artist_label",
                fallback(names(&r["artists"], "name"), artist.into()),
            ),
            (
                "album_name_label",
                fallback(field(&r["title"]), album.into()),
            ),
            ("year_label", fallback(field(&r["year"]), field(&h["year"]))),
            (
                "label_label",
                fallback(names(&r["labels"], "name"), names(&h["label"], "name")),
            ),
            (
                "catalog_no_label",
                fallback(names(&r["labels"], "catno"), field(&h["catno"])),
            ),
            (
                "style_label",
                fallback(
                    field(&r["styles"]),
                    fallback(field(&h["style"]), field(&h["genre"])),
                ),
            ),
        ];
        let side = px(((f32::from(w.viewport_size().height) - 410.) * 0.55).clamp(88., 200.));
        let picture = if let Some(path) = &self.cover {
            img(path.clone())
                .size(side)
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else {
            if self.cover_loading {
                row()
                    .id("cover-loading")
                    .gap_2()
                    .child(spinner())
                    .child(small(self.l("loading")))
                    .into_any_element()
            } else {
                small(self.l("no_cover")).into_any_element()
            }
        };
        let mut body = col()
            .px_3()
            .py_2()
            .text_size(px(13.))
            .line_height(px(21.))
            .child(row().w_full().h(side).justify_center().child(picture))
            .child(
                row()
                    .justify_center()
                    .gap_3()
                    .py_1()
                    .child(small(field(&h["country"])))
                    .child(small(format!("Discogs · {}", field(&h["id"])))),
            );
        for (key, value) in rows {
            body = body.child(
                row()
                    .items_start()
                    .gap_2()
                    .child(small(self.l(key)).w(px(104.)))
                    .child(div().min_w_0().flex_1().child(value)),
            );
        }
        let info = div()
            .max_h(relative(0.72))
            .id(("metadata", i))
            .overflow_y_scroll()
            .child(body);
        let mut body = col().px_3().gap_1().text_size(px(13.));
        let header = div()
            .px_3()
            .pt_2()
            .border_t_1()
            .border_color(rgb(0x414952))
            .text_color(rgb(ORANGE))
            .child(self.l("tracklist_label"))
            .pb_1();
        if self.loading {
            body = body.child(small(self.l("loading")))
        }
        if !self.problem.is_empty() {
            body = body.child(small(self.problem.clone()))
        }
        for t in list(&r["tracklist"]) {
            body = body.child(
                row()
                    .items_start()
                    .gap_2()
                    .child(small(field(&t["position"])).w(px(48.)))
                    .child(div().flex_1().min_w_0().child(field(&t["title"])))
                    .child(small(field(&t["duration"]))),
            )
        }
        col()
            .size_full()
            .child(info)
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        div()
                            .size_full()
                            .id("tracks")
                            .track_scroll(&self.details)
                            .overflow_y_scroll()
                            .child(body),
                    )
                    .child(Scrollbar::vertical(&self.details).viewport_from_layout()),
            )
            .into_any_element()
    }
}
impl Render for Selection {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(w.viewport_size().width) - 40.;
        let left = (width * self.split).clamp(390., (width - 390.).max(390.));
        let hits = self.results.iter().enumerate().map(|(i, _)| {
            let active = self.selected == Some(i);
            self.columns(Some(i))
                .id(("hit", i))
                .when(flag(&self.data["tips"]), |d| {
                    let title = field(&self.results[i]["title"]);
                    d.tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                })
                .cursor_pointer()
                .flex_shrink_0()
                .bg(rgb(if active {
                    0x754222
                } else if i % 2 == 0 {
                    0x252b31
                } else {
                    0x21272d
                }))
                .when(!active, |d| d.hover(|s| s.bg(rgb(0x38414a))))
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                    s.focus.focus(w, cx);
                    s.choose(i, cx);
                    if e.click_count() == 2 {
                        s.finish("confirm", w, cx)
                    }
                }))
        });
        let left_pane = col()
            .w(px(left))
            .h_full()
            .flex_shrink_0()
            .child(self.columns(None).text_color(rgb(DIM)).bg(rgb(0x30363c)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        col()
                            .size_full()
                            .id("hits")
                            .track_scroll(&self.scroll)
                            .overflow_y_scroll()
                            .children(hits),
                    )
                    .child(Scrollbar::vertical(&self.scroll).viewport_from_layout()),
            );
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(0x252b31))
            .child(self.preview(w));
        col()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(PANEL))
            .text_color(rgb(0xe7e9ec))
            .text_size(px(14.))
            .font_family(if cfg!(windows) {
                "Microsoft YaHei UI"
            } else {
                "PingFang SC"
            })
            .child(
                TitleBar::new()
                    .h(px(38.))
                    .bg(rgb(0x181d21))
                    .border_b_0()
                    .child(
                        div()
                            .px_2()
                            .child(format!("Discogs   ·   {}", self.l("select_album"))),
                    ),
            )
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_2()
                    .child(
                        row().gap_3().child(small(self.l("folder"))).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .id("folder")
                                .text_color(rgb(ORANGE))
                                .cursor_pointer()
                                .child(txt(&self.data["folder"]))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.input.update(cx, |input, cx| {
                                        input.set_value(txt(&s.data["folder"]), w, cx);
                                        input.focus(w, cx);
                                        input.select_all(w, cx)
                                    })
                                })),
                        ),
                    )
                    .child(
                        row()
                            .gap_3()
                            .child(small(self.l("search_keyword")))
                            .child(div().flex_1().min_w_0().child(Input::new(&self.input)))
                            .child(self.button("re_search", cx)),
                    )
                    .child(
                        row()
                            .id("lookup-progress")
                            .gap_2()
                            .when(self.loading || self.searching || self.cover_loading, |d| {
                                d.child(spinner())
                            })
                            .child(small(self.status.clone()))
                            .when(self.loading || self.cover_loading, |d| {
                                d.child(small(self.l("loading")))
                            }),
                    )
                    .child(
                        row()
                            .flex_1()
                            .min_h_0()
                            .child(left_pane)
                            .child(
                                div()
                                    .w(px(8.))
                                    .h_full()
                                    .id("divider")
                                    .cursor_col_resize()
                                    .hover(|d| d.bg(rgb(0x48515b)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|s, _, _, _| s.dragging = true),
                                    ),
                            )
                            .child(right),
                    )
                    .child(
                        row()
                            .gap_2()
                            .pt_1()
                            .child(self.button("confirm", cx))
                            .child(self.button("cancel", cx))
                            .child(div().flex_1())
                            .child(self.button("manual_input", cx)),
                    ),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if s.dragging {
                    if e.pressed_button == Some(MouseButton::Left) {
                        s.split = ((f32::from(e.position.x) - 20.) / width).clamp(0., 1.);
                        cx.notify()
                    } else {
                        s.dragging = false
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .on_key_down(cx.listener(
                |s, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                    "escape" => w.remove_window(),
                    "up" | "down" if !s.results.is_empty() => {
                        let i = s.selected.unwrap_or(0);
                        let to = if e.keystroke.key == "up" {
                            i.saturating_sub(1)
                        } else {
                            (i + 1).min(s.results.len() - 1)
                        };
                        s.choose(to, cx);
                        s.scroll.scroll_to_item(to)
                    }
                    _ => (),
                },
            ))
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn discogs_columns() {
    assert_eq!(
        titles(&json!({"title":"Artist - Album - Vol. 2"})),
        ("Artist", "Album - Vol. 2")
    );
    assert_eq!(titles(&json!({"title":"No Artist"})), ("", "No Artist"));
    assert_eq!(
        names(&json!([{"name":"Lab"},"Other"]), "name"),
        "Lab, Other"
    );
    assert_eq!(color(1.), 0x4caf50);
    assert_eq!(color(0.4), 0xf45046);
}
