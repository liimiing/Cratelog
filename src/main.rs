#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use gpui_kit::component::TitleBar;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{Theme, ThemeMode, text::TextView},
    *,
};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, sync_channel},
    time::Duration,
};
fn spinner() -> impl IntoElement {
    gpui_kit::component::spinner::Spinner::new().color(rgb(ORANGE).into())
}
fn pinch_ratio(delta: f32) -> f32 {
    if delta.is_finite() {
        (1. + delta).clamp(0.25, 4.)
    } else {
        1.
    }
}
const ORANGE: u32 = 0xf6a553;
const DIM: u32 = 0x9da6b1;
const PANEL: u32 = 0x20252b;
fn resource_root(dir: &Path) -> PathBuf {
    if dir.ends_with("Contents/MacOS") {
        return dir.parent().unwrap().join("Resources");
    }
    if dir.join("assets").is_dir() {
        dir.into()
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }
}
fn home() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| resource_root(std::env::current_exe().unwrap().parent().unwrap()))
        .clone()
}
fn media_tool(name: &str) -> PathBuf {
    if cfg!(windows) {
        return home().join("runtime").join(format!("{name}.exe"));
    }
    ["/opt/homebrew/bin", "/usr/local/bin"]
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| name.into())
}
fn cmd(path: PathBuf) -> Command {
    let mut c = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c.current_dir(home());
    c
}
use std::sync::Arc;
type FrameImage = Arc<RenderImage>;
fn pixels(w: u32, h: u32, data: Vec<u8>) -> FrameImage {
    let buffer = image::RgbaImage::from_raw(w, h, data).unwrap();
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}
mod catalog;
mod deck;
mod forms;
mod math;
mod mpv;
mod native;
mod online;
mod organizer;
mod player;
mod rename;
mod review;
mod selection;
mod services;
mod spectrum;
mod storage;
mod surface;
use spectrum::Analyzer;
mod sync;
mod tags;
mod viewer;
use gpui_kit::component::{scroll::Scrollbar, tooltip::Tooltip};
use std::{
    cell::Cell,
    collections::BTreeSet,
    io::Write,
    rc::Rc,
    sync::mpsc::{Sender, channel},
};
fn layout_path() -> PathBuf {
    std::env::var_os("CRATELOG_LAB_STATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            if let Some(path) = player::mac_state_dir() {
                return path;
            }
            home()
        })
        .join("window.json.local")
}
fn layout(cx: &App) -> WindowBounds {
    let saved: Value = std::fs::read(layout_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut b = Bounds::new(
        point(px(num(&saved[0]) as f32), px(num(&saved[1]) as f32)),
        size(px(num(&saved[2]) as f32), px(num(&saved[3]) as f32)),
    );
    let valid = cx.displays().iter().any(|d| {
        let a = d.visible_bounds();
        a.contains(&point(b.origin.x + px(90.), b.origin.y + px(20.)))
            && b.size.width <= a.size.width
            && b.size.height <= a.size.height
    });
    if !valid || b.size.width < px(990.) || b.size.height < px(620.) {
        let area = cx
            .primary_display()
            .map(|d| d.visible_bounds().size)
            .unwrap_or(size(px(1270.), px(860.)));
        b = Bounds::centered(
            None,
            size(
                px(1270.).min(area.width - px(24.)),
                px(810.).min(area.height - px(58.)),
            ),
            cx,
        );
    }
    if flag(&saved[4]) {
        WindowBounds::Maximized(b)
    } else {
        WindowBounds::Windowed(b)
    }
}
fn remember(w: &Window) {
    let b = w.window_bounds().get_bounds();
    let record = json!([
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
        w.is_maximized()
    ]);
    let path = layout_path();
    if let Err(e) = storage::save(&path, record.to_string().as_bytes(), &native::stamp(&path)) {
        eprintln!("Window layout · {e}");
    }
}
use serde_json::json;
fn txt(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}
fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn clock(s: f64) -> String {
    format!("{:02}:{:02}", s as u64 / 60, s as u64 % 60)
}
fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn small(t: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(DIM))
        .child(t.into())
}
fn title(t: String) -> Div {
    div()
        .text_size(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .truncate()
        .child(t)
}
// A display curve, not a loudness measurement. Keep the axis and raster in sync.
fn bar_fraction(db: f32) -> f32 {
    (1.0 + db / 100.).clamp(0., 1.).powf(1.6)
}
#[cfg(test)]
fn shape_spectrum(frame: &mut [u8]) {
    const STRIDE: usize = 1200 * 4;
    const ROWS: usize = 180;
    static MAP: std::sync::OnceLock<[usize; ROWS]> = std::sync::OnceLock::new();
    let map = MAP.get_or_init(|| {
        let mut source = 0;
        std::array::from_fn(|y| {
            let level = (ROWS - y) as f32 / ROWS as f32;
            while source + 1 < ROWS
                && bar_fraction(-100. * (source + 1) as f32 / ROWS as f32) >= level
            {
                source += 1;
            }
            // Keep a one-row trace for the weakest visible bins.
            if y == ROWS - 1 { y } else { source }
        })
    });
    // All source rows are above their targets. Copy bottom up to avoid a second buffer.
    for (y, &source) in map.iter().enumerate().rev() {
        if y != source {
            frame.copy_within(source * STRIDE..(source + 1) * STRIDE, y * STRIDE)
        }
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn display_curve_preserves_range() {
    assert_eq!(bar_fraction(0.), 1.);
    assert_eq!(bar_fraction(-100.), 0.);
    for rows in [0usize, 1, 18, 45, 72, 90, 144, 180] {
        let mut data = vec![0u8; 1200 * 4 * 180];
        for row in data.chunks_exact_mut(4800).rev().take(rows) {
            row[2] = 255;
        }
        shape_spectrum(&mut data);
        let expected = (180. * bar_fraction(rows as f32 / 1.8 - 100.)).floor() as usize;
        let actual = data
            .chunks_exact(4800)
            .rev()
            .take_while(|row| row[2] == 255)
            .count();
        assert!(actual.abs_diff(expected) <= 1);
        assert_eq!(actual > 0, rows > 0);
    }
}
// Bound the impact of mpv IPC jitter without delaying seeks.
const CLOCK_LIMIT: f64 = 2.;
fn spectrum_origin(estimate: f64, reported: f64) -> f64 {
    let error = reported - estimate;
    if error.abs() < 0.035 {
        estimate
    } else if error.abs() < 0.15 {
        estimate + error.clamp(-0.001, 0.001)
    } else {
        reported
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn display_jitter() {
    for hz in [60, 120] {
        let mut count = 0;
        for tick in 0..(hz * 5) {
            let now = tick as f64 / hz as f64;
            let pos = spectrum_origin(now, now + if tick % 2 == 0 { 0.025 } else { -0.021 });
            if count as f64 * spectrum::STEP <= pos + 0.002 {
                count += 1;
            }
        }
        assert_eq!(count, 300);
    }
    assert_eq!(spectrum_origin(10., 1.), 1.);
}
type Rect = Rc<Cell<Bounds<Pixels>>>;
struct Library {
    browser: Entity<Pane>,
    transport: Entity<Pane>,
    plot: Entity<Pane>,
    panel: forms::Panel,
    focus_back: bool,
    tx: Sender<Value>,
    state: Value,
    album: Value,
    labels: Value,
    tree: Vec<Value>,
    selected: BTreeSet<usize>,
    anchor: usize,
    files: bool,
    popup: Value,
    viewers: viewer::Windows,
    organizer: Option<forms::Panel>,
    menu: Option<(usize, Point<Pixels>)>,
    focus: FocusHandle,
    split: [f32; 2],
    drag: usize,
    rects: [Rect; 3],
    spectrum: Option<Arc<spectrum::Bars>>,
    deck: deck::Deck,
    stopped: Receiver<()>,
    subs: Option<Vec<PathBuf>>,
    deck_rect: Rect,
    expanded: bool,
    preview: Option<f64>,
    analyzer: Option<Analyzer>,
    display_clock: Option<(std::time::Instant, f64)>,
    frame_pending: bool,
    visible: bool,
    error: String,
    tree_scroll: UniformListScrollHandle,
    scroll: UniformListScrollHandle,
}
gpui_kit::actions!(cratelog, [QuitCratelog]);
fn quit_label() -> &'static str {
    let locale = sys_locale::get_locale().unwrap_or_default();
    match locale.split(['-', '_']).next().unwrap_or_default() {
        "zh" if locale.contains("Hant") || locale.contains("TW") || locale.contains("HK") => {
            "結束 Cratelog"
        }
        "zh" => "退出 Cratelog",
        "ja" => "Cratelog を終了",
        "ko" => "Cratelog 종료",
        "fr" => "Quitter Cratelog",
        "de" => "Cratelog beenden",
        "es" => "Salir de Cratelog",
        "pt" => "Sair do Cratelog",
        "ru" => "Завершить Cratelog",
        "ar" => "إنهاء Cratelog",
        "hi" => "Cratelog से बाहर निकलें",
        _ => "Quit Cratelog",
    }
}
impl Library {
    fn prepare_close(&mut self, w: &Window, cx: &mut Context<Self>) -> bool {
        if flag(&self.state["busy"]) || flag(&self.state["running"]) || flag(&self.state["modal"]) {
            self.error = self.label("status") + " · " + &txt(&self.state["status"]);
            cx.notify();
            return false;
        }
        self.viewers.close(cx);
        remember(w);
        self.send("quit", Value::Null);
        let _ = self.stopped.recv_timeout(Duration::from_secs(3));
        true
    }
    // Display-link paced, nonblocking on both platforms.
    fn schedule_spectrum(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.visible
            || self.frame_pending
            || self.analyzer.as_ref().is_none_or(|a| a.ended)
            || self.state["playback"] != "playing"
            || flag(&self.state["buffering"])
            || self.deck.full
        {
            return;
        }
        self.frame_pending = true;
        let weak = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            let _ = weak.update(cx, |s, cx| {
                s.frame_pending = false;
                if !s.visible
                    || s.state["playback"] != "playing"
                    || flag(&s.state["buffering"])
                    || s.deck.full
                {
                    return;
                }
                let Some((at, position)) = s.display_clock else {
                    return;
                };
                let age = at.elapsed().as_secs_f64();
                if age > CLOCK_LIMIT {
                    return;
                }
                if s.present_spectrum(position + age) {
                    App::notify(cx, s.plot.entity_id());
                }
                s.schedule_spectrum(w, cx);
            });
        });
    }
    fn present_spectrum(&mut self, pos: f64) -> bool {
        if let Some(frame) = self.analyzer.as_mut().and_then(|a| a.due(pos)) {
            self.spectrum = Some(frame);
            true
        } else {
            false
        }
    }
    fn refresh_cover(album: &mut Value, version: u64, cx: &mut Context<Self>) {
        if let Some(path) = album["cover"].as_str().filter(|s| !s.is_empty()) {
            ImageSource::from(Path::new(path)).remove_asset(cx);
        }
        album["cover_version"] = json!(version.wrapping_add(1));
    }
    fn watch_cover(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok((rev, dir, folder, current)) = this.update(cx, |s, _| {
                    (
                        s.album["revision"].clone(),
                        txt(&s.album["path"]),
                        txt(&s.album["folder_stamp"]),
                        PathBuf::from(txt(&s.album["cover"])),
                    )
                }) else {
                    break;
                };
                if dir.is_empty() {
                    continue;
                }
                let (picture, stamp, next) = cx
                    .background_executor()
                    .spawn(async move { catalog::check_cover(Path::new(&dir), &folder, current) })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if s.album["revision"] != rev {
                            return;
                        }
                        s.album["folder_stamp"] = json!(next);
                        if s.album["cover"] != json!(picture) || s.album["cover_stamp"] != stamp {
                            s.album["cover"] = json!(picture);
                            s.album["cover_stamp"] = json!(stamp);
                            let version = s.album["cover_version"].as_u64().unwrap_or_default();
                            Self::refresh_cover(&mut s.album, version, cx);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::watch_cover(cx);
        let (tx, rx, stopped) = player::connect();
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        if cfg!(target_os = "macos") {
            let main = Window::window_handle(w);
            let weak = cx.weak_entity();
            App::on_action(cx, move |_: &QuitCratelog, cx| {
                let weak = weak.clone();
                // Leave key dispatch first. The active window may be a viewer or the main window.
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, w, cx| {
                        if weak
                            .update(cx, |s, cx| s.prepare_close(w, cx))
                            .unwrap_or(true)
                        {
                            w.remove_window();
                        } else {
                            w.activate_window();
                        }
                    });
                });
            });
            cx.bind_keys([KeyBinding::new("cmd-q", QuitCratelog, None)]);
            cx.set_menus([
                Menu::new("Cratelog").items([MenuItem::action(quit_label(), QuitCratelog)])
            ]);
        }
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            weak.update(cx, |s, cx| s.prepare_close(w, cx))
                .unwrap_or(true)
        });
        let owner = cx.weak_entity();
        w.observe_window_visibility(move |visibility, _, cx| {
            let _ = owner.update(cx, |s, cx| {
                s.visible = visibility.is_visible();
                if s.visible {
                    cx.notify();
                }
            });
        })
        .detach();
        let mut observed_at = std::time::Instant::now();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let mut redraw = false;
                        for mut v in rx.try_iter().take(60) {
                            redraw |= !only_position(&s.state, &v);
                            if flag(&v["review_saved"])
                                || flag(&v["rename_saved"])
                                || v["error"].is_string()
                            {
                                s.viewers.modal_result(v["error"].as_str(), cx);
                            }
                            if v.get("sheet").is_some() {
                                s.receive_sheet(&mut v);
                                s.focus_back = !s.panel.open();
                                s.menu = None;
                            }
                            if v["popup"].is_string() {
                                if v["popup"] == "discogs" || v["popup"] == "rename" {
                                    s.panel.status.clear();
                                    s.menu = None;
                                }
                                s.popup = v.take();
                            }
                            if let Some(msg) = v["notice"].as_str() {
                                s.panel.status = msg.to_string();
                            }
                            if let Some(url) = v["web"].as_str() {
                                cx.open_url(url);
                            }
                            if let Some(t) = v["clipboard"].as_str() {
                                cx.write_to_clipboard(ClipboardItem::new_string(t.to_owned()));
                            }
                            if v["subs"].is_array() {
                                s.subs = serde_json::from_value(v["subs"].take()).ok();
                            }

                            if flag(&v["activate"]) {
                                cx.activate(true);
                            }
                            if v["error"].is_string() {
                                s.error = txt(&v["error"])
                            }
                            if v["labels"].is_object() {
                                s.labels = v["labels"].take();
                                s.files = flag(&v["files"]);
                                for i in 0..2 {
                                    s.split[i] = (num(&v["ratios"][i]) as f32).clamp(0.14, 0.55)
                                }
                            }
                            if v["tree"].is_array() {
                                s.tree =
                                    serde_json::from_value(v["tree"].take()).unwrap_or_default()
                            }
                            if v["album"].is_object() {
                                if s.album["path"] != v["album"]["path"] {
                                    s.menu = None;
                                    s.anchor = 0;
                                    s.selected.clear();
                                    s.scroll = Default::default()
                                }
                                let version = s.album["cover_version"].as_u64().unwrap_or_default();
                                s.album = v["album"].take();
                                Self::refresh_cover(&mut s.album, version, cx);
                                if let Some(i) = s.tree.iter().position(|t| t[0] == s.album["path"])
                                {
                                    s.tree_scroll.scroll_to_item(i, ScrollStrategy::Center)
                                }
                            }
                            if let Some(a) = v["selection"].as_array() {
                                let items: BTreeSet<_> =
                                    a.iter().map(|i| num(i) as usize).collect();
                                if items != s.selected {
                                    s.selected = items;
                                    if let Some(&i) = s.selected.first() {
                                        s.anchor = i;
                                        s.scroll.scroll_to_item(i, ScrollStrategy::Center)
                                    }
                                }
                            }
                            if v["state"].is_object() {
                                if s.state["spectrum_epoch"] != v["state"]["spectrum_epoch"] {
                                    s.analyzer = None;
                                    s.spectrum = None;
                                    s.display_clock = None;
                                    observed_at = std::time::Instant::now();
                                }
                                if s.state["audio"] != v["state"]["audio"]
                                    || s.state["start"] != v["state"]["start"]
                                    || s.state["position"] != v["state"]["position"]
                                    || s.state["buffering"] != v["state"]["buffering"]
                                    || s.state["playback"] != v["state"]["playback"]
                                {
                                    observed_at = std::time::Instant::now();
                                }
                                s.state = v["state"].take();
                                if !flag(&s.state["modal"]) {
                                    s.error.clear()
                                }
                                if !s.ready() {
                                    s.menu = None;
                                }
                            }
                        }
                        if s.deck.active {
                            let size = s.deck_rect.get().size;
                            match s.deck.tick(
                                &s.album,
                                &s.state,
                                size.width.into(),
                                size.height.into(),
                            ) {
                                Ok(Some(frame)) => {
                                    if let Some(old) = s.deck.picture.replace(frame) {
                                        cx.drop_image(old, None)
                                    }
                                    redraw = true;
                                }
                                Ok(None) => (),
                                Err(err) => {
                                    s.deck.toggle(&s.state);
                                    s.error = err;
                                    redraw = true;
                                }
                            }
                        } else if let Some(old) = s.deck.picture.take() {
                            cx.drop_image(old, None)
                        }
                        if !s.visible || s.deck.full || s.state["playback"] == "stopped" {
                            s.display_clock = None;
                            s.analyzer = None;
                            s.spectrum = None;
                        } else if matches!(s.state["playback"].as_str(), Some("playing" | "paused"))
                        {
                            let playing =
                                s.state["playback"] == "playing" && !flag(&s.state["buffering"]);
                            let raw = num(&s.state["position"]) + num(&s.state["start"]);
                            if !playing {
                                s.display_clock = None;
                            } else if s.display_clock.is_none_or(|(at, _)| at != observed_at) {
                                let origin = match s.display_clock {
                                    Some((at, prev)) if observed_at >= at => spectrum_origin(
                                        prev + observed_at.duration_since(at).as_secs_f64(),
                                        raw,
                                    ),
                                    _ => raw,
                                };
                                s.display_clock = Some((observed_at, origin));
                                if !s.frame_pending {
                                    App::notify(cx, s.plot.entity_id());
                                }
                            }
                            // Use the same interpolated clock for frame display and decoder resync.
                            let pos = s.display_clock.map_or(raw, |(at, start)| {
                                start + at.elapsed().as_secs_f64().min(CLOCK_LIMIT)
                            });
                            let path = s.state["audio"].as_str().unwrap_or_default();
                            if !path.is_empty()
                                && s.analyzer.as_ref().is_none_or(|a| {
                                    a.path != path
                                        || pos < a.next - 0.20
                                        || (!a.ended && pos > a.next + 1.)
                                })
                            {
                                s.spectrum = None;
                                s.analyzer = Analyzer::new(path.to_owned(), pos);
                                if s.analyzer.is_some() {
                                    App::notify(cx, s.plot.entity_id());
                                }
                            }
                            if !playing && s.present_spectrum(pos) {
                                App::notify(cx, s.plot.entity_id());
                            }
                        }
                        if redraw {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let owner = cx.weak_entity();
        let browser = cx.new(|_| Pane(owner.clone(), Region::Browser));
        let transport = cx.new(|_| Pane(owner.clone(), Region::Transport));
        let plot = cx.new(|_| Pane(owner, Region::Plot));
        cx.observe_self(|s, cx| {
            App::notify(cx, s.browser.entity_id());
            App::notify(cx, s.transport.entity_id());
        })
        .detach();
        Self {
            browser,
            transport,
            plot,
            stopped,
            panel: Default::default(),
            focus_back: false,
            subs: None,
            tx: tx.clone(),
            state: Value::Null,
            album: Value::Null,
            labels: Value::Null,
            tree: vec![],
            selected: BTreeSet::new(),
            anchor: 0,
            files: true,
            popup: Value::Null,
            viewers: Default::default(),
            organizer: None,
            menu: None,
            focus,
            split: [0.235, 0.31],
            drag: 0,
            rects: Default::default(),
            spectrum: None,
            deck: deck::Deck::new(tx),
            deck_rect: Default::default(),
            expanded: false,
            preview: None,
            analyzer: None,
            display_clock: None,
            frame_pending: false,
            visible: w.is_visible(),
            error: String::new(),
            tree_scroll: Default::default(),
            scroll: Default::default(),
        }
    }
    fn count(&self) -> usize {
        self.album["tracks"].as_array().map_or(0, Vec::len)
    }
    fn ready(&self) -> bool {
        flag(&self.state["ready"]) && self.state["path"] == self.album["path"]
    }
    fn label(&self, k: &str) -> String {
        self.labels[k].as_str().unwrap_or(k).to_string()
    }
    fn send(&self, op: &str, arg: Value) {
        let mut msg =
            json!({"op":op,"arg":arg,"path":self.album["path"],"rev":self.album["revision"]});
        if matches!(
            op,
            "select" | "play" | "tags" | "highlighted" | "selected" | "copytrack"
        ) {
            msg["selection"] = json!(self.selected)
        }
        let _ = self.tx.send(msg);
    }
    fn act(&mut self, k: &'static str, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if self.panel.open()
            && !matches!(
                k,
                "cancel"
                    | "play"
                    | "pause"
                    | "previous"
                    | "next"
                    | "stop"
                    | "sequential"
                    | "repeat"
                    | "repeat_one"
            )
        {
            return;
        }
        self.error.clear();
        self.menu = None;
        match k {
            "root" => {
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(self.label(k).into()),
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(mut paths))) = paths.await {
                        if let Some(p) = paths.pop() {
                            let _ = this.update(cx, |s, _| s.send("open", json!(p)));
                        }
                    }
                })
                .detach()
            }
            "menu" => self.menu = Some((usize::MAX, point(pos.x, pos.y + px(18.)))),

            "file" | "title" => {
                self.files = !self.files;
                self.send("files", json!(self.files))
            }
            "play" | "pause" => self.send("toggle", Value::Null),
            "sequential" | "repeat" | "repeat_one" => self.send("mode", Value::Null),
            "list" | "turntable" => {
                self.deck.toggle(&self.state);
                if self.deck.active
                    && self.state["playback"] != "stopped"
                    && self.state["mounted"].is_string()
                    && self.state["mounted"] != self.album["path"]
                {
                    if self.count() > 0 {
                        self.deck.offer(txt(&self.album["path"]));
                    }
                    self.send("navigate", self.state["mounted"].clone())
                }
            }
            _ => self.send(k, Value::Null),
        }
        cx.notify()
    }
    fn button(
        &self,
        k: &'static str,
        icon: bool,
        enabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let enabled = enabled
            && !(flag(&self.state["busy"])
                && matches!(
                    k,
                    "review" | "highlighted" | "selected" | "organize" | "settings" | "about"
                ));
        let label = if k == "cancel" && flag(&self.state["busy"]) {
            txt(&self.state["cancel_label"])
        } else if k == "review" && self.ready() {
            txt(&self.state["review"])
        } else {
            self.label(k)
        };
        let tip = label.clone();
        let transport = matches!(
            k,
            "previous"
                | "play"
                | "pause"
                | "stop"
                | "next"
                | "sequential"
                | "repeat"
                | "repeat_one"
                | "turntable"
                | "list"
        );
        let active = k == "root";
        row()
            .id(k)
            .when(transport, |d| d.w(px(108.)))
            .when(matches!(k, "sequential" | "repeat" | "repeat_one"), |d| {
                d.ml(px(9.)).mr(px(6.))
            })
            .justify_center()
            .flex_shrink_0()
            .h(px(if icon { 34. } else { 32. }))
            .px(px(if icon { 9. } else { 10. }))
            .rounded_md()
            .bg(rgb(if active && enabled {
                0x9c5523
            } else {
                0x30363e
            }))
            .text_color(rgb(if enabled { 0xf1f3f5 } else { 0x828a95 }))
            .text_size(px(13.))
            .when(icon, |d| {
                d.child(
                    img(home().join(format!(
                        "assets/icons/{k}{}.png",
                        if enabled { "" } else { "-off" }
                    )))
                    .size(px(20.)),
                )
            })
            .when(!icon, |d| d.child(label))
            .when(flag(&self.state["tips"]) && self.menu.is_none(), |d| {
                d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            })
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(rgb(if active { 0xb86a2f } else { 0x46505b })))
                    .on_click(
                        cx.listener(move |s, e: &ClickEvent, _, cx| s.act(k, e.position(), cx)),
                    )
            })
    }
    fn pointer(&mut self, p: Point<Pixels>, w: &Window, cx: &mut Context<Self>) {
        let x = f32::from(p.x);
        let width = f32::from(w.viewport_size().width);
        match self.drag {
            1 | 2 => {
                self.split[self.drag - 1] =
                    (x / width).clamp(0.15, if self.drag == 1 { 0.43 } else { 0.54 });
                cx.notify()
            }
            3..=5 => {
                let r = self.rects[self.drag - 3].get();
                let q =
                    ((x - f32::from(r.origin.x)) / f32::from(r.size.width).max(1.)).clamp(0., 1.);
                if self.drag == 3 {
                    self.send("volume", json!((q * 100.).round()))
                } else {
                    self.preview = Some(q as f64);
                    cx.notify();
                    self.send("seek", json!(q))
                }
            }
            _ => (),
        }
    }
    fn deck_event(&mut self, kind: &str, pt: Point<Pixels>, step: f32) {
        let b = self.deck_rect.get();
        let x = f32::from(pt.x - b.origin.x);
        let y = f32::from(pt.y - b.origin.y);
        self.deck.event(kind, x, y, step, &self.state, &self.album)
    }
    fn deck_view(&self, cx: &Context<Self>) -> AnyElement {
        let rect = self.deck_rect.clone();
        let d = &self.deck;
        let mut screen = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x101318))
            .when_some(d.picture.clone(), |s, p| {
                s.child(img(p).size_full().object_fit(ObjectFit::Fill))
            })
            .child(
                div()
                    .absolute()
                    .left(px(15.))
                    .top(px(12.))
                    .child(img(home().join("assets/icons/list.png")).size(px(22.))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(49.))
                    .top(px(8.))
                    .text_size(px(20.))
                    .text_color(rgb(if d.light { 0xf6d58b } else { DIM }))
                    .child(if d.light { "☼" } else { "☾" }),
            )
            .child(
                row()
                    .absolute()
                    .left(px(15.))
                    .bottom(px(10.))
                    .gap_4()
                    .child(
                        div()
                            .text_size(px(21.))
                            .child(if d.full { "⊡" } else { "⛶" }),
                    )
                    .child(small(format!(
                        "{:.2} RPM   {:+.1}%   ×{:.3}",
                        d.rpm,
                        d.pitch * 8.,
                        d.normal_rate()
                    ))),
            );
        if let Some(path) = &d.offered {
            screen = screen.child(
                div()
                    .absolute()
                    .right(px(12.))
                    .top(px(12.))
                    .max_w(relative(0.55))
                    .truncate()
                    .rounded_md()
                    .bg(rgba(0x0c1118be))
                    .px_2()
                    .py_1()
                    .child(catalog::name(Path::new(path))),
            );
        }
        if d.pad {
            screen = screen.child(
                div()
                    .absolute()
                    .right(px(10.))
                    .bottom(px(10.))
                    .w(px(166.))
                    .h(px(96.))
                    .rounded_lg()
                    .bg(rgba(0x0c1118b0))
                    .children(
                        deck::PAD
                            .iter()
                            .zip(["‹", "⌃", "↺", "›", "⌄"])
                            .map(|(p, t)| {
                                div()
                                    .absolute()
                                    .left(px(p.x - 10.))
                                    .top(px(p.y - 14.))
                                    .w(px(20.))
                                    .text_center()
                                    .text_size(px(18.))
                                    .child(t)
                            }),
                    ),
            );
        }
        if d.menu {
            let rows = self.album["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .skip(d.offset)
                .take(d.rows());
            screen = screen.child(
                col()
                    .absolute()
                    .left(px(10.))
                    .top(px(44.))
                    .w(px(370.))
                    .px_2()
                    .pb_2()
                    .bg(rgba(0x0c1118df))
                    .border_1()
                    .border_color(rgba(0xffffff28))
                    .rounded_lg()
                    .child(row().h(px(32.)).px_2().child(small(self.label("list"))))
                    .children(rows.map(|(i, t)| {
                        let active = d.cue.map(|v| v == i).unwrap_or_else(|| {
                            Path::new(&txt(&self.album["path"])).join(txt(&t[0]))
                                == Path::new(&txt(&self.state["identity"]))
                        });
                        row()
                            .h(px(28.))
                            .px_2()
                            .gap_2()
                            .rounded_md()
                            .when(active, |r| r.bg(rgba(0xffa64d28)).text_color(rgb(ORANGE)))
                            .child(format!("{:02}", i + 1))
                            .child(div().flex_1().truncate().child(txt(&t[5])))
                            .when(flag(&t[3]), |r| r.child("★"))
                            .when(flag(&t[4]), |r| r.child("✓"))
                    })),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(screen)
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(b) = bounds.first() {
                    rect.set(*b)
                }
            })
            .id("deck")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    s.deck_event("click", e.position, 0.);
                    cx.notify()
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, _| s.deck_event("release", e.position, 0.)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, _| s.deck_event("release", e.position, 0.)),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, _| {
                s.deck_event(
                    if e.pressed_button == Some(MouseButton::Left) {
                        "drag"
                    } else {
                        "hover"
                    },
                    e.position,
                    0.,
                )
            }))
            .on_hover(cx.listener(|s, over: &bool, _, _| {
                if !over {
                    s.deck_event("leave", point(px(0.), px(0.)), 0.)
                }
            }))
            .on_pinch(cx.listener(|s, e: &PinchEvent, _, cx| {
                if e.delta != 0. {
                    s.deck_event("pinch", e.position, pinch_ratio(e.delta));
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, _| {
                s.deck_event(
                    "wheel",
                    e.position,
                    f32::from(e.delta.pixel_delta(px(12.)).y) / 12.,
                )
            }))
            .into_any_element()
    }
    fn meter(&self, i: usize, body: Div, cx: &Context<Self>) -> impl IntoElement {
        let rect = self.rects[i].clone();
        div()
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .child(body.w_full())
            .on_children_prepainted(move |b, _, _| {
                if let Some(r) = b.first() {
                    rect.set(*r)
                }
            })
            .id(("meter", i))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.drag = i + 3;
                    s.pointer(e.position, w, cx)
                }),
            )
            .when(i == 0, |d| {
                d.on_scroll(cx.listener(|s, e: &ScrollEvent, _, _| {
                    s.send(
                        "volume",
                        json!(
                            num(&s.state["volume"])
                                + f32::from(e.delta.pixel_delta(px(12.)).y).signum() as f64 * 2.
                        ),
                    )
                }))
            })
            .when(i == 2, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|s, _, _, _| s.send("subtitle", Value::Null)),
                )
            })
    }
    fn splitter(&self, i: usize, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id(("split", i))
            .w(px(7.))
            .h_full()
            .bg(rgb(0x161a1e))
            .cursor_col_resize()
            .hover(|d| d.bg(rgb(0x946334)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |s, _, _, _| s.drag = i))
    }
    fn select(&mut self, i: usize, m: Modifiers) {
        if m.shift {
            self.selected = (self.anchor.min(i)..=self.anchor.max(i)).collect()
        } else {
            self.anchor = i;
            if m.control || m.platform {
                if !self.selected.insert(i) {
                    self.selected.remove(&i);
                }
            } else {
                self.selected = BTreeSet::from([i])
            }
        }
        self.send("select", Value::Null)
    }
}

