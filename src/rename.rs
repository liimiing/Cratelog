use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};

pub(super) struct Rename {
    spec: Value,
    owner: WeakEntity<Library>,
    editor: Entity<InputState>,
    saving: bool,
    error: String,
}
impl Rename {
    pub(super) fn new(
        spec: Value,
        owner: WeakEntity<Library>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| InputState::new(w, cx).default_value(txt(&spec["data"]["new"])));
        cx.subscribe(&editor, |s, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                s.submit(cx)
            }
        })
        .detach();
        editor.update(cx, |input, cx| {
            input.focus(w, cx);
            input.select_all(w, cx)
        });
        Self {
            spec,
            owner,
            editor,
            saving: false,
            error: String::new(),
        }
    }
    pub(super) fn failed(&mut self, msg: &str, cx: &mut Context<Self>) {
        if self.saving {
            self.saving = false;
            self.error = format!("{} · {msg}", txt(&self.spec["failed"]));
            cx.notify()
        }
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let mut data = self.spec["data"].clone();
        data["new"] = json!(self.editor.read(cx).value().trim());
        self.error.clear();
        self.saving = self
            .owner
            .update(cx, |s, _| {
                if flag(&s.state["busy"]) {
                    self.error = txt(&s.state["activity"]);
                    return false;
                }
                s.send("rename_apply", data);
                true
            })
            .unwrap_or(false);
        cx.notify()
    }
}
impl Render for Rename {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut buttons = row().gap(px(8.)).flex_shrink_0();
        for k in ["confirm", "cancel"] {
            buttons = buttons.child(
                row()
                    .id(k)
                    .justify_center()
                    .h(px(33.))
                    .min_w(px(80.))
                    .px(px(10.))
                    .bg(rgb(0x30363c))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(0x4b3b2d)))
                    .active(|d| d.bg(rgb(0x704a2c)))
                    .child(txt(&self.spec[k]))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !s.saving {
                            if k == "confirm" {
                                s.submit(cx)
                            } else {
                                w.remove_window()
                            }
                        }
                    })),
            );
        }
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
                    .pt(px(14.))
                    .pb(px(14.))
                    .child(div().child(txt(&self.spec["folder"])))
                    .child(
                        div()
                            .id("original")
                            .truncate()
                            .mt(px(3.))
                            .text_color(rgb(0xe9b965))
                            .cursor_pointer()
                            .child(txt(&self.spec["current"]))
                            .on_click(cx.listener(|s, _, w, cx| {
                                if !s.saving {
                                    s.editor.update(cx, |input, cx| {
                                        input.set_value(txt(&s.spec["current"]), w, cx);
                                        input.focus(w, cx);
                                        input.select_all(w, cx)
                                    })
                                }
                            })),
                    )
                    .child(
                        div()
                            .mt(px(12.))
                            .mb(px(5.))
                            .child(txt(&self.spec["suggestion"])),
                    )
                    .child(
                        Input::new(&self.editor)
                            .readonly(self.saving)
                            .bg(rgb(0x30363c))
                            .aria_label(txt(&self.spec["suggestion"])),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .id("rename-error")
                            .overflow_y_scroll()
                            .text_color(rgb(0xefb861))
                            .text_size(px(13.))
                            .child(self.error.clone()),
                    )
                    .child(buttons.when(self.saving, |d| d.opacity(0.55).child(spinner()))),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, _| {
                if !s.saving && e.keystroke.key == "escape" {
                    w.remove_window()
                }
            }))
    }
}
