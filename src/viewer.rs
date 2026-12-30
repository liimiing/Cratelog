use super::*;
const BAR: f32 = 36.;
type Slot = Rc<Cell<Option<AnyWindowHandle>>>;
#[derive(Clone)]
enum Modal {
    Review(WeakEntity<crate::review::Review>),
    Rename(WeakEntity<crate::rename::Rename>),
}
#[derive(Default)]
pub(super) struct Windows {
    slots: [Slot; 4],
    modal: Rc<std::cell::RefCell<Option<Modal>>>,
}
fn dismiss(slot: &Slot, cx: &mut App) {
    if let Some(win) = slot.take() {
        let _ = win.update(cx, |_, w, _| w.remove_window());
    }
}
fn centered(
    parent: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    width: f32,
    height: f32,
) -> Bounds<Pixels> {
    let mut b = Bounds::centered_at(
        parent.center(),
        size(
            px(width).min(screen.size.width),
            px(height).min(screen.size.height),
        ),
    );
    b.origin.x = b.origin.x.clamp(
        screen.origin.x,
        screen.origin.x + screen.size.width - b.size.width,
    );
    b.origin.y = b.origin.y.clamp(
        screen.origin.y,
        screen.origin.y + screen.size.height - b.size.height,
    );
    b
}
fn area(w: &Window, cx: &App) -> Bounds<Pixels> {
    w.display(cx)
        .map(|d| d.visible_bounds())
        .unwrap_or(w.bounds())
}
impl Windows {
    pub fn close(&self, cx: &mut App) {
        for s in &self.slots {
            dismiss(s, cx)
        }
    }
    pub fn selection(&self) -> Option<AnyWindowHandle> {
        self.slots[3].get().or(self.slots[2].get())
    }
    pub fn modal_open(&self) -> bool {
        self.slots[3].get().is_some()
    }
    pub fn modal_result(&self, error: Option<&str>, cx: &mut App) {
        let view = self.modal.borrow().clone();
        if let Some(view) = view {
            if let Some(message) = error {
                let _ = match view {
                    Modal::Review(v) => v.update(cx, |s, cx| s.failed(message, cx)),
                    Modal::Rename(v) => v.update(cx, |s, cx| s.failed(message, cx)),
                };
            } else {
                dismiss(&self.slots[3], cx)
            }
        }
    }
    pub fn open(&self, data: Value, w: &Window, cx: &mut Context<Library>) {
        let rename = data["popup"] == "rename";
        let modal = rename || data["popup"] == "review";
        if modal || data["popup"] == "discogs" {
            let slot = self.slots[if modal { 3 } else { 2 }].clone();
            let handle = self.modal.clone();
            if let Some(id) = slot.get() {
                if id.update(cx, |_, win, _| win.activate_window()).is_ok() {
                    return;
                }
            }
            let owner = cx.weak_entity();
            let b = if rename {
                centered(w.bounds(), area(w, cx), 640., 260.)
            } else if modal {
                centered(w.bounds(), area(w, cx), 600., 420.)
            } else {
                centered(w.bounds(), area(w, cx), 1100., 700.)
            };
            let caption = if modal {
                txt(&data["title"])
            } else {
                txt(&data["labels"]["select_album"])
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(b)),
                window_min_size: Some(if rename {
                    size(px(440.), px(250.))
                } else if modal {
                    size(px(460.), px(340.))
                } else {
                    size(px(850.), px(500.))
                }),
                titlebar: Some(TitlebarOptions {
                    title: Some(caption.into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            if modal {
                let parent = owner.clone();
                let cleanup = move |cx: &mut App| {
                    slot.set(None);
                    handle.borrow_mut().take();
                    let _ = parent.update(cx, |s, cx| {
                        s.focus_back = !s.panel.open();
                        cx.notify()
                    });
                };
                let slot = self.slots[3].clone();
                let handle = self.modal.clone();
                if rename {
                    gpui_kit::open_window(options, cx, move |w, cx| {
                        slot.set(Some(w.window_handle()));
                        cx.new(|cx| {
                            *handle.borrow_mut() = Some(Modal::Rename(cx.weak_entity()));
                            cx.on_release(move |_, cx| cleanup(cx)).detach();
                            crate::rename::Rename::new(data, owner, w, cx)
                        })
                    })
                    .detach_and_log_err(cx);
                    return;
                }
                gpui_kit::open_window(options, cx, move |w, cx| {
                    slot.set(Some(w.window_handle()));

                    cx.new(|cx| {
                        *handle.borrow_mut() = Some(Modal::Review(cx.weak_entity()));
                        cx.on_release(move |_, cx| cleanup(cx)).detach();
                        crate::review::Review::new(data, owner, w, cx)
                    })
                })
                .detach_and_log_err(cx);
                return;
            }
            gpui_kit::open_window(options, cx, move |w, cx| {
                slot.set(Some(w.window_handle()));
                cx.new(|cx| {
                    let parent = owner.clone();
                    cx.on_release(move |_, cx| {
                        slot.set(None);
                        let _ = parent.update(cx, |s, cx| {
                            s.focus_back = true;
                            cx.notify()
                        });
                    })
                    .detach();
                    crate::selection::Selection::new(data, owner, w, cx)
                })
            })
            .detach_and_log_err(cx);
            return;
        }
        let photo = data["popup"] == "photo";
        let slot = self.slots[photo as usize].clone();
        dismiss(&slot, cx);
        let parent = w.bounds();
        let screen = area(w, cx);
        let files: Vec<PathBuf> = serde_json::from_value(data["files"].clone()).unwrap_or_default();
        let b = if photo {
            let (x, y) = image::image_dimensions(&files[0]).unwrap_or((600, 480));
            fit_window(parent, screen, x as f32, y as f32)
        } else {
            centered(
                parent,
                screen,
                880f32.min(f32::from(screen.size.width) * 0.78),
                680f32.min(f32::from(screen.size.height) * 0.78),
            )
        };
        let caption = if photo {
            catalog::name(&files[0])
        } else {
            txt(&data["title"])
        };
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(b)),
                window_min_size: Some(if photo {
                    size(px(210.), px(160.))
                } else {
                    size(px(480.), px(320.))
                }),
                titlebar: Some(TitlebarOptions {
                    title: Some(caption.clone().into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            },
            cx,
            move |w, cx| {
                slot.set(Some(w.window_handle()));
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(w, cx);
                    let mut view = Viewer {
                        refit: false,
                        focus,
                        parent,
                        caption,
                        data,
                        files,
                        index: 0,
                        seq: 0,
                        frame: None,
                        raw: false,
                        turn: 0,
                        zoom: 1.,
                        locked: None,
                        pan: (0., 0.),
                        pointer: None,
                        drag: None,
                        error: String::new(),
                    };
                    if photo {
                        view.load(0, 0, cx);
                    }
                    view
                })
            },
        )
        .detach_and_log_err(cx);
    }
}
fn fit_window(parent: Bounds<Pixels>, screen: Bounds<Pixels>, x: f32, y: f32) -> Bounds<Pixels> {
    let k = fit(
        f32::from(parent.size.width.min(screen.size.width)),
        f32::from(parent.size.height.min(screen.size.height)) - BAR,
        x,
        y,
    );
    centered(
        parent,
        screen,
        (x * k + 24.).max(210.),
        (y * k + 24. + BAR).max(160.),
    )
}
fn fit(w: f32, h: f32, x: f32, y: f32) -> f32 {
    1f32.min((w - 24.).max(1.) / x).min((h - 24.).max(1.) / y)
}
fn place(w: &mut Window, b: Bounds<Pixels>, _cx: &mut App) {
    if w.is_maximized() || w.is_fullscreen() {
        return;
    }
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClientRect, GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
        };
        if let Ok(handle) = HasWindowHandle::window_handle(&*w) {
            if let RawWindowHandle::Win32(win) = handle.as_raw() {
                let units = |v: Pixels| (f32::from(v) * w.scale_factor()).round() as i32;
                let mut outer = windows_sys::Win32::Foundation::RECT::default();
                let mut client = outer;
                let hwnd = win.hwnd.get() as _;
                // SetWindowPos measures the outer frame; the viewer fits the client area.
                let (dx, dy) = if unsafe {
                    GetWindowRect(hwnd, &mut outer) != 0 && GetClientRect(hwnd, &mut client) != 0
                } {
                    (
                        outer.right - outer.left - client.right,
                        outer.bottom - outer.top - client.bottom,
                    )
                } else {
                    (0, 0)
                };
                // WM_SIZE must run outside the GPUI window update so it can resize the renderer.
                let (x, y, width, height) = (
                    units(b.origin.x) - dx / 2,
                    units(b.origin.y),
                    units(b.size.width) + dx,
                    units(b.size.height) + dy,
                );
                let id = Window::window_handle(w);
                _cx.spawn(async move |cx| {
                    if id
                        .update(cx, |_, w, _| !w.is_maximized() && !w.is_fullscreen())
                        .unwrap_or(false)
                    {
                        unsafe {
                            SetWindowPos(
                                hwnd,
                                std::ptr::null_mut(),
                                x,
                                y,
                                width,
                                height,
                                SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                })
                .detach();
                return;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let id = Window::window_handle(w);
        // Run outside the GPUI window update: AppKit can synchronously deliver resize events.
        _cx.spawn(async move |cx| {
            let Ok(Some((native, current))) = id.update(cx, |_, win, _| {
                if win.is_maximized() || win.is_fullscreen() {
                    return None;
                }
                let handle = HasWindowHandle::window_handle(&*win).ok()?;
                let RawWindowHandle::AppKit(h) = handle.as_raw() else {
                    return None;
                };
                // The handle borrows this window's NSView on the main thread.
                let view = unsafe { h.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
                Some((view.window()?, win.bounds()))
            }) else {
                return;
            };
            let mut frame = native.frame();
            // GPUI uses display-local top-left coordinates. AppKit uses a global bottom-left origin.
            frame.origin.x += f32::from(b.origin.x - current.origin.x) as f64;
            frame.origin.y +=
                f32::from(current.origin.y + current.size.height - b.origin.y - b.size.height)
                    as f64;
            frame.size.width = f32::from(b.size.width) as f64;
            frame.size.height = f32::from(b.size.height) as f64;
            native.setFrame_display(frame, true);
        })
        .detach();
    }
    #[cfg(not(target_os = "macos"))]
    w.resize(b.size)
}
fn growth_bounds(
    now: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    width: f32,
    height: f32,
) -> Bounds<Pixels> {
    let inner = Bounds::new(
        point(screen.origin.x + px(8.), screen.origin.y + px(8.)),
        size(
            (screen.size.width - px(16.)).max(px(1.)),
            (screen.size.height - px(16.)).max(px(1.)),
        ),
    );
    centered(now, inner, width.round(), height.round())
}
struct Viewer {
    refit: bool,
    focus: FocusHandle,
    parent: Bounds<Pixels>,
    caption: String,
    data: Value,
    files: Vec<PathBuf>,
    index: usize,
    seq: u64,
    frame: Option<(FrameImage, f32, f32)>,
    raw: bool,
    turn: u8,
    zoom: f32,
    locked: Option<f32>,
    pan: (f32, f32),
    pointer: Option<(f32, f32)>,
    drag: Option<(f32, f32, f32, f32, bool)>,
    error: String,
}
fn decode(path: PathBuf, turn: u8) -> Result<(FrameImage, f32, f32), String> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut im = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    im.apply_orientation(orientation);
    let im = match turn {
        1 => im.rotate90(),
        2 => im.rotate180(),
        3 => im.rotate270(),
        _ => im,
    };
    let (x, y) = (im.width(), im.height());
    let mut raw = im.into_rgba8().into_raw();
    for p in raw.chunks_exact_mut(4) {
        p.swap(0, 2)
    }
    Ok((pixels(x, y, raw), x as f32, y as f32))
}
fn coords(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y) - BAR)
}
fn viewport(w: &Window) -> (f32, f32) {
    (
        w.viewport_size().width.into(),
        f32::from(w.viewport_size().height) - BAR,
    )
}
fn anchored(offset: f32, point: f32, ratio: f32) -> f32 {
    point * (1. - ratio) + offset * ratio
}
impl Viewer {
    fn load(&mut self, i: usize, turn: u8, cx: &mut Context<Self>) {
        let path = self.files[i].clone();
        self.seq += 1;
        let seq = self.seq;
        let rotate = self.frame.is_some() && i == self.index && turn != self.turn;
        let task = cx
            .background_executor()
            .spawn(async move { decode(path, turn) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if seq != s.seq {
                    return;
                }
                match result {
                    Err(e) => s.error = e,
                    Ok((img, x, y)) => {
                        s.caption = format!(
                            "Cratelog · {} · {} × {} · {}/{}",
                            catalog::name(&s.files[i]),
                            x,
                            y,
                            i + 1,
                            s.files.len()
                        );
                        s.index = i;
                        s.turn = turn;
                        s.frame = Some((img, x, y));
                        s.error.clear();
                        s.pan = (0., 0.);
                        s.locked = None;
                        s.drag = None;
                        if !rotate {
                            s.zoom = 1.;
                            s.refit = true
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.files.len() > 1 {
            self.load(
                (self.index as isize + delta).rem_euclid(self.files.len() as isize) as usize,
                0,
                cx,
            )
        }
    }
    fn scale(&mut self, by: f32, p: Option<(f32, f32)>, w: &mut Window, cx: &mut Context<Self>) {
        let Some((_, x, y)) = self.frame else { return };
        let (a, b) = viewport(w);
        let (mx, my) = p.unwrap_or((a / 2., b / 2.));
        let k = *self.locked.get_or_insert_with(|| fit(a, b, x, y));
        let old = self.zoom;
        self.zoom = (old * by).clamp(0.25, 8.);
        let r = self.zoom / old;
        self.pan = (
            anchored(self.pan.0, mx - a / 2., r),
            anchored(self.pan.1, my - b / 2., r),
        );
        if r > 1. && !w.is_maximized() && !w.is_fullscreen() {
            let now = w.bounds();
            let screen = area(w, cx);
            let width = a.max(x * k * self.zoom + 24.);
            let height = BAR + b.max(y * k * self.zoom + 24.);
            let next = if cfg!(target_os = "macos") {
                growth_bounds(now, screen, width, height)
            } else {
                centered(now, screen, width, height)
            };
            if next.size == now.size {
                cx.notify();
                return;
            }
            self.pan.0 += f32::from(now.center().x - next.center().x);
            self.pan.1 += f32::from(now.center().y - next.center().y);
            place(w, next, cx);
        }
        cx.notify()
    }
    fn document(&self, cx: &Context<Self>) -> AnyElement {
        let mut body = col().gap_3().px_6().py_5().min_w_0();
        for (i, item) in native::list(&self.data["items"]).iter().enumerate() {
            if num(&item[0]) as usize != self.raw as usize {
                continue;
            }
            let label = txt(&item[3]);
            if item[1] == "picture" {
                body = body.child(
                    img(PathBuf::from(label))
                        .w_full()
                        .h(px(340.))
                        .object_fit(ObjectFit::Contain),
                )
            } else {
                let text = if self.raw {
                    format!("~~~~text\n{label}\n~~~~")
                } else {
                    label
                };
                body = body.child(TextView::markdown(("reading", i), text).selectable(true))
            }
        }
        let mut footer = row().p_3().gap_2().border_t_1().border_color(rgb(0x414950));
        for k in ["raw", "copy", "close"] {
            if k == "copy" {
                footer = footer.child(div().flex_1())
            }
            footer = footer.child(
                row()
                    .id(k)
                    .px_3()
                    .h(px(32.))
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(if self.raw && k == "raw" {
                        0x965421
                    } else {
                        0x353c45
                    }))
                    .hover(|d| d.bg(rgb(0x535a62)))
                    .child(txt(&self.data[k]))
                    .on_click(cx.listener(move |s, _, w, cx| match k {
                        "copy" => {
                            cx.write_to_clipboard(ClipboardItem::new_string(txt(&s.data["source"])))
                        }
                        "raw" => {
                            s.raw = !s.raw;
                            cx.notify()
                        }
                        _ => w.remove_window(),
                    })),
            )
        }
        col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .id(("document", self.raw as usize))
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(footer)
            .into_any_element()
    }
    fn photo(&self, w: &Window, cx: &Context<Self>) -> AnyElement {
        let (a, b) = viewport(w);
        let mut body = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(0x151719))
            .id("photo");
        if let Some((frame, x, y)) = &self.frame {
            let k = self.locked.unwrap_or_else(|| fit(a, b, *x, *y)) * self.zoom;
            body = body.child(
                img(frame.clone())
                    .absolute()
                    .left(px((a - x * k) / 2. + self.pan.0))
                    .top(px((b - y * k) / 2. + self.pan.1))
                    .w(px(x * k))
                    .h(px(y * k)),
            )
        }
        if let Some((mx, my)) = self.pointer {
            if my < 64. && my >= 0. {
                for (i, caption) in ["↻", "+", "−"].iter().enumerate() {
                    let x = a / 2. + (i as f32 - 1.) * 42.;
                    body = body.child(
                        row()
                            .absolute()
                            .left(px(x - 16.))
                            .top(px(11.))
                            .size(px(32.))
                            .rounded_full()
                            .justify_center()
                            .bg(rgba(if (mx - x).abs() <= 16. && (my - 27.).abs() <= 16. {
                                0x1e2124c0
                            } else {
                                0x1e212480
                            }))
                            .text_size(px(21.))
                            .child(*caption),
                    )
                }
            }
            if self.files.len() > 1 {
                let right = mx >= a / 2.;
                body = body.child(
                    div()
                        .absolute()
                        .bottom(px(7.))
                        .left(px(if right { a - 34. } else { 18. }))
                        .text_size(px(30.))
                        .text_color(rgba(0xffffff90))
                        .child(if right { "›" } else { "‹" }),
                )
            }
        }
        if !self.error.is_empty() {
            body = body.child(
                div()
                    .absolute()
                    .top(px(60.))
                    .p_3()
                    .bg(rgb(PANEL))
                    .child(self.error.clone()),
            )
        }
        body.on_hover(cx.listener(|s, over: &bool, _, cx| {
            if !*over {
                s.pointer = None;
                cx.notify()
            }
        }))
        .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
            let (x, y) = coords(e.position);
            s.pointer = Some((x, y));
            if e.pressed_button == Some(MouseButton::Left) {
                if let Some((sx, sy, ox, oy, moved)) = &mut s.drag {
                    let (dx, dy) = (x - *sx, y - *sy);
                    *moved |= dx.abs() + dy.abs() > 4.;
                    if *moved {
                        s.pan = (*ox + dx, *oy + dy)
                    }
                }
            } else {
                s.drag = None
            }
            cx.notify()
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|s, e: &MouseDownEvent, w, cx| {
                let (x, y) = coords(e.position);
                s.drag = None;
                let dx = x - viewport(w).0 / 2.;
                if (y - 27.).abs() <= 16. {
                    if (dx + 42.).abs() <= 16. {
                        s.load(s.index, (s.turn + 1) % 4, cx);
                        return;
                    }
                    if dx.abs() <= 16. {
                        s.scale(1.2, None, w, cx);
                        return;
                    }
                    if (dx - 42.).abs() <= 16. {
                        s.scale(1. / 1.2, None, w, cx);
                        return;
                    }
                }
                s.drag = Some((x, y, s.pan.0, s.pan.1, false))
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, e: &MouseUpEvent, w, cx| {
                if let Some((x, y, _, _, false)) = s.drag.take() {
                    let p = coords(e.position);
                    if (p.0 - x).abs() + (p.1 - y).abs() <= 4. {
                        s.step(if p.0 < viewport(w).0 / 2. { -1 } else { 1 }, cx)
                    }
                }
            }),
        )
        .on_pinch(cx.listener(|s, e: &PinchEvent, w, cx| {
            if e.delta != 0. {
                s.drag = None;
                s.scale(pinch_ratio(e.delta), Some(coords(e.position)), w, cx);
                cx.stop_propagation();
            }
        }))
        .on_scroll(cx.listener(|s, e: &ScrollEvent, w, cx| {
            let delta = e.delta.pixel_delta(px(12.));
            if matches!(e.delta, ScrollDelta::Pixels(_)) && !e.modifiers.control {
                s.pan.0 += f32::from(delta.x);
                s.pan.1 += f32::from(delta.y);
                cx.notify()
            } else {
                s.scale(
                    ((f32::from(delta.y) / 12.).clamp(-3., 3.) * 0.14).exp(),
                    Some(coords(e.position)),
                    w,
                    cx,
                )
            }
        }))
        .into_any_element()
    }
}
impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.refit {
            self.refit = false;
            if let Some((_, x, y)) = self.frame {
                let b = fit_window(self.parent, area(w, cx), x, y);
                w.defer(cx, move |w, cx| place(w, b, cx));
            }
        }
        if w.window_title() != self.caption {
            w.set_window_title(&self.caption)
        }
        col()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(PANEL))
            .text_color(rgb(0xeff1f4))
            .font_family(if cfg!(windows) {
                "Microsoft YaHei UI"
            } else {
                "PingFang SC"
            })
            .text_size(px(14.))
            .child(
                TitleBar::new()
                    .h(px(BAR))
                    .bg(rgb(PANEL))
                    .border_b_0()
                    .child(
                        div()
                            .max_w((w.viewport_size().width - px(146.)).max(px(55.)))
                            .px_2()
                            .truncate()
                            .child(
                                if !self.files.is_empty() && w.viewport_size().width < px(460.) {
                                    catalog::name(&self.files[self.index])
                                } else {
                                    self.caption.clone()
                                },
                            ),
                    ),
            )
            .child(if self.files.is_empty() {
                self.document(cx)
            } else {
                self.photo(w, cx)
            })
            .on_key_down(cx.listener(
                |s, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                    "escape" => w.remove_window(),
                    "left" => s.step(-1, cx),
                    "space" | "right" => s.step(1, cx),
                    _ => (),
                },
            ))
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn photo_fit_and_zoom() {
    assert_eq!(fit(800., 600., 200., 100.), 1.);
    assert_eq!(fit(824., 624., 1600., 600.), 0.5);
    assert_eq!(anchored(12., 60., 2.), -36.);
    let mut pan = 0.;
    for _ in 0..32 {
        pan = anchored(pan, 75., 1.02);
    }
    assert!(((75. - pan) / 1.02_f32.powi(32) - 75.).abs() < 0.001);
    let screen = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(700.)));
    let b = fit_window(screen, screen, 300., 400.);
    let larger = growth_bounds(b, screen, 500., 600.);
    assert_eq!(larger.center(), b.center());
    let cap = growth_bounds(larger, screen, 5000., 4000.);
    assert_eq!(cap.origin, point(px(8.), px(8.)));
    assert_eq!(cap.size, size(px(984.), px(684.)));
    let edge = Bounds::new(point(px(8.), px(8.)), size(px(300.), px(200.)));
    let grown = growth_bounds(edge, screen, 600., 500.);
    assert_eq!(grown.origin, edge.origin);
    assert_eq!(edge.center().y - grown.center().y, px(-150.));
    assert_eq!(b.center(), screen.center());
    assert_eq!(b.size, size(px(324.), px(460.)));
}