// Keep the expensive list and control subtrees out of the spectrum's invalidation path.
enum Region {
    Browser,
    Transport,
    Plot,
}
struct Pane(WeakEntity<Library>, Region);
impl Render for Pane {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |s, cx| match self.1 {
                Region::Browser => s.render_browser(w, cx),
                Region::Transport => s.render_transport(cx),
                Region::Plot => s.render_plot(),
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn playback_invalidation() {
    let p = json!({"position":0.,"playback":"playing","identity":"a"});
    let mut v = json!({"state":p});
    v["state"]["position"] = json!(1.);
    assert!(only_position(&p, &v));
    v["state"]["playback"] = json!("paused");
    assert!(!only_position(&p, &v));
    v["state"] = p.clone();
    v["selection"] = json!([1]);
    assert!(!only_position(&p, &v));
}
fn only_position(previous: &Value, message: &Value) -> bool {
    let (Some(old), Some(new)) = (previous.as_object(), message["state"].as_object()) else {
        return false;
    };
    message.as_object().is_some_and(|m| m.len() == 1)
        && old.len() == new.len()
        && old.contains_key("position")
        && new
            .iter()
            .all(|(key, v)| key == "position" || old.get(key) == Some(v))
}
impl Library {
    fn render_browser(&mut self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        spectrum::note_browser();
        let width = f32::from(w.viewport_size().width);
        let ready = self.ready();
        let count = if ready { self.count() } else { 0 };
        let has_root = !txt(&self.state["root"]).is_empty();
        let tree = col()
            .relative()
            .h_full()
            .w(px(width * self.split[0]))
            .bg(rgb(PANEL))
            .p_2()
            .child(
                uniform_list(
                    "dirs",
                    self.tree.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|i| {
                                let v = &s.tree[i];
                                let path = v[0].clone();
                                let path2 = path.clone();
                                let here = s.state["path"] == path;
                                row()
                                    .w_full()
                                    .h(px(33.))
                                    .rounded_md()
                                    .pl(px((num(&v[2]) * 14.).min(130.) as f32))
                                    .bg(rgb(if here { 0x553825 } else { PANEL }))
                                    .when(flag(&v[4]) || here, |d| d.text_color(rgb(ORANGE)))
                                    .child(
                                        div()
                                            .id(("open", i))
                                            .cursor_pointer()
                                            .w(px(24.))
                                            .text_center()
                                            .child(if flag(&v[3]) { "▾" } else { "›" })
                                            .on_click(cx.listener(move |s, _, _, _| {
                                                s.send("expand", path.clone())
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id(("dir", i))
                                            .cursor_pointer()
                                            .flex_1()
                                            .truncate()
                                            .hover(|d| d.text_color(rgb(ORANGE)))
                                            .child(txt(&v[1]))
                                            .on_click(cx.listener(move |s, _, _, _| {
                                                if s.deck.active && path2 != s.album["path"] {
                                                    s.deck.offer(txt(&path2))
                                                } else {
                                                    s.deck.offered = None;
                                                    s.send("navigate", path2.clone())
                                                }
                                            })),
                                    )
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.tree_scroll)
                .size_full(),
            )
            .child(Scrollbar::vertical(&self.tree_scroll).viewport_from_layout());
        let cover = txt(&self.album["cover"]);
        let album = row()
            .gap_3()
            .p_3()
            .child(
                div()
                    .id("cover")
                    .when(ready && !cover.is_empty(), |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(|s, e: &ClickEvent, _, _| {
                                if e.click_count() == 2 {
                                    s.send("cover", Value::Null)
                                }
                            }))
                    })
                    .child(
                        img(if ready && !cover.is_empty() {
                            PathBuf::from(cover)
                        } else {
                            home().join("assets/cratelog.png")
                        })
                        .size(px(102.))
                        .object_fit(ObjectFit::Contain)
                        .rounded_md(),
                    ),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(title(if ready {
                        txt(&self.album["title"])
                    } else {
                        self.label("empty")
                    }))
                    .child(
                        small(if ready {
                            txt(&self.album["sub"])
                        } else {
                            String::new()
                        })
                        .truncate(),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap(px(5.))
                            .child(
                                div()
                                    .text_color(rgb(ORANGE))
                                    .child(txt(&self.state["rating"])),
                            )
                            .child(self.button("review", false, ready, cx))
                            .children(
                                [
                                    "menu",
                                    "document",
                                    "copy",
                                    "search",
                                    "remote",
                                    "highlighted",
                                    "selected",
                                ]
                                .map(|k| {
                                    let ok = ready
                                        && match k {
                                            "remote" => flag(&self.state["remote"]),
                                            "document" => flag(&self.state["md"]),
                                            "highlighted" | "selected" => !self.selected.is_empty(),
                                            _ => true,
                                        };
                                    self.button(k, true, ok, cx)
                                }),
                            ),
                    ),
            );
        let tracks = col()
            .flex_1()
            .min_h_0()
            .child(
                row()
                    .bg(rgb(0x282e35))
                    .px_3()
                    .h(px(40.))
                    .child(small("#").w(px(54.)))
                    .child(row().flex_1().child(self.button(
                        if self.files { "file" } else { "title" },
                        false,
                        true,
                        cx,
                    )))
                    .children(
                        ["time", "star", "check"]
                            .map(|k| small(self.label(k)).w(px(80.)).text_center().truncate()),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "tracks",
                            count,
                            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|i| {
                                        let t = &s.album["tracks"][i];
                                        let selected = s.selected.contains(&i);
                                        let active = Path::new(&txt(&s.album["path"]))
                                            .join(txt(&t[0]))
                                            == Path::new(&txt(&s.state["identity"]));
                                        let star = flag(&t[3]);
                                        let check = flag(&t[4]);
                                        row()
                                            .id(("track", i))
                                            .w_full()
                                            .h(px(34.))
                                            .px_3()
                                            .cursor_pointer()
                                            .bg(rgb(if selected {
                                                0x654128
                                            } else if active {
                                                0x33434b
                                            } else if i % 2 == 0 {
                                                PANEL
                                            } else {
                                                0x22282e
                                            }))
                                            .hover(move |d| {
                                                d.bg(rgb(if selected {
                                                    0x795235
                                                } else {
                                                    0x323a42
                                                }))
                                            })
                                            .child(
                                                div()
                                                    .w(px(54.))
                                                    .text_color(rgb(if active {
                                                        ORANGE
                                                    } else {
                                                        DIM
                                                    }))
                                                    .child(format!(
                                                        "{}{}",
                                                        if active { "▶ " } else { "" },
                                                        i + 1
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .pr_3()
                                                    .truncate()
                                                    .text_color(rgb(if star {
                                                        0xffc077
                                                    } else if check {
                                                        0x91d6bc
                                                    } else {
                                                        0xe9edf2
                                                    }))
                                                    .child(txt(&t[if s.files { 0 } else { 1 }])),
                                            )
                                            .child(
                                                small(if t[2].is_number() {
                                                    clock(num(&t[2]))
                                                } else {
                                                    "—".into()
                                                })
                                                .w(px(80.))
                                                .text_center(),
                                            )
                                            .children(
                                                [("highlighted", star), ("selected", check)].map(
                                                    |(k, on)| {
                                                        row().w(px(80.)).justify_center().when(
                                                            on,
                                                            |d| {
                                                                d.child(
                                                                    img(home().join(format!(
                                                                        "assets/icons/{k}.png"
                                                                    )))
                                                                    .size(px(16.)),
                                                                )
                                                            },
                                                        )
                                                    },
                                                ),
                                            )
                                            .on_click(cx.listener(
                                                move |s, e: &ClickEvent, _, cx| {
                                                    if e.modifiers().control
                                                        && cfg!(target_os = "macos")
                                                    {
                                                        s.menu = Some((i, e.position()))
                                                    } else {
                                                        s.select(i, e.modifiers());
                                                        if e.click_count() == 2 {
                                                            s.send("play", Value::Null)
                                                        }
                                                    }
                                                    cx.notify()
                                                },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                                    if !s.selected.contains(&i) {
                                                        s.select(i, Modifiers::default())
                                                    }
                                                    s.menu = Some((i, e.position));
                                                    cx.notify()
                                                }),
                                            )
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .child(Scrollbar::vertical(&self.scroll).viewport_from_layout()),
            );
        let body = if !has_root && !ready {
            col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(img(home().join("assets/cratelog.png")).size(px(90.)))
                .child(title("Cratelog".into()))
                .child(small(txt(&self.state["status"])))
                .child(
                    div()
                        .id("open-empty")
                        .cursor_pointer()
                        .bg(rgb(0x9c5523))
                        .rounded_md()
                        .px_5()
                        .py_2()
                        .child(self.label("root"))
                        .on_click(
                            cx.listener(|s, e: &ClickEvent, _, cx| s.act("root", e.position(), cx)),
                        ),
                )
                .into_any_element()
        } else {
            if self.deck.active {
                self.deck_view(cx)
            } else {
                tracks.into_any_element()
            }
        };
        let right = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(PANEL))
            .when(has_root || ready, |d| d.child(album))
            .child(body);

        row()
            .size_full()
            .min_h_0()
            .child(tree)
            .child(self.splitter(1, cx))
            .child(right)
            .into_any_element()
    }
    fn render_transport(&self, cx: &Context<Self>) -> AnyElement {
        let ready = self.ready();
        let count = if ready { self.count() } else { 0 };
        let playing = self.state["playback"] == "playing";
        let loaded = !txt(&self.state["audio"]).is_empty();
        let vol = num(&self.state["volume"]);

        let mode = match self.state["mode"].as_str() {
            Some("repeat") => "repeat",
            Some("repeat_one") => "repeat_one",
            _ => "sequential",
        };
        let controls = row()
            .w_full()
            .p_3()
            .gap(px(6.))
            .bg(rgb(PANEL))
            .children(
                [
                    "previous",
                    if playing { "pause" } else { "play" },
                    "stop",
                    "next",
                    mode,
                    if self.deck.active {
                        "list"
                    } else {
                        "turntable"
                    },
                ]
                .map(|k| {
                    self.button(
                        k,
                        true,
                        match k {
                            "stop" => loaded,
                            "turntable" | "list" => ready,
                            _ if k == mode => true,
                            _ => count > 0 || loaded,
                        },
                        cx,
                    )
                }),
            )
            .child(
                row()
                    .id("volume")
                    .when(flag(&self.state["tips"]), |d| {
                        let tip = self.label("volume");
                        d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    })
                    .ml(px(6.))
                    .w(px(200.))
                    .flex_shrink_0()
                    .child(
                        self.meter(
                            0,
                            div()
                                .relative()
                                .h(px(34.))
                                .bg(rgb(0x30363c))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative((vol / 100.).clamp(0., 1.) as f32))
                                        .bg(rgb(0x687a7b)),
                                )
                                .child(
                                    row()
                                        .absolute()
                                        .inset_0()
                                        .justify_center()
                                        .text_size(px(12.))
                                        .text_color(rgb(0xedf0ef))
                                        .child(format!("{vol:.0}%")),
                                ),
                            cx,
                        ),
                    ),
            );

        controls.into_any_element()
    }
    fn render_plot(&self) -> AnyElement {
        let loaded = !txt(&self.state["audio"]).is_empty();
        let style = &self.state["style"];
        let subtitle = txt(&self.state["subtitle"]);
        let duration = num(&self.state["duration"]);
        let pos = self.preview.map(|q| q * duration).unwrap_or_else(|| {
            self.display_clock.map_or_else(
                || num(&self.state["position"]),
                |(at, start)| {
                    (start + at.elapsed().as_secs_f64().min(CLOCK_LIMIT)
                        - num(&self.state["start"]))
                    .clamp(0., duration.max(0.))
                },
            )
        });
        let progress = (pos / duration.max(0.001)).clamp(0., 1.) as f32;
        let graph = div()
            .relative()
            .overflow_hidden()
            .h(px(95.))
            .bg(rgb(0))
            .when_some(self.spectrum.clone(), |d, bars| {
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, w, _| spectrum::paint(&bars, bounds, w),
                    )
                    .absolute()
                    .inset_0()
                    .size_full(),
                )
            })
            .when(loaded && duration > 0., |d| {
                d.when(progress > 0., |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h_full()
                            .w(relative(progress))
                            .bg(rgba(0x88929b2d))
                            .border_r_1()
                            .border_color(rgba(0x99a3aa6f)),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .right(px(14.))
                        .bottom(px(10.))
                        .text_size(px(23.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgba(0xffffff9f))
                        .child(format!("{} / {}", clock(pos), clock(duration))),
                )
            })
            .when(!subtitle.is_empty(), |d| {
                d.child(
                    row().absolute().inset_0().justify_center().child(
                        div()
                            .bg(rgba(0x101316cc))
                            .px_3()
                            .text_center()
                            .when(!txt(&style["font"]).is_empty(), |t| {
                                t.font_family(txt(&style["font"]))
                            })
                            .text_color(rgb(u32::from_str_radix(
                                txt(&style["color"]).trim_start_matches('#'),
                                16,
                            )
                            .unwrap_or(0xffffff)))
                            .text_size(px(num(&style["size"]) as f32))
                            .when(flag(&style["bold"]), |v| v.font_weight(FontWeight::BOLD))
                            .child(subtitle),
                    ),
                )
            });

        graph.w_full().into_any_element()
    }
}
impl Render for Library {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.schedule_spectrum(w, cx);
        let ready = self.ready();
        let busy = flag(&self.state["busy"]);
        let has_root = !txt(&self.state["root"]).is_empty();
        let width = f32::from(w.viewport_size().width);
        // Reserve a real drag region even when translated button captions are wide.
        let actions = [
            "root", "refresh", "organize", "sync", "batch", "cancel", "resolve", "settings",
            "about",
        ];
        let estimated: f32 = actions
            .iter()
            .map(|k| {
                self.label(k)
                    .chars()
                    .map(|c| if c.is_ascii() { 8.0 } else { 14.0 })
                    .sum::<f32>()
                    + 28.
            })
            .sum();
        let inline = width >= estimated + 355. + if cfg!(target_os = "macos") { 65. } else { 0. };
        let toolbar = row()
            .gap(px(6.))
            .when(!inline, |r| r.flex_wrap().px_3().pb_2().bg(rgb(PANEL)))
            .children(actions.map(|k| {
                let enabled = match k {
                    "sync" | "resolve" => ready && !busy,
                    "batch" => has_root && !busy,
                    "refresh" => has_root,
                    "cancel" => busy,
                    _ => true,
                };
                div()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation()
                    })
                    .child(self.button(k, false, enabled, cx))
            }));
        let brand = row()
            .gap_2()
            .pl_2()
            .pr_4()
            .h_full()
            .child(img(home().join("assets/cratelog.png")).size(px(30.)))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Cratelog"),
            );
        let chrome = TitleBar::new()
            .h(px(if inline { 50. } else { 39. }))
            .bg(rgb(PANEL))
            .border_b_0()
            .text_color(rgb(0xe3e8ed))
            .child(brand);
        let top = if inline {
            col()
                .flex_shrink_0()
                .child(chrome.child(toolbar).child(div().flex_1().h_full()))
        } else {
            col().flex_shrink_0().child(chrome).child(toolbar)
        };
        let graph = div().h(px(95.)).child(self.plot.clone());
        let now =
            row()
                .h(px(120.))
                .bg(rgb(0x191d22))
                .child(
                    col()
                        .w(px(width * self.split[1]))
                        .h_full()
                        .overflow_hidden()
                        .p_3()
                        .gap_1()
                        .child(title(txt(&self.state["now"])))
                        .child(small(txt(&self.state["details"]))),
                )
                .child(self.splitter(2, cx))
                .child(col().w(px(34.)).h(px(116.)).pr_1().items_end().child(
                    div().relative().w_full().h(px(95.)).children(
                        [0, -15, -30, -45, -65, -100].map(|db| {
                            let top = (95. * (1. - bar_fraction(db as f32)) - 6.).clamp(0., 83.);
                            small(db.to_string())
                                .absolute()
                                .right_0()
                                .top(px(top))
                                .text_size(px(10.))
                                .line_height(px(12.))
                        }),
                    ),
                ))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .h(px(116.))
                        .child(self.meter(2, graph, cx))
                        .child(
                            div().relative().overflow_hidden().h(px(21.)).children(
                                [
                                    (0, "0"),
                                    (250, "250"),
                                    (500, "500"),
                                    (1000, "1k"),
                                    (2000, "2k"),
                                    (4000, "4k"),
                                    (8000, "8k"),
                                    (22050, "22k Hz"),
                                ]
                                .map(|(hz, label)| {
                                    let fraction = spectrum::hz_fraction(hz as f32);
                                    let tick = small(label).absolute().text_size(px(11.));
                                    if hz == 22050 {
                                        tick.right_0()
                                    } else if hz == 0 {
                                        tick.left_0()
                                    } else {
                                        tick.left(relative(fraction))
                                            .ml(px(-13.))
                                            .w(px(26.))
                                            .text_center()
                                    }
                                }),
                            ),
                        ),
                );

        let full = self.deck.full;
        if full != self.expanded {
            self.expanded = full;
            if w.is_fullscreen() != full {
                w.toggle_fullscreen();
            }
        }
        let mut main = col()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .font_family(if cfg!(windows) {
                "Microsoft YaHei UI"
            } else {
                "PingFang SC"
            })
            .text_size(px(14.))
            .text_color(rgb(0xeff1f4))
            .bg(rgb(0x14171b))
            .when(full, |d| d.child(self.deck_view(cx)))
            .when(!full, |d| {
                d.child(top)
                    .child(now)
                    .child(
                        self.browser
                            .clone()
                            .cached(StyleRefinement::default().flex_1().min_h_0().w_full()),
                    )
                    .child(
                        self.transport.clone().cached(
                            StyleRefinement::default()
                                .w_full()
                                .h(px(58.))
                                .flex_shrink_0(),
                        ),
                    )
                    .child(
                        row()
                            .px_3()
                            .gap_2()
                            .when(busy, |d| d.child(spinner()))
                            .child(
                                small(if busy {
                                    txt(&self.state["activity"])
                                } else if self.error.is_empty() {
                                    txt(&self.state["status"])
                                } else {
                                    self.error.clone()
                                })
                                .flex_1()
                                .truncate(),
                            )
                            .child(
                                div()
                                    .id("status")
                                    .when(flag(&self.state["tips"]), |d| {
                                        let tip = self.label("status");
                                        d.tooltip(move |w, cx| {
                                            Tooltip::new(tip.clone()).build(w, cx)
                                        })
                                    })
                                    .cursor_pointer()
                                    .p_1()
                                    .child("•••")
                                    .on_click(
                                        cx.listener(|s, _, _, _| s.send("status", Value::Null)),
                                    ),
                            ),
                    )
            })
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if e.pressed_button == Some(MouseButton::Left) && s.drag > 0 {
                    s.pointer(e.position, w, cx)
                } else {
                    s.preview = None;
                    s.drag = 0
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    if s.drag == 1 || s.drag == 2 {
                        s.send("split", json!(s.split))
                    }
                    s.preview = None;
                    cx.notify();
                    s.drag = 0
                }),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| {
                let k = &e.keystroke;
                if s.viewers.selection().is_some() {
                    if k.key == "space" && !s.viewers.modal_open() {
                        s.send("next", Value::Null)
                    }
                    return;
                }
                if s.panel.open() {
                    s.sheet_key(k.key.as_str(), k.modifiers, cx);
                    return;
                }
                match k.key.as_str() {
                    "escape" if s.subs.is_some() => s.subs = None,
                    "escape" if s.expanded => s.deck.full = false,
                    "escape" => {
                        s.menu = None;
                    }
                    "space" => s.send("next", Value::Null),
                    "enter" if s.ready() => s.send("play", Value::Null),
                    "3" | "£" | "#" if k.modifiers.alt => s.send("tags", Value::Null),
                    "a" if (k.modifiers.control || k.modifiers.platform) => {
                        s.selected = (0..s.count()).collect();
                        s.send("select", Value::Null)
                    }
                    "up" | "down" if s.count() > 0 => {
                        let i = if k.key == "up" {
                            s.anchor.saturating_sub(1)
                        } else {
                            (s.anchor + 1).min(s.count() - 1)
                        };
                        s.select(i, k.modifiers);
                        s.scroll.scroll_to_item(i, ScrollStrategy::Center)
                    }
                    _ => (),
                }
                cx.notify()
            }));
        if let Some((i, pt)) = self.menu {
            let items = if i == usize::MAX {
                vec![
                    "view_details",
                    "single_search",
                    "ai",
                    "manual_input",
                    "rename_folder",
                    "open_folder",
                    "play_folder",
                ]
            } else {
                vec!["copytrack", "tags"]
            };
            let x = f32::from(pt.x).min(width - 278.).max(0.);
            let y = f32::from(pt.y)
                .min(f32::from(w.viewport_size().height) - items.len() as f32 * 36. - 15.)
                .max(0.);
            let menu = col()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(268.))
                .rounded_lg()
                .bg(rgb(0x30363e))
                .border_1()
                .border_color(rgb(0x515c68))
                .shadow_lg()
                .p_1()
                .children(items.into_iter().map(|k| {
                    let ok = (k != "ai" || flag(&self.state["ai"]))
                        && (!busy || matches!(k, "open_folder" | "play_folder" | "copytrack"));
                    row()
                        .id(SharedString::from(format!("popup-{k}")))
                        .h(px(35.))
                        .px_3()
                        .rounded_md()
                        .text_color(rgb(if ok { 0xf1f4f8 } else { 0x808791 }))
                        .child(self.label(k))
                        .when(k == "tags", |d| {
                            d.child(div().flex_1())
                                .child(small(if cfg!(target_os = "macos") {
                                    "⌥ 3"
                                } else {
                                    "Alt+3"
                                }))
                        })
                        .when(ok, |d| {
                            d.cursor_pointer()
                                .hover(|d| d.bg(rgb(0x704a2c)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.menu = None;
                                    s.send(k, json!(i));
                                    cx.notify()
                                }))
                        })
                }));
            main = main.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            if f32::from(e.position.x) < x
                                || f32::from(e.position.x) > x + 268.
                                || f32::from(e.position.y) < y
                                || f32::from(e.position.y)
                                    > y + if i == usize::MAX { 255. } else { 80. }
                            {
                                s.menu = None;
                                cx.notify()
                            }
                        }),
                    )
                    .child(menu),
            )
        }
        if let Some(subs) = &self.subs {
            let mut choices = vec![(self.label("off"), Value::Null)];
            choices.extend(subs.iter().map(|p| (catalog::name(p), json!(p))));
            main = main.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| {
                            s.subs = None;
                            cx.notify()
                        }),
                    )
                    .child(
                        col()
                            .absolute()
                            .top(px(80.))
                            .right(px(25.))
                            .w(px(340.))
                            .bg(rgb(0x30363e))
                            .rounded_lg()
                            .p_2()
                            .id("subs")
                            .max_h(px(400.))
                            .overflow_y_scroll()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children(choices.into_iter().enumerate().map(
                                |(i, (label, value))| {
                                    row()
                                        .h(px(32.))
                                        .px_2()
                                        .flex_shrink_0()
                                        .id(("sid", i))
                                        .cursor_pointer()
                                        .hover(|d| d.bg(rgb(0x704a2c)))
                                        .child(div().truncate().child(label))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.send("sid", value.clone());
                                            s.subs = None;
                                            cx.notify()
                                        }))
                                },
                            )),
                    ),
            );
        }
        if !self.popup.is_null() {
            self.viewers.open(self.popup.take(), w, cx);
        }
        if self.focus_back {
            self.focus.focus(w, cx);
            self.focus_back = false;
        }
        if self.panel.open() {
            if let Some(parent) = self.organizer.take() {
                let child = std::mem::replace(&mut self.panel, parent);
                main = main.child(
                    div()
                        .id("organizer-parent")
                        .absolute()
                        .inset_0()
                        .child(self.sheet(w, cx)),
                );
                self.organizer = Some(std::mem::replace(&mut self.panel, child));
            }
            let layer = self.sheet(w, cx);
            main = if self.panel.organizing() {
                main.child(
                    div()
                        .id("organizer-parent")
                        .absolute()
                        .inset_0()
                        .child(layer),
                )
            } else {
                main.child(layer)
            };
            if let Some(menu) = self.folder_menu(w, cx) {
                main = main.child(menu)
            }
        }
        if let Some(id) = self.viewers.selection() {
            main = main.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .when(!self.viewers.modal_open(), |d| d.bottom(px(92.)))
                    .bg(rgba(0x07090b65))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        let _ = id.update(cx, |_, win, _| win.activate_window());
                        cx.stop_propagation()
                    }),
            );
        }
        main
    }
}
fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = layout(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    // A visible player can lose focus to the photo or document viewer.
                    // Keep low-power and thermal throttling, but permit 60 Hz here.
                    inactive_frame_interval: None,
                    window_min_size: Some(size(px(990.), px(620.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Cratelog".into()),
                        ..TitleBar::title_bar_options()
                    }),
                    ..TitleBar::window_options()
                },
                cx,
                |w, cx| cx.new(|cx| Library::new(w, cx)),
            )
            .detach_and_log_err(cx);
        });
}
