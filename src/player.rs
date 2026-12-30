use super::*;
use crate::catalog::{self, Album, Track, field, name, read};
use crate::mpv::Engine;
use std::{collections::HashSet, fs, thread, time::Instant};

const MODES: [&str; 3] = ["sequential", "repeat", "repeat_one"];
const NAMES: [&str; 3] = ["顺序播放", "列表循环", "单曲循环"];
#[cfg(target_os = "macos")]
pub fn mac_state_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/Cratelog GPUI"))
}
#[cfg(any(target_os = "macos", test))]
fn import_mac_settings(dir: &Path, local: &Path) -> std::io::Result<()> {
    let mut create = fs::DirBuilder::new();
    create.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        create.mode(0o700);
    }
    create.create(dir)?;
    let old = dir.with_file_name("Cratelog");
    for filename in ["cratelog_settings.json", "config.json"] {
        let dest = dir.join(filename);
        if dest.exists() {
            continue;
        }
        for src in [old.join(filename), local.with_file_name(filename)] {
            if !read(&src).is_object() {
                continue;
            }
            let mut options = fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let bytes = fs::read(src)?;
            let mut f = options.open(&dest)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            break;
        }
    }
    Ok(())
}
fn settings() -> PathBuf {
    if let Some(dir) = std::env::var_os("CRATELOG_LAB_STATE") {
        return PathBuf::from(dir).join("cratelog_settings.json");
    }
    let legacy = home().join("backend/cratelog_settings.json");
    let local = if legacy.is_file() || home().join("backend/config.json").is_file() {
        legacy
    } else {
        home().join("state/cratelog_settings.json")
    };
    #[cfg(target_os = "macos")]
    if let Some(dir) = mac_state_dir() {
        if let Err(error) = import_mac_settings(&dir, &local) {
            eprintln!("Cratelog settings: {error}")
        }
        return dir.join("cratelog_settings.json");
    }
    local
}
pub(crate) fn save_config(p: &Path, patch: Value) -> Result<(), String> {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut cfg = read(p);
    if !cfg.is_object() {
        if p.exists() {
            return Err(format!("Invalid JSON · {}", p.display()));
        }
        cfg = json!({})
    }
    cfg.as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    let tmp = p.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&tmp).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut f, &cfg).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(tmp, p).map_err(|e| e.to_string())
}
fn labels(config: &Value) -> Value {
    let labels: Value = serde_json::from_str(include_str!("../assets/labels.json")).unwrap();
    let mut code = txt(&config["language"]);
    if code == "auto" {
        code = sys_locale::get_locale()
            .unwrap_or_else(|| "en_US".into())
            .replace('-', "_");
    }
    if code.is_empty() {
        code = "zh_CN".into()
    }
    if labels[&code].is_object() {
        return labels[&code].clone();
    }
    if code.starts_with("zh") {
        return labels[if code.contains("Hant") || code.ends_with("HK") {
            "zh_TW"
        } else {
            "zh_CN"
        }]
        .clone();
    }
    let prefix = code.split('_').next().unwrap();
    labels
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.starts_with(prefix))
        .map(|(_, v)| v)
        .unwrap_or(&labels["en_US"])
        .clone()
}
fn tree(root: &Path, open: &HashSet<PathBuf>, depth: usize, rows: &mut Vec<Value>) {
    if !root.is_dir() || depth > 100 {
        return;
    }
    rows.push(json!([root, name(root), depth, open.contains(root), false]));
    if open.contains(root) {
        for dir in catalog::list(root).iter().filter(|p| p.is_dir()) {
            tree(dir, open, depth + 1, rows)
        }
    }
}
struct Player {
    lastfm: services::Lastfm,
    fetch: Receiver<Value>,
    records: Value,
    remote_id: String,
    config_path: PathBuf,
    tx: Sender<Value>,
    state: Value,
    labels: Value,
    config: Value,
    root: PathBuf,
    folder: PathBuf,
    open: HashSet<PathBuf>,
    album: Option<Album>,
    rev: u64,
    selection: Vec<usize>,
    queue: Vec<Track>,
    index: usize,
    engine: Option<Engine>,
    loaded: bool,
    hold: bool,
    rate: f64,
    mode: usize,
    task: Option<Receiver<Result<Value, String>>>,
    progress: Option<Receiver<String>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Player {
    fn emit(&self, v: Value) {
        let _ = self.tx.send(v);
    }
    fn error(&self, e: impl ToString) {
        self.emit(json!({"error":e.to_string()}))
    }
    fn redraw_tree(&self) {
        let mut rows = vec![];
        tree(&self.root, &self.open, 0, &mut rows);
        services::paths(&self.records, &mut rows);
        self.emit(json!({"tree":rows}))
    }
    fn match_remote(&mut self) {
        self.remote_id = services::lookup(&self.records, &self.folder)
            .map(|v| field(&v["id"]))
            .unwrap_or_default();
        self.state["remote"] =
            json!(!self.remote_id.is_empty() || self.album.as_ref().is_some_and(|a| a.remote));
    }
    fn persist(&self) {
        let selected: Vec<_> = self
            .selection
            .iter()
            .filter_map(|&i| self.album.as_ref()?.tracks.get(i).map(|t| &t.key))
            .collect();
        let mut browse = self.config["browse"].clone();
        if !browse.is_object() {
            browse = json!({})
        }
        browse["folder"] = json!(self.folder);
        browse["selected"] = json!(selected);
        browse["expanded"] = json!(self.open);
        browse["playing"] = json!(
            self.queue
                .get(self.index)
                .filter(|t| self.state["identity"] == json!(t.id) && t.id.starts_with(&self.folder))
                .map(|t| t.key.clone())
                .unwrap_or_default()
        );
        let patch = json!({"volume":self.state["volume"],"mode":NAMES[self.mode],"root":self.root,"browse":browse,"show_id3_titles":self.config["show_id3_titles"],"gpui_split":self.config["gpui_split"]});
        if let Err(e) = save_config(&self.config_path, patch) {
            self.error(e)
        }
    }
    fn load(&mut self, dir: PathBuf, autoplay: bool) {
        if !dir.is_dir() {
            return;
        }
        if self.folder != dir {
            self.selection.clear()
        }
        self.folder = dir;
        self.rev += 1;
        let a = catalog::scan(&self.folder, self.rev);
        self.state["ready"] = json!(true);
        self.state["path"] = json!(self.folder);
        self.state["md"] = json!(a.md.is_some());
        self.state["rating"] = if a.rating > 0. {
            json!(format!("★ {} / 5", a.rating))
        } else {
            self.labels["unrated"].clone()
        };
        self.state["review"] = self.labels[if a.reviewed { "reviewed" } else { "review" }].clone();
        self.state["remote"] = json!(a.remote);
        self.state["status"] = self.labels["loaded"].clone();
        if self.rev == 1 && self.config["browse"]["folder"] == self.state["path"] {
            if let Some(sel) = self.config["browse"]["selected"].as_array() {
                self.selection = a
                    .tracks
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| sel.contains(&json!(t.key)).then_some(i))
                    .collect();
            }
        }
        self.selection.retain(|&i| i < a.tracks.len());
        self.emit(json!({"album":a.data,"selection":self.selection}));
        self.album = Some(a);
        self.match_remote();
        if autoplay {
            self.play(0)
        }
    }
    fn audio(&mut self, v: Value) {
        if let Some(m) = &mut self.engine {
            m.send(v)
        }
    }
    fn prop(&mut self, k: &str, v: Value) {
        self.audio(json!(["set_property", k, v]))
    }
    fn pause(&mut self, v: bool) {
        if self.state["playback"] == "stopped" {
            return;
        }
        self.lastfm.reset();
        self.state["held"] = json!(false);
        self.state["playback"] = json!(if v { "paused" } else { "playing" });
        self.prop("pause", json!(v))
    }
    fn stop(&mut self) {
        self.engine = None;
        self.loaded = false;
        for k in ["audio", "identity", "subtitle"] {
            self.state[k] = json!("")
        }
        for k in ["duration", "position", "start"] {
            self.state[k] = json!(0)
        }
        self.state["playback"] = json!("stopped");
        self.state["held"] = json!(false);
        self.state["now"] = self.labels["idle"].clone();
        self.state["details"] = json!("");
    }
    fn play(&mut self, i: usize) {
        if let Some(a) = &self.album {
            if i < a.tracks.len() {
                self.state["mounted"] = json!(self.folder);
                self.queue = a.tracks.clone();
                self.start(i, false)
            }
        }
    }
    fn start(&mut self, i: usize, continuous: bool) {
        let Some(t) = self.queue.get(i).cloned() else {
            return;
        };
        if self.engine.is_none() {
            match Engine::open(&txt(&self.config["mpv"])) {
                Ok(m) => self.engine = Some(m),
                Err(e) => {
                    self.error(format!("mpv · {e}"));
                    return;
                }
            }
        }
        self.lastfm.begin();
        self.index = i;
        self.loaded = false;
        let held = self.hold && !continuous;
        let mut opts = json!({"start":t.start.to_string(),"pause":if held{"yes"}else{"no"}});
        if let Some(end) = t.end {
            opts["end"] = json!(end.to_string())
        }
        self.prop("volume", self.state["volume"].clone());
        self.prop("audio-pitch-correction", json!(!self.hold));
        self.prop("speed", json!(self.rate));
        self.prop("play-direction", json!("forward"));
        self.prop("pause", json!(held));
        self.state["spectrum_epoch"] = json!(num(&self.state["spectrum_epoch"]) + 1.);
        self.audio(json!(["loadfile", t.audio, "replace", -1, opts]));
        self.state["playback"] = json!(if held { "paused" } else { "playing" });
        self.state["held"] = json!(held);
        self.state["position"] = json!(0.);
        self.state["buffering"] = json!(false);
        self.state["start"] = json!(t.start);
        self.state["duration"] = json!(t.seconds);
        self.state["identity"] = json!(t.id);
        self.state["audio"] = json!(t.audio);
        self.state["subtitle"] = json!("");
        self.state["now"] = json!(t.title);
        self.refresh_track(&t);
        if let Some(a) = &self.album {
            if let Some(j) = a.tracks.iter().position(|v| v.id == t.id) {
                self.selection = vec![j];
                self.emit(json!({"selection":[j]}))
            }
        }
    }
    fn refresh_track(&mut self, t: &Track) {
        self.state["now"] = json!(t.title);
        let mut details = [&t.artist, &t.album]
            .into_iter()
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let release = [&t.label, &t.year]
            .into_iter()
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        if !release.is_empty() {
            details.push_str(&format!(" [{release}]"))
        }
        self.state["details"] = json!(format!("{details}\n{}", t.info));
    }
    fn next(&mut self, delta: isize, auto: bool) {
        let len = self.queue.len() as isize;
        if len == 0 {
            return;
        }
        let mut index = self.index as isize + delta;
        if self.mode == 1 {
            index = index.rem_euclid(len)
        }
        if auto && self.mode == 2 {
            index = self.index as isize
        }
        if (0..len).contains(&index) {
            self.start(index as usize, auto && index == self.index as isize + 1)
        } else if auto {
            self.stop()
        }
    }
    fn poll(&mut self) {
        for _ in 0..100 {
            let Some(m) = &mut self.engine else { break };
            let v = match m.rx.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.stop();
                    self.error("mpv disconnected");
                    break;
                }
                Err(_) => break,
            };
            let p = &v["data"];
            match v["event"].as_str().unwrap_or("") {
                "file-loaded" => {
                    self.loaded = true;
                    self.prop("pause", json!(self.state["playback"] == "paused"));
                    self.prop("speed", json!(self.rate));
                }
                "end-file" if v["reason"] == "eof" && self.loaded => self.next(1, true),
                "end-file" if v["reason"] == "error" => {
                    self.stop();
                    self.error(format!("mpv · {}", txt(&v["file_error"])))
                }
                "property-change" if v["name"] == "paused-for-cache" => {
                    self.state["buffering"] = json!(flag(p))
                }
                "property-change" if self.loaded => match v["name"].as_str().unwrap_or("") {
                    "time-pos" if p.is_number() => {
                        self.state["position"] =
                            json!((num(p) - num(&self.state["start"])).max(0.));
                        self.lastfm.sample(&self.queue[self.index], &self.state);
                    }
                    "duration" if p.is_number() => {
                        let end = self.queue[self.index].end.unwrap_or(num(p));
                        self.state["duration"] = json!((end - num(&self.state["start"])).max(0.))
                    }
                    "sub-text" => self.state["subtitle"] = json!(txt(p)),
                    "metadata" if p.is_object() => {
                        let t = &self.queue[self.index];
                        if t.key.contains("#track=") {
                            continue;
                        }
                        if let Some(title) = p["title"]
                            .as_str()
                            .or_else(|| p["TITLE"].as_str())
                            .filter(|v| !v.is_empty())
                        {
                            if t.title == t.audio.file_stem().unwrap_or_default().to_string_lossy()
                            {
                                self.state["now"] = json!(catalog::repair(title))
                            }
                        }
                    }
                    _ => (),
                },
                _ => (),
            }
        }
    }

    fn dispatch(&mut self, v: Value) {
        if v["op"] == "cancel" {
            self.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            if matches!(
                self.state["operation"].as_str(),
                Some("ai" | "ai_replace" | "llm_check")
            ) {
                self.task = None;
                self.progress = None;
                self.state["busy"] = json!(false);
                self.state["operation"] = Value::Null;
                self.state["status"] = self.labels["loaded"].clone();
                self.emit(json!({"notice":""}));
            }
            return;
        }
        let read_only = matches!(
            v["op"].as_str(),
            Some("cover" | "reader" | "document" | "open_folder" | "search")
        );
        if self.task.is_some() && !read_only {
            self.emit(json!({"notice":self.state["activity"]}));
            return;
        }
        let mut data = v["arg"].clone();
        if !data.is_object() {
            data = json!({})
        }
        let dir = data["_dir"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.folder.clone());
        if self.engine.is_some()
            && let Some(track) = self.queue.get(self.index)
        {
            let affected = |from: &Path, to: &str| {
                track.audio.starts_with(from)
                    && crate::organizer::rename_target(from, to).is_ok_and(|dest| dest != from)
            };
            let release = match v["op"].as_str() {
                Some("rename_apply") => affected(&dir, &txt(&data["new"])),
                Some("rename_many") => {
                    native::list(&data["moves"])
                        .iter()
                        .enumerate()
                        .any(|(i, pair)| {
                            flag(&data[format!("move{i}")])
                                && affected(Path::new(&txt(&pair[0])), &txt(&pair[1]))
                        })
                }
                _ => false,
            };
            if release {
                self.stop()
            }
        }
        let files = self
            .selection
            .iter()
            .filter_map(|&i| self.album.as_ref()?.tracks.get(i).cloned())
            .collect();
        let (tx, rx) = channel();
        let (report, progress) = channel();
        let job = native::Task {
            progress: Some(report),
            op: txt(&v["op"]),
            data,
            dir,
            root: self.root.clone(),
            config: self.config.clone(),
            path: self.config_path.clone(),
            labels: self.labels.clone(),
            files,
            cancel: Default::default(),
            state: self.state.clone(),
        };
        if read_only && self.task.is_some() {
            let output = self.tx.clone();
            thread::spawn(move || {
                let response = job.run().unwrap_or_else(|e| json!({"error":e.to_string()}));
                let _ = output.send(response);
            });
            return;
        }
        self.progress = Some(progress);
        self.cancel = job.cancel.clone();
        self.state["operation"] = json!(job.op);
        self.state["activity"] = json!(match job.op.as_str() {
            "ai" | "ai_replace" => job.l("ai"),
            "llm_check" => job.l("检查 LLM 连接"),
            "process" | "process_selected" | "query_selected" | "release_apply" =>
                format!("Discogs · {}", job.l("loading")),
            _ => job.l("loading"),
        });
        self.state["cancel_label"] = json!(job.l("取消"));
        self.state["busy"] = json!(true);
        self.state["status"] = json!("…");
        self.task = Some(rx);
        thread::spawn(move || {
            let result = std::panic::catch_unwind(|| job.run().map_err(|e| e.to_string()))
                .unwrap_or_else(|_| Err("Operation failed".into()));
            let _ = tx.send(result);
        });
    }
    fn finish(&mut self) {
        if let Some(rx) = &self.progress {
            if let Some(text) = rx.try_iter().last() {
                self.state["activity"] = json!(text)
            }
        }
        let Some(rx) = &self.task else { return };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Worker disconnected".into()),
        };
        self.task = None;
        self.progress = None;
        self.state["operation"] = Value::Null;
        self.state["busy"] = json!(false);
        let v = match result {
            Ok(v) => v,
            Err(e) => {
                self.state["status"] = json!(e);
                self.emit(json!({"notice":e,"error":e}));
                return;
            }
        };
        if flag(&v["refresh_catalog"]) {
            self.fetch = services::catalog(&self.config);
        }
        if flag(&v["settings"]) {
            let cfg = read(&self.config_path);
            if cfg.is_object() {
                self.lastfm =
                    services::Lastfm::new(self.config_path.clone(), cfg["lastfm"].clone());
                self.lastfm.begin();
                self.config = cfg;
                self.state["tips"] = json!(!flag(&self.config["disable_tooltips"]));
                self.state["style"] = self.config["subtitle"].clone();
                self.state["ai"] = json!(
                    ["base", "key", "model"]
                        .iter()
                        .all(|k| !field(&self.config["llm"][*k]).is_empty())
                );
                self.fetch = services::catalog(&self.config);
            }
        }
        if flag(&v["reload"]) {
            let mut dir = self.folder.clone();
            if let Some(changes) = v["moved"].as_array() {
                for pair in changes {
                    let from = PathBuf::from(txt(&pair[0]));
                    let to = PathBuf::from(txt(&pair[1]));
                    let moved_path = |p: &Path| match p.strip_prefix(&from) {
                        Ok(rest) if rest.as_os_str().is_empty() => to.clone(),
                        Ok(rest) => to.join(rest),
                        Err(_) => p.to_owned(),
                    };
                    dir = moved_path(&dir);
                    self.open = self.open.drain().map(|p| moved_path(&p)).collect();
                    if let Some(mounted) = self.state["mounted"].as_str() {
                        self.state["mounted"] = json!(moved_path(Path::new(mounted)));
                    }
                    if from == self.root {
                        self.root = to.clone();
                        self.state["root"] = json!(to)
                    }
                    for t in &mut self.queue {
                        if let Ok(rest) = t.audio.strip_prefix(&from) {
                            t.audio = to.join(rest);
                            t.id = to.join(&t.key)
                        }
                    }
                }
            }
            if self.loaded {
                if let Some(t) = self.queue.get(self.index) {
                    self.state["identity"] = json!(t.id);
                    self.state["audio"] = json!(t.audio);
                    if !t.id.starts_with(txt(&self.state["mounted"])) {
                        self.state["mounted"] = json!(dir)
                    }
                }
            }
            self.redraw_tree();
            if v["moved"].is_array() {
                self.folder = dir.clone();
            }
            self.load(dir, false);
            if v["moved"].is_array() {
                self.persist();
            }
            if self.state["mounted"] == self.state["path"] {
                if let Some(a) = &self.album {
                    for t in &mut self.queue {
                        if let Some(n) = a.tracks.iter().find(|n| n.id == t.id) {
                            *t = n.clone()
                        }
                    }
                }
            }
        }
        if self.loaded && flag(&v["reload"]) {
            if let Some(t) = self.queue.get(self.index).cloned() {
                self.refresh_track(&t)
            }
        }
        if let Some(folder) = v["browse"].as_str() {
            let dir = PathBuf::from(folder);
            if !dir.starts_with(&self.root) {
                self.root = dir.clone();
                self.state["root"] = json!(dir);
                self.open.insert(dir.clone());
                self.redraw_tree()
            }
            self.load(dir, flag(&v["play"]));
        }
        self.state["status"] = v
            .get("notice")
            .cloned()
            .unwrap_or_else(|| self.labels["loaded"].clone());
        self.emit(v);
    }
    fn handle(&mut self, v: Value) {
        let op = v["op"].as_str().unwrap_or("");
        let arg = &v["arg"];
        if let Some(sel) = v["selection"].as_array() {
            if v["path"] != self.state["path"] || v["rev"] != self.rev {
                return;
            }
            self.selection = sel
                .iter()
                .filter_map(|i| i.as_u64().map(|j| j as usize))
                .collect()
        }
        match op {
            "select" => (),
            "play" => self.play(self.selection.first().copied().unwrap_or(0)),
            "play_folder" => self.play(0),
            "toggle" => {
                if self.state["playback"] == "stopped" {
                    self.play(self.selection.first().copied().unwrap_or(0))
                } else {
                    self.pause(self.state["playback"] == "playing" || flag(&self.state["held"]))
                }
            }
            "next" => self.next(1, false),
            "previous" => self.next(-1, false),
            "stop" => self.stop(),
            "volume" => {
                self.state["volume"] = json!(num(arg).clamp(0., 100.));
                self.prop("volume", self.state["volume"].clone())
            }
            "mode" => {
                self.mode = (self.mode + 1) % 3;
                self.state["mode"] = json!(MODES[self.mode])
            }
            "paused" => self.pause(flag(arg)),
            "transport_rate" => {
                self.hold = arg.is_array();
                self.rate = if self.hold {
                    num(&arg[0]).clamp(0.05, 4.)
                } else {
                    1.
                };
                self.prop("audio-pitch-correction", json!(!self.hold));
                self.prop(
                    "play-direction",
                    json!(if flag(&arg[1]) { "backward" } else { "forward" }),
                );
                self.prop("speed", json!(self.rate));
                if let Some(p) = arg[2].as_bool() {
                    self.pause(p)
                } else if !self.hold && flag(&self.state["held"]) {
                    self.pause(false)
                }
            }
            "seek" if self.loaded => {
                self.lastfm.reset();
                let pos = num(&self.state["duration"]) * num(arg).clamp(0., 1.);
                self.state["spectrum_epoch"] = json!(num(&self.state["spectrum_epoch"]) + 1.);
                self.state["position"] = json!(pos);
                self.audio(json!([
                    "seek",
                    pos + num(&self.state["start"]),
                    "absolute+exact"
                ]));
            }
            "seek" => (),
            "split" => {
                self.config["gpui_split"] = arg.clone();
                self.persist()
            }
            "files" => {
                self.config["show_id3_titles"] = json!(!flag(arg));
                self.persist()
            }
            "expand" => {
                let p = PathBuf::from(txt(arg));
                if !self.open.remove(&p) {
                    self.open.insert(p);
                }
                self.redraw_tree()
            }
            "open" => {
                self.root = PathBuf::from(txt(arg));
                self.state["root"] = json!(self.root);
                self.open.clear();
                self.open.insert(self.root.clone());
                self.redraw_tree();
                self.load(self.root.clone(), false);
                self.persist()
            }
            "navigate" | "load_play" => self.load(PathBuf::from(txt(arg)), op == "load_play"),
            "remote" if !self.remote_id.is_empty() => {
                if let Some(url) = services::web(&txt(&self.config["url"]), &self.remote_id) {
                    self.emit(json!({"web":url}))
                }
            }
            "refresh" => {
                self.fetch = services::catalog(&self.config);
                self.redraw_tree();
                self.load(self.folder.clone(), false)
            }
            "copy" | "copytrack" => {
                if let Some(a) = &self.album {
                    let text = if op == "copy" {
                        a.summary.clone()
                    } else if let Some(t) = a.tracks.get(num(arg) as usize) {
                        format!(
                            "[::] {} - {} - {} [{}, {}]",
                            t.artist, t.title, t.album, t.label, t.year
                        )
                    } else {
                        return;
                    };
                    self.emit(json!({"clipboard":text}));
                }
            }
            "subtitle" => {
                if let Some(t) = self.queue.get(self.index).filter(|_| self.loaded) {
                    let stem = t
                        .audio
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();
                    let choices: Vec<_> = catalog::list(t.audio.parent().unwrap())
                        .into_iter()
                        .filter(|p| {
                            matches!(
                                catalog::ext(p).as_str(),
                                "srt" | "ass" | "ssa" | "vtt" | "sub" | "lrc"
                            ) && name(p).to_lowercase().starts_with(&format!("{stem}."))
                        })
                        .collect();
                    self.emit(json!({"subs":choices}));
                }
            }
            "sid" => {
                if arg.is_null() {
                    self.prop("sid", json!("no"));
                    self.state["subtitle"] = json!("")
                } else {
                    self.audio(json!(["sub-add", arg, "select"]))
                }
            }
            _ => self.dispatch(v),
        }
    }
}
pub fn connect() -> (Sender<Value>, Receiver<Value>, Receiver<()>) {
    let arg = std::env::args_os()
        .nth(1)
        .and_then(|p| std::path::absolute(p).ok())
        .filter(|p| p.is_dir());
    connect_at(settings(), arg)
}
fn connect_at(
    config_path: PathBuf,
    arg: Option<PathBuf>,
) -> (Sender<Value>, Receiver<Value>, Receiver<()>) {
    let (done, stopped) = channel();
    let (tx, commands) = channel::<Value>();
    let (events, rx) = channel();
    thread::spawn(move || {
        let mut config = read(&config_path);
        if !config.is_object() && !config_path.exists() {
            config = json!({"language":"zh_CN"})
        }
        if !config.is_object() {
            config = json!({})
        }
        if !config["gpui_split"].is_array() {
            config["gpui_split"] = json!([0.235, 0.31])
        }
        let labels = labels(&config);
        let mode = NAMES
            .iter()
            .position(|s| config["mode"] == *s)
            .unwrap_or_default();
        let root = arg
            .clone()
            .unwrap_or_else(|| PathBuf::from(txt(&config["root"])));
        let mut folder = PathBuf::from(txt(&config["browse"]["folder"]));
        if arg.is_some() || !folder.is_dir() || !folder.starts_with(&root) {
            folder = root.clone()
        }
        let mut open: HashSet<_> = config["browse"]["expanded"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| PathBuf::from(txt(v)))
            .collect();
        open.insert(root.clone());
        for p in folder
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(&root))
        {
            open.insert(p.to_path_buf());
        }
        let sub = &config["subtitle"];
        let style = json!({"size":sub["size"].as_f64().unwrap_or(55.).clamp(8.,300.),"bold":flag(&sub["bold"]),"font":sub["font"],"color":sub["color"]});
        let state = json!({"root":root,"playback":"stopped","volume":config["volume"].as_f64().unwrap_or(70.),"mode":MODES[mode],
        "style":style,"tips":!flag(&config["disable_tooltips"]),"ready":false,"now":labels["idle"],"status":labels["empty"],
        "ai":(["key","base","model"].iter().all(|k|!field(&config["llm"][*k]).is_empty()))});
        let mut p = Player {
            lastfm: services::Lastfm::new(config_path.clone(), config["lastfm"].clone()),
            fetch: services::catalog(&config),
            records: Value::Null,
            remote_id: String::new(),
            config_path,
            tx: events,
            state,
            labels,
            config,
            root,
            folder: PathBuf::new(),
            open,
            album: None,
            rev: 0,
            selection: vec![],
            queue: vec![],
            index: 0,
            engine: None,
            loaded: false,
            hold: false,
            rate: 1.,
            mode,
            task: None,
            progress: None,
            cancel: Default::default(),
        };
        p.emit(json!({"labels":p.labels,"ratios":p.config["gpui_split"],"files":!flag(&p.config["show_id3_titles"]),"state":p.state}));
        p.redraw_tree();
        p.load(folder, false);
        let mut last = Value::Null;
        let mut sent = Instant::now();
        loop {
            match commands.recv_timeout(Duration::from_millis(12)) {
                Ok(v) if v["op"] == "quit" => break,
                Ok(v) => p.handle(v),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                _ => (),
            }
            if let Ok(records) = p.fetch.try_recv() {
                p.records = records;
                p.match_remote();
                p.redraw_tree();
            }
            p.poll();
            p.finish();
            if p.state != last && sent.elapsed().as_millis() >= 30 {
                p.emit(json!({"state":p.state}));
                last = p.state.clone();
                sent = Instant::now();
            }
        }
        p.persist();
        p.stop();
        let _ = done.send(());
    });
    (tx, rx, stopped)
}

