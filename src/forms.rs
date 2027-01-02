use super::*;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use std::collections::HashMap;
enum Edit {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}
#[derive(Default)]
pub struct Panel {
    spec: Value,
    context: Option<Point<Pixels>>,
    edits: HashMap<String, Edit>,
    tab: usize,
    picked: BTreeSet<usize>,
    anchor: Option<usize>,
    pub status: String,
    menu: Option<String>,
}
impl Panel {
    pub fn set(&mut self, v: Value) {
        let tab = num(&v["tab"]) as usize;
        *self = Self {
            status: txt(&v["message"]),
            spec: v,
            tab,

            ..Default::default()
        };
        if self.organizing() {
            let d = &self.spec["data"];
            let selected: std::collections::HashSet<_> = native::list(&d["_picked"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            for (i, path) in native::list(&d["_files"]).iter().enumerate() {
                if selected.contains(path.as_str().unwrap_or("")) {
                    self.picked.insert(i);
                    if path == &d["_dir"] {
                        self.anchor = Some(i)
                    }
                }
            }
            self.anchor = self.anchor.or(self.picked.first().copied());
            self.commit_picks(self.anchor);
        }
    }
    fn commit_picks(&mut self, active: Option<usize>) {
        let d = &mut self.spec["data"];
        let picks: Vec<_> = self
            .picked
            .iter()
            .map(|&i| d["_files"][i].clone())
            .collect();
        d["_dir"] = active
            .filter(|i| self.picked.contains(i))
            .map(|i| d["_files"][i].clone())
            .or_else(|| picks.first().cloned())
            .unwrap_or_default();
        d["_picked"] = Value::Array(picks);
    }
    fn pick(&mut self, i: usize, add: bool, range: bool, right: bool) {
        if i >= native::list(&self.spec["data"]["_files"]).len() {
            return;
        }
        if right {
            if !self.picked.contains(&i) {
                self.picked = BTreeSet::from([i]);
                self.anchor = Some(i)
            }
        } else if range {
            let a = self.anchor.unwrap_or(i);
            if !add {
                self.picked.clear()
            }
            self.picked.extend(a.min(i)..=a.max(i));
        } else {
            self.anchor = Some(i);
            if !add {
                self.picked.clear()
            }
            if !self.picked.insert(i) {
                self.picked.remove(&i);
            }
        }
        if self.spec["empty"] == self.status {
            self.status.clear()
        }
        self.commit_picks(Some(i));
    }
    fn select_all(&mut self, all: bool) {
        self.picked.clear();
        if all {
            self.picked
                .extend(0..native::list(&self.spec["data"]["_files"]).len())
        }
        if self.spec["empty"] == self.status {
            self.status.clear()
        }
        self.anchor = self.picked.first().copied();
        self.commit_picks(self.anchor)
    }
    pub fn organizing(&self) -> bool {
        flag(&self.spec["organizer"])
    }
    pub fn open(&self) -> bool {
        self.spec.is_object()
    }
    fn data(&self, cx: &App) -> Value {
        let mut v = self.spec["data"].clone();
        for (k, e) in &self.edits {
            v[k] = json!(match e {
                Edit::Line(x) => x.read(cx).value().to_string(),
                Edit::Area(x) => x.read(cx).value().to_string(),
            })
        }
        v["_tab"] = json!(self.tab);
        v
    }
}
impl Library {
    pub(super) fn receive_sheet(&mut self, v: &mut Value) {
        let spec = v["sheet"].take();
        if flag(&spec["organizer"]) || v["browse"].is_string() {
            self.organizer = None;
        } else if self.panel.organizing() && spec.is_object() {
            self.panel.status.clear();
            self.organizer = Some(std::mem::take(&mut self.panel));
        } else if spec.is_null() && (self.organizer.is_some() || self.panel.organizing()) {
            if let Some(parent) = self.organizer.take() {
                self.panel = parent
            }
            if flag(&v["reload"]) {
                let mut data = self.panel.spec["data"].clone();
                for pair in native::list(&v["moved"]) {
                    if let Some(paths) = data["_picked"].as_array_mut() {
                        for p in paths {
                            if *p == pair[0] {
                                *p = pair[1].clone()
                            }
                        }
                    }
                    if pair[0] == data["_dir"] {
                        data["_dir"] = pair[1].clone()
                    }
                }
                self.send("org_back", data);
            }
            return;
        }
        self.panel.set(spec)
    }
    pub(super) fn sheet_key(&mut self, key: &str, m: Modifiers, cx: &mut Context<Self>) {
        if self.panel.organizing()
            && key == "a"
            && (m.control || m.platform)
            && !flag(&self.state["busy"])
        {
            self.panel.select_all(true);
            cx.notify();
            return;
        }
        if key == "escape" {
            if self.panel.context.take().is_some() || self.panel.menu.take().is_some() {
                cx.notify()
            } else {
                self.sheet_action("close", cx)
            }
        }
    }
    pub(super) fn sheet_action(&mut self, key: &str, cx: &mut Context<Self>) {
        if flag(&self.state["busy"]) && key != "cancel" {
            return;
        }
        if self.panel.organizing() {
            if matches!(key, "pick_all" | "pick_none") {
                self.panel.select_all(key == "pick_all");
                self.panel.context = None;
                cx.notify();
                return;
            }
            if self.panel.picked.is_empty()
                && matches!(
                    key,
                    "query_selected"
                        | "view_details"
                        | "single_search"
                        | "manual_input"
                        | "rename_folder"
                        | "open_folder"
                        | "org_sync"
                        | "org_play"
                )
            {
                self.panel.status = txt(&self.panel.spec["empty"]);
                cx.notify();
                return;
            }
        }
        let mut data = self.panel.data(cx);
        self.panel.context = None;
        match key {
            "local_all" | "remote_all" => {
                for i in 0..crate::native::list(&data["diffs"]).len() {
                    self.panel.spec["data"][format!("take{i}")] = json!(key == "remote_all")
                }
            }
            "close" => {
                self.panel = self.organizer.take().unwrap_or_default();
                self.focus_back = !self.panel.open();
            }
            "copy" => {
                cx.write_to_clipboard(ClipboardItem::new_string(txt(&self.panel.spec["copy"])))
            }
            "cancel" => self.send("cancel", Value::Null),
            "choose_dir" | "choose_file" => {
                let dir = key == "choose_dir";
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: !dir,
                    directories: dir,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = paths.await {
                        if let Some(p) = paths.first() {
                            let _ = this.update(cx, |s, cx| {
                                if dir {
                                    data["_dir"] = json!(p);
                                    s.send("organize", data)
                                } else {
                                    s.panel.edits.remove("mpv");
                                    s.panel.spec["data"]["mpv"] = json!(p)
                                }
                                cx.notify()
                            });
                        }
                    }
                })
                .detach();
            }
            _ if key.starts_with("tab:") => self.panel.tab = key[4..].parse().unwrap_or(0),
            _ if key.starts_with("toggle:") => {
                let k = &key[7..];
                self.panel.spec["data"][k] = json!(!flag(&data[k]));
            }
            _ if key.starts_with("pick:") => {
                let k = &key[5..];
                self.panel.menu = if self.panel.menu.as_deref() == Some(k) {
                    None
                } else {
                    Some(k.into())
                };
            }
            _ if key.starts_with("set:") => {
                if let Some((k, v)) = key[4..].split_once(':') {
                    if k == "provider"
                        && data[k] != v
                        && !(matches!(data[k].as_str(), Some("openai" | "responses"))
                            && matches!(v, "openai" | "responses"))
                    {
                        for field in ["base", "key", "model"] {
                            self.panel.edits.remove(field);
                            self.panel.spec["data"][field] = json!("");
                        }
                        self.panel.spec["data"]["base"] = json!(crate::online::base(v));
                        self.panel.spec["choices"]["model"] = json!([]);
                    }
                    self.panel.edits.remove(k);
                    self.panel.spec["data"][k] = json!(v);
                    self.panel.menu = None;
                }
            }
            _ => {
                self.panel.status = "…".into();
                if key == "ai_replace" {
                    self.panel = Panel::default();
                    self.focus_back = true;
                }
                self.send(key, data)
            }
        }
        cx.notify()
    }
    fn sheet_button(
        &self,
        id: String,
        caption: String,
        on: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let key = id.clone();
        let enabled = !flag(&self.state["busy"]) || id == "cancel";
        row()
            .when(!enabled, |d| d.opacity(0.48))
            .id(SharedString::from(id))
            .px_3()
            .h(px(31.))
            .flex_shrink_0()
            .cursor_pointer()
            .rounded_md()
            .bg(rgb(if on { 0x915421 } else { 0x343b44 }))
            .hover(|d| d.bg(rgb(0x69503b)))
            .text_size(px(13.))
            .child(div().truncate().child(caption))
            .on_click(cx.listener(move |s, _, _, cx| s.sheet_action(&key, cx)))
    }
    pub(super) fn folder_menu(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.panel.context?;
        let mut menu = col()
            .absolute()
            .bg(rgb(0x30363e))
            .p_2()
            .gap_1()
            .rounded_lg()
            .left(p.x.min(w.viewport_size().width - px(250.)))
            .top(p.y.min(w.viewport_size().height - px(295.)))
            .w(px(232.));
        for k in [
            "view_details",
            "query_selected",
            "single_search",
            "manual_input",
            "rename_folder",
            "open_folder",
            "org_play",
        ] {
            menu = menu.child(self.sheet_button(
                format!("{k}"),
                if k == "query_selected" {
                    format!(
                        "{} ({})",
                        txt(&self.panel.spec["query"]),
                        self.panel.picked.len()
                    )
                } else {
                    txt(&self.panel.spec["context_labels"]
                        [if k == "org_play" { "play_folder" } else { k }])
                },
                false,
                cx,
            ));
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| {
                        s.panel.context = None;
                        cx.notify()
                    }),
                )
                .child(menu.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                .into_any_element(),
        )
    }
    pub(super) fn sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.panel.menu.as_deref() == Some("font")
            && self.panel.spec["choices"]["font"].is_null()
        {
            let mut fonts = cx.text_system().all_font_names();
            fonts.sort();
            fonts.dedup();
            self.panel.spec["choices"]["font"] = Value::Array(
                fonts
                    .into_iter()
                    .filter(|f| !f.starts_with('@'))
                    .map(|f| json!([f, f]))
                    .collect(),
            );
        }
        let spec = self.panel.spec.clone();
        let data = &spec["data"];
        if flag(&spec["about"]) {
            let desc = txt(&spec["description"]);
            return div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x07090bb8))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    col()
                        .items_center()
                        .gap_3()
                        .p_6()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(0x49515d))
                        .bg(rgb(PANEL))
                        .w(px(420.))
                        .child(img(home().join("assets/cratelog.png")).size(px(78.)))
                        .child(
                            div()
                                .text_size(px(24.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0xf59a38))
                                .child(concat!("Cratelog  ", env!("CARGO_PKG_VERSION"))),
                        )
                        .children(
                            desc.lines()
                                .filter(|s| !s.trim().is_empty())
                                .map(|s| div().child(s.to_owned())),
                        )
                        .child(self.sheet_button("site".into(), "like-mix.com ↗".into(), false, cx))
                        .child(small(txt(&spec["copyright"])))
                        .child(self.sheet_button("close".into(), self.label("close"), true, cx)),
                )
                .into_any_element();
        }
        let tab = self.panel.tab;
        let tabs = spec["tabs"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut nav = col().gap_2().w(px(158.)).flex_shrink_0().pr_3();
        for (i, t) in tabs.iter().enumerate() {
            nav = nav.child(self.sheet_button(format!("tab:{i}"), txt(t), tab == i, cx))
        }
        let organizing = self.panel.organizing();
        let mut content = col()
            .gap(px(if organizing { 2. } else { 8. }))
            .px_2()
            .pb_4()
            .min_w_0();
        let mut tools = col().gap_2().px_2().flex_shrink_0();
        if organizing {
            tools = tools.child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(self.sheet_button(
                        "query_selected".into(),
                        format!("{} ({})", txt(&spec["query"]), self.panel.picked.len()),
                        true,
                        cx,
                    ))
                    .child(self.sheet_button(
                        "pick_all".into(),
                        txt(&spec["select_all"]),
                        false,
                        cx,
                    ))
                    .child(self.sheet_button("pick_none".into(), txt(&spec["clear"]), false, cx))
                    .child(small(format!(
                        "{} / {}",
                        self.panel.picked.len(),
                        native::list(&data["_files"]).len()
                    ))),
            );
        }
        for (i, item) in spec["items"].as_array().into_iter().flatten().enumerate() {
            if item[0].is_number() && num(&item[0]) as usize != tab {
                continue;
            }
            let kind = txt(&item[1]);
            let k = txt(&item[2]);
            let label = txt(&item[3]);
            match kind.as_str() {
                "thumbnail" => {
                    content = content.child(
                        img(PathBuf::from(label))
                            .size(px(200.))
                            .object_fit(ObjectFit::Contain),
                    )
                }
                "brand" => content = content.child(img(PathBuf::from(label)).size(px(88.))),
                "text" => content = content.child(div().text_size(px(14.)).child(label)),
                "head" => {
                    content = content.child(
                        div()
                            .mt_2()
                            .text_color(rgb(ORANGE))
                            .font_weight(FontWeight::BOLD)
                            .child(label),
                    )
                }
                "md" => {
                    content =
                        content.child(TextView::markdown(("native-md", i), label).selectable(true))
                }
                "columns" => {
                    tools = tools.child(
                        row()
                            .px_2()
                            .gap_2()
                            .text_color(rgb(DIM))
                            .text_size(px(13.))
                            .child(div().w(px(58.)).child("#"))
                            .child(div().w(px(58.)).truncate().child(txt(&item[4][0])))
                            .child(div().flex_1().truncate().child(txt(&item[4][1])))
                            .child(div().flex_1().truncate().child(txt(&item[4][4])))
                            .child(div().flex_1().truncate().child(txt(&item[4][5])))
                            .child(div().w(px(56.)).truncate().child(txt(&item[4][2])))
                            .child(div().w(px(82.)).truncate().child(txt(&item[4][6])))
                            .child(div().flex_1().truncate().child(txt(&item[4][3]))),
                    );
                }
                "folder" => {
                    let idx = k
                        .strip_prefix("org_pick:")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(i);
                    let meta = &item[5];
                    let pct = txt(&meta["pct"]);
                    let color = match pct.trim_end_matches('%').parse::<i32>().unwrap_or(-1) {
                        n if n >= 90 => 0x79d9aa,
                        n if n >= 65 => 0xffbe73,
                        n if n >= 0 => 0xfa8171,
                        _ => DIM,
                    };
                    let picked = self.panel.picked.contains(&idx);
                    let active = data["_dir"] == data["_files"][idx];
                    content = content.child(
                        row()
                            .id(("org", idx))
                            .h(px(34.))
                            .flex_shrink_0()
                            .px_2()
                            .cursor_pointer()
                            .rounded_md()
                            .text_size(px(13.))
                            .bg(rgb(if active {
                                0x85512a
                            } else if picked {
                                0x60422e
                            } else {
                                0x292f36
                            }))
                            .hover(move |r| r.bg(rgb(if picked { 0x83532e } else { 0x38414a })))
                            .gap_2()
                            .child(
                                div()
                                    .w(px(58.))
                                    .text_color(rgb(if picked { ORANGE } else { DIM }))
                                    .id(("mark-org", idx))
                                    .child(format!(
                                        "{} {}",
                                        if picked { "☑" } else { "☐" },
                                        idx + 1
                                    ))
                                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        if !flag(&s.state["busy"]) {
                                            s.panel.pick(idx, true, e.modifiers().shift, false);
                                            cx.notify()
                                        }
                                    })),
                            )
                            .child(div().w(px(58.)).text_color(rgb(color)).child(pct))
                            .child(div().flex_1().truncate().child(txt(&meta["dir"])))
                            .child(div().flex_1().truncate().child(txt(&meta["artist"])))
                            .child(div().flex_1().truncate().child(txt(&meta["album"])))
                            .child(div().w(px(56.)).truncate().child(txt(&meta["year"])))
                            .child(div().w(px(82.)).truncate().child(txt(&meta["status"])))
                            .child(div().flex_1().truncate().child(txt(&meta["title"])))
                            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                if flag(&s.state["busy"]) {
                                    return;
                                }
                                let m = e.modifiers();
                                let right = cfg!(target_os = "macos") && m.control;
                                s.panel.pick(idx, m.control || m.platform, m.shift, right);
                                if right {
                                    s.panel.context = Some(e.position())
                                } else if e.click_count() == 2
                                    && !m.shift
                                    && !m.control
                                    && !m.platform
                                {
                                    s.sheet_action("view_details", cx)
                                }
                                cx.notify()
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                    if flag(&s.state["busy"]) {
                                        return;
                                    }
                                    s.panel.pick(idx, false, false, true);
                                    s.panel.context = Some(e.position);
                                    cx.notify();
                                }),
                            ),
                    );
                }
                "btn" => content = content.child(self.sheet_button(k, label, flag(&item[4]), cx)),
                "buttons" => {
                    let mut line = row().gap_2().flex_wrap();
                    for pair in item[4].as_array().into_iter().flatten() {
                        line = line.child(self.sheet_button(
                            txt(&pair[0]),
                            txt(&pair[1]),
                            flag(&pair[2]),
                            cx,
                        ))
                    }
                    if organizing {
                        tools = tools.child(line)
                    } else {
                        content = content.child(line)
                    }
                }
                "bool" => {
                    let b = flag(&data[&k]);
                    content = content.child(self.sheet_button(
                        format!("toggle:{k}"),
                        format!("{}  {label}", if b { "☑" } else { "☐" }),
                        b,
                        cx,
                    ))
                }
                "picture" => {
                    content = content.child(
                        img(PathBuf::from(label))
                            .w_full()
                            .h(px(320.))
                            .object_fit(ObjectFit::Contain),
                    )
                }
                _ => {
                    let value = if kind == "area" && data[&k].is_string() {
                        txt(&data[&k])
                    } else {
                        catalog::field(&data[&k])
                    };
                    let mut line = row().gap_2().min_w_0().child(
                        div()
                            .w(px(if flag(&spec["settings"]) { 205. } else { 155. }))
                            .flex_shrink_0()
                            .child(label),
                    );
                    if kind != "choice" {
                        let editor = self.panel.edits.entry(k.clone()).or_insert_with(|| {
                            if kind == "area" {
                                Edit::Area(cx.new(|cx| {
                                    TextareaState::new(w, cx).default_value(value.clone())
                                }))
                            } else {
                                Edit::Line(cx.new(|cx| {
                                    InputState::new(w, cx)
                                        .default_value(value.clone())
                                        .masked(kind == "secret")
                                }))
                            }
                        });
                        let el = match editor {
                            Edit::Line(x) => Input::new(x)
                                .when(kind == "secret", |i| i.mask_toggle())
                                .into_any_element(),
                            Edit::Area(x) => Textarea::new(x).h(px(128.)).into_any_element(),
                        };
                        line = line.child(div().flex_1().min_w_0().child(el));
                    }
                    if kind == "choice" || kind == "combo" {
                        let choices = &spec["choices"][&k];
                        let shown = choices
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|v| v[0] == value)
                            .map(|v| txt(&v[1]))
                            .unwrap_or(value);
                        line = line.child(self.sheet_button(
                            format!("pick:{k}"),
                            if kind == "combo" {
                                "▾".into()
                            } else {
                                format!("{shown}   ▾")
                            },
                            false,
                            cx,
                        ));
                        if self.panel.menu.as_deref() == Some(&k) {
                            content = content.child(line);
                            let mut pick = col()
                                .gap_1()
                                .pl(px(162.))
                                .max_h(px(205.))
                                .id(("choice", i))
                                .overflow_y_scroll();
                            for pair in choices.as_array().into_iter().flatten() {
                                pick = pick.child(self.sheet_button(
                                    format!("set:{k}:{}", txt(&pair[0])),
                                    txt(&pair[1]),
                                    false,
                                    cx,
                                ))
                            }
                            content = content.child(pick);
                            continue;
                        }
                    }
                    content = content.child(line);
                }
            }
        }
        let mut footer = row()
            .gap_2()
            .flex_wrap()
            .pt_2()
            .border_t_1()
            .border_color(rgb(0x424952));
        for pair in spec["buttons"].as_array().into_iter().flatten() {
            footer =
                footer.child(self.sheet_button(txt(&pair[0]), txt(&pair[1]), flag(&pair[2]), cx))
        }
        let busy = flag(&self.state["busy"]);
        footer = footer.child(self.sheet_button(
            if busy { "cancel" } else { "close" }.into(),
            if busy {
                txt(&self.state["cancel_label"])
            } else if spec["cancel"].is_string() {
                txt(&spec["cancel"])
            } else {
                self.label("close")
            },
            false,
            cx,
        ));
        let msg = if busy {
            txt(&self.state["activity"])
        } else {
            self.panel.status.clone()
        };
        div()
            .absolute()
            .inset_0()
            .top(px(47.))
            .when(
                (self.panel.organizing()
                    || self.state["operation"] == "llm_check"
                    || self.state["operation"] == "release_apply")
                    && self.organizer.is_none(),
                |d| d.bottom(px(92.)),
            )
            .occlude()
            .bg(rgba(0x07090bb8))
            .flex()
            .items_center()
            .justify_center()
            .child(
                col()
                    .bg(rgb(PANEL))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0x49515d))
                    .p_4()
                    .gap_3()
                    .w(relative(0.94))
                    .max_w(px(if flag(&spec["wide"]) { 1580. } else { 980. }))
                    .h(relative(0.96))
                    .when(spec["data"]["refresh_existing"].is_boolean(), |d| {
                        d.max_w(px(690.)).max_h(px((204.
                            + 26. * native::list(&data["_versions"]).len() as f32)
                            .min(450.)))
                    })
                    .when(flag(&spec["settings"]), |d| {
                        d.max_h(px(if self.panel.menu.is_some() {
                            570.
                        } else {
                            [460., 335., 405., 405.].get(tab).copied().unwrap_or(460.)
                                + if msg.is_empty() { 0. } else { 58. }
                        }))
                    })
                    .when(
                        self.organizer.is_some()
                            && !flag(&spec["wide"])
                            && !data["refresh_existing"].is_boolean(),
                        |d| d.max_h(px(610.)),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(title(txt(&spec["title"])).flex_shrink_0())
                            .gap_3()
                            .when(!data["refresh_existing"].is_boolean(), |d| {
                                d.child(
                                    small(txt(if organizing && data["_dir"].is_null() {
                                        &data["_base"]
                                    } else {
                                        &data["_dir"]
                                    }))
                                    .truncate(),
                                )
                            }),
                    )
                    .when(organizing, |d| d.child(tools))
                    .child(
                        row()
                            .items_start()
                            .flex_1()
                            .min_h_0()
                            .when(!tabs.is_empty(), |d| d.child(nav))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .id(("sheet-scroll", tab))
                                    .overflow_y_scroll()
                                    .child(content)
                                    .when(busy, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .occlude()
                                                .bg(rgba(0x171a1d58)),
                                        )
                                    }),
                            ),
                    )
                    .when(!msg.is_empty(), |d| {
                        d.child(
                            div()
                                .max_h(px(68.))
                                .id("message")
                                .overflow_y_scroll()
                                .text_color(rgb(ORANGE))
                                .child(
                                    row()
                                        .gap_2()
                                        .when(busy, |d| d.child(spinner()))
                                        .child(div().flex_1().min_w_0().child(msg)),
                                ),
                        )
                    })
                    .child(footer),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Panel;
    use serde_json::json;
    #[test]
    fn folder_picks() {
        let mut panel = Panel::default();
        panel.set(json!({"organizer":true,"data":{"_files":["A","B","C","D","E"],"_picked":["B"],"_dir":"B"}}));
        panel.pick(3, true, false, false);
        panel.pick(1, false, false, true);
        assert_eq!(panel.spec["data"]["_picked"], json!(["B", "D"]));
        assert_eq!(panel.spec["data"]["_dir"], "B");
        panel.pick(4, true, true, false);
        assert_eq!(panel.spec["data"]["_picked"], json!(["B", "D", "E"]));
        panel.pick(2, false, true, false);
        assert_eq!(panel.spec["data"]["_picked"], json!(["C", "D"]));
        panel.pick(2, true, false, false);
        assert_eq!(panel.spec["data"]["_dir"], "D");
        panel.select_all(true);
        assert_eq!(panel.picked.len(), 5);
        panel.select_all(false);
        assert!(panel.spec["data"]["_dir"].is_null());
    }
}
