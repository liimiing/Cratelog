use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};

// Same 44 px cells and 18/8 px radii as the original HalfStarPicker.
// Rasterize at 4x so the two halves meet exactly on every display.
fn star(fill: usize) -> FrameImage {
    let points: [(f32, f32); 10] = std::array::from_fn(|i| {
        let angle = i as f32 * std::f32::consts::PI / 5.;
        let r = if i % 2 == 0 { 72. } else { 32. };
        (88. + r * angle.sin(), 88. - r * angle.cos())
    });
    let mut buf = vec![0; 176 * 176 * 4];
    for y in 0..176 {
        let v = y as f32 + 0.5;
        let mut xs = vec![];
        for i in 0..10 {
            let (a, b) = points[i];
            let (c, d) = points[(i + 1) % 10];
            if (b > v) != (d > v) {
                xs.push((a + (c - a) * (v - b) / (d - b)).round() as usize)
            }
        }
        xs.sort_unstable();
        for pair in xs.chunks_exact(2) {
            for x in pair[0]..pair[1] {
                let pos = (y * 176 + x) * 4;
                buf[pos..pos + 4].copy_from_slice(if x < 88 * fill {
                    &[0x61, 0xb8, 0xef, 255]
                } else {
                    &[0x57, 0x50, 0x46, 255]
                });
            }
        }
    }
    pixels(176, 176, buf)
}
fn step(score: usize, key: &str) -> Option<usize> {
    Some(match key {
        "left" => score.saturating_sub(1),
        "right" => (score + 1).min(10),
        "home" => 0,
        "end" => 10,
        _ => return None,
    })
}
pub(super) struct Review {
    spec: Value,
    owner: WeakEntity<Library>,
    focus: FocusHandle,
    editor: Entity<TextareaState>,
    stars: [FrameImage; 3],
    score: usize,
    error: String,
    saving: bool,
}
impl Review {
    pub(super) fn new(
        spec: Value,
        owner: WeakEntity<Library>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(w, cx);
        let editor =
            cx.new(|cx| TextareaState::new(w, cx).default_value(txt(&spec["data"]["comment"])));
        let score = (num(&spec["data"]["rating"]) * 2.).round().clamp(0., 10.) as usize;
        Self {
            spec,
            owner,
            focus,
            editor,
            score,
            stars: std::array::from_fn(star),
            error: String::new(),
            saving: false,
        }
    }
    pub(super) fn failed(&mut self, msg: &str, cx: &mut Context<Self>) {
        if self.saving {
            self.saving = false;
            self.error = msg.into();
            cx.notify()
        }
    }
    fn action(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        match key {
            "clear" => {
                self.score = 0;
                self.focus.focus(w, cx)
            }
            "cancel" => w.remove_window(),
            "save" => {
                let text = self.editor.read(cx).value().to_string();
                if text.chars().count() > 10000 {
                    self.error = txt(&self.spec["too_long"])
                } else {
                    let mut data = self.spec["data"].clone();
                    data["rating"] = json!(self.score as f64 / 2.);
                    data["comment"] = json!(text);
                    self.error.clear();
                    self.saving = self
                        .owner
                        .update(cx, |s, _| {
                            if flag(&s.state["busy"]) {
                                self.error = txt(&s.state["activity"]);
                                return false;
                            }
                            s.send("save_review", data);
                            true
                        })
                        .unwrap_or(false);
                }
            }
            _ => {}
        }
        cx.notify()
    }
}
impl Render for Review {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut picker = row()
            .h(px(44.))
            .flex_shrink_0()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| {
                if !s.saving
                    && let Some(v) = step(s.score, &e.keystroke.key)
                {
                    s.score = v;
                    cx.stop_propagation();
                    cx.notify()
                }
            }));
        for i in 0..5 {
            let mut cell = row().relative().size(px(44.)).child(
                img(self.stars[self.score.saturating_sub(2 * i).min(2)].clone()).size(px(44.)),
            );
            for half in 0..2 {
                let n = 2 * i + half + 1;
                cell = cell.child(
                    div()
                        .id(("half-star", n))
                        .absolute()
                        .top_0()
                        .left(px(22. * half as f32))
                        .w(px(22.))
                        .h(px(44.))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, w, cx| {
                                if !s.saving {
                                    s.focus.focus(w, cx);
                                    s.score = n;
                                    cx.notify()
                                }
                            }),
                        ),
                );
            }
            picker = picker.child(cell);
        }
        let mut buttons = row().gap(px(8.)).flex_shrink_0().mt(px(14.));
        for key in ["save", "cancel", "clear"] {
            buttons = buttons.child(
                row()
                    .id(key)
                    .justify_center()
                    .h(px(33.))
                    .min_w(px(80.))
                    .px(px(10.))
                    .bg(rgb(0x30363c))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(0x4b3b2d)))
                    .active(|d| d.bg(rgb(0x704a2c)))
                    .child(div().truncate().child(txt(&self.spec[key])))
                    .on_click(cx.listener(move |s, _, w, cx| s.action(key, w, cx))),
            );
        }
        let score = if self.score == 0 {
            txt(&self.spec["unrated"])
        } else {
            format!("{} / 5", self.score as f32 / 2.)
        };
        col()
            .size_full()
            .bg(rgb(0x202428))
            .text_color(rgb(0xe7e7e7))
            .text_size(px(14.))
            .font_family(if cfg!(windows) {
                "Microsoft YaHei UI"
            } else {
                "PingFang SC"
            })
            .child(
                TitleBar::new()
                    .h(px(36.))
                    .bg(rgb(0x181d21))
                    .border_b_0()
                    .child(div().px_2().child(txt(&self.spec["title"]))),
            )
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .px(px(18.))
                    .pt(px(16.))
                    .pb(px(14.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .mb(px(4.))
                            .child(txt(&self.spec["hint"])),
                    )
                    .child(picker)
                    .child(div().text_color(rgb(0xe9b965)).child(score))
                    .child(
                        div()
                            .mt(px(12.))
                            .mb(px(6.))
                            .child(txt(&self.spec["comment"])),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .bg(rgb(0x30363c))
                            .px(px(9.))
                            .py(px(8.))
                            .child(
                                Textarea::new(&self.editor)
                                    .appearance(false)
                                    .bordered(false)
                                    .readonly(self.saving)
                                    .aria_label(txt(&self.spec["comment"]))
                                    .h(relative(1.)),
                            ),
                    )
                    .when(!self.error.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(rgb(0xefb861))
                                .max_h(px(45.))
                                .id("review-error")
                                .overflow_y_scroll()
                                .child(self.error.clone()),
                        )
                    })
                    .child(buttons.when(self.saving, |d| d.opacity(0.55).child(spinner()))),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    s.action("cancel", w, cx)
                }
            }))
    }
}
#[cfg(test)]
mod tests {
    use super::{star, step};
    #[test]
    fn half_stars() {
        assert_eq!(step(0, "left"), Some(0));
        assert_eq!(step(10, "right"), Some(10));
        assert_eq!(step(7, "home"), Some(0));
        assert_eq!(step(7, "end"), Some(10));
        let half = star(1);
        let data = half.as_bytes(0).unwrap();
        let p = 4 * (88 * 176 + 87);
        assert_eq!(
            &data[p..p + 8],
            &[0x61, 0xb8, 0xef, 255, 0x57, 0x50, 0x46, 255]
        );
    }
}