#[cfg(test)]
mod playback_tests {
    use super::{Duration, Instant, PathBuf, Value, connect_at, fs, json, num};
    #[test]
    fn mac_bundle_and_first_launch() {
        let tmp = std::env::temp_dir().join(format!("cratelog-mac-{}", uuid::Uuid::new_v4()));
        let bundle = tmp.join("Cratelog.app/Contents");
        assert_eq!(
            crate::resource_root(&bundle.join("MacOS")),
            bundle.join("Resources")
        );
        let old = tmp.join("Cratelog");
        let new = tmp.join("Cratelog GPUI");
        fs::create_dir_all(&old).unwrap();
        let local = tmp.join("state/cratelog_settings.json");
        for f in ["cratelog_settings.json", "config.json"] {
            fs::write(old.join(f), br#"{"value":1}"#).unwrap();
        }
        super::import_mac_settings(&new, &local).unwrap();
        assert_eq!(super::read(&new.join("config.json"))["value"], 1);
        fs::write(new.join("cratelog_settings.json"), br#"{"value":2}"#).unwrap();
        super::import_mac_settings(&new, &local).unwrap();
        assert_eq!(super::read(&new.join("cratelog_settings.json"))["value"], 2);
        assert_eq!(super::read(&old.join("cratelog_settings.json"))["value"], 1);
        fs::remove_dir_all(tmp).unwrap()
    }
    fn wav(path: &std::path::Path) {
        let len = 16000u32 * 8;
        let mut data = Vec::new();
        data.extend(b"RIFF");
        data.extend((36 + len).to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        data.extend(1u16.to_le_bytes());
        data.extend(1u16.to_le_bytes());
        data.extend(8000u32.to_le_bytes());
        data.extend(16000u32.to_le_bytes());
        data.extend(2u16.to_le_bytes());
        data.extend(16u16.to_le_bytes());
        data.extend(b"data");
        data.extend(len.to_le_bytes());
        data.resize(data.len() + len as usize, 0);
        fs::write(path, data).unwrap();
    }
    #[test]
    fn local_session() {
        let root: PathBuf = std::env::temp_dir().join(format!(
            "cratelog-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let cfg = root.join("test.json");
        fs::write(&cfg, br#"{"volume":0,"llm":{"key":"test"}} "#).unwrap();
        for s in ["2 老新闻", "10 末尾"] {
            wav(&root.join(format!("{s}.wav")));
        }
        fs::write(
            root.join("2 老新闻.srt"),
            "1\n00:00:00,000 --> 00:00:07,900\n字幕测试\n",
        )
        .unwrap();
        fs::write(
            root.join("album_info.json"),
            r#"{"音乐人":"甲","专辑名":"唱片","出版年份":1971,"唱片厂牌":"厂牌"}"#,
        )
        .unwrap();
        fs::write(root.join("AI-Info.md"), "# 说明").unwrap();
        let (tx, rx, done) = connect_at(cfg.clone(), Some(root.clone()));
        let send = |op: &str, arg: Value| tx.send(json!({"op":op,"arg":arg})).unwrap();
        let wait = |f: fn(&Value) -> bool| {
            let at = Instant::now();
            let mut last = Value::Null;
            while at.elapsed().as_secs() < 7 {
                if let Ok(v) = rx.recv_timeout(Duration::from_millis(100)) {
                    assert!(v["error"].is_null(), "{v}");
                    if f(&v) {
                        return v;
                    }
                    last = v;
                }
            }
            panic!("timeout {last}")
        };
        let a = wait(|v| v["album"]["tracks"].is_array());
        assert_eq!(a["album"]["tracks"][0][0], "2 老新闻.wav");
        assert_eq!(a["album"]["tracks"][0][1], "甲 - 2 老新闻");
        assert_eq!(a["album"]["tracks"][0][5], "2 老新闻");
        send("document", Value::Null);
        wait(|v| v["popup"] == "markdown" && v["source"] == "# 说明");
        send("copytrack", json!(0));
        wait(|v| v["clipboard"] == "[::] 甲 - 2 老新闻 - 唱片 [厂牌, 1971]");
        send("transport_rate", json!([1., false, null]));
        send("play", Value::Null);
        wait(|v| v["state"]["held"] == true);
        send("paused", json!(false));
        wait(|v| num(&v["state"]["position"]) > 0.15 && v["state"]["subtitle"] == "字幕测试");
        send("toggle", Value::Null);
        wait(|v| v["state"]["playback"] == "paused");
        send("seek", json!(0.5));
        wait(|v| (num(&v["state"]["position"]) - 4.).abs() < 0.2);
        send("transport_rate", Value::Null);
        send("next", Value::Null);
        wait(|v| v["state"]["now"] == "10 末尾" && num(&v["state"]["position"]) > 0.1);
        send("stop", Value::Null);
        wait(|v| v["state"]["playback"] == "stopped");
        send("quit", Value::Null);
        done.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(super::read(&cfg)["llm"]["key"], "test");
        fs::write(root.join("disc.cue"),"FILE \"2 老新闻.wav\" WAVE\n TRACK 01 AUDIO\n TITLE \"A\"\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:04:00\n").unwrap();
        let a = super::catalog::scan(&root, 1);
        assert_eq!(a.tracks.len(), 3);
        assert_eq!(a.tracks[1].start, 4.);
        for entry in fs::read_dir(&root).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }
}
