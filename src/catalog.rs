use crate::{Path, PathBuf, Value, flag, json, num, txt};
use lofty::{
    file::{AudioFile, TaggedFileExt},
    tag::Accessor,
};
use std::{collections::HashMap, fs};
pub fn read(path: &Path) -> Value {
    let Ok(bytes) = fs::read(path) else {
        return Value::Null;
    };
    let raw = bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes);
    if let Ok(v) = serde_json::from_slice(raw) {
        return v;
    }
    // Only legacy album metadata may use a local encoding. Never repair valid Unicode or keys.
    if path.file_name().is_some_and(|n| n == "album_info.json") && std::str::from_utf8(raw).is_err()
    {
        let codec = if raw.starts_with(&[255, 254]) {
            encoding_rs::UTF_16LE
        } else if raw.starts_with(&[254, 255]) {
            encoding_rs::UTF_16BE
        } else {
            encoding_rs::GB18030
        };
        let (s, _, bad) = codec.decode(raw);
        if !bad {
            return serde_json::from_str(&s).unwrap_or_default();
        }
    }
    Value::Null
}
pub fn text(bytes: &[u8]) -> String {
    let fallback = if bytes.starts_with(&[255, 254]) {
        encoding_rs::UTF_16LE
    } else if bytes.starts_with(&[254, 255]) {
        encoding_rs::UTF_16BE
    } else {
        encoding_rs::GBK
    };
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim_start_matches('\u{feff}').to_owned();
    }
    let (s, _, bad) = fallback.decode(bytes);
    if bad {
        encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned()
    } else {
        s.into_owned()
    }
}
pub fn repair(s: &str) -> String {
    let raw = s
        .chars()
        .map(|c| u8::try_from(c as u32))
        .collect::<Result<Vec<_>, _>>();
    if let Ok(bytes) = raw {
        if let Ok(t) = std::str::from_utf8(&bytes) {
            return t.trim().to_owned();
        }
        if bytes.iter().filter(|b| **b >= 128).count() >= 4 {
            let (t, _, bad) = encoding_rs::GBK.decode(&bytes);
            let non_ascii = t.chars().filter(|c| !c.is_ascii()).count();
            if !bad
                && non_ascii > 0
                && t.chars()
                    .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
                    .count()
                    * 5
                    >= non_ascii * 4
            {
                return t.trim().to_owned();
            }
        }
    }
    s.trim().to_owned()
}
pub fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}
pub fn read_audio(path: &Path, cover: bool) -> lofty::error::Result<lofty::file::TaggedFile> {
    let mut probe = lofty::probe::Probe::open(path)?;
    // Ogg is a container. Lofty maps the .ogg extension to Vorbis even for Opus.
    if matches!(ext(path).as_str(), "ogg" | "opus" | "oga" | "spx") {
        probe = probe.guess_file_type()?;
    }
    probe
        .options(lofty::config::ParseOptions::new().read_cover_art(cover))
        .read()
}
pub fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn list(p: &Path) -> Vec<PathBuf> {
    let mut files = fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| !name(p).starts_with('.') && !p.is_symlink())
        .collect::<Vec<_>>();
    files.sort_by_cached_key(|p| name(p).to_lowercase());
    files.sort_by(|a, b| natord::compare_ignore_case(&name(a), &name(b)));
    files
}
fn is_picture(p: &Path) -> bool {
    matches!(ext(p).as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif")
}
fn cover_rank(p: &Path) -> u8 {
    if name(p).eq_ignore_ascii_case("cover.jpg") {
        return 0;
    }
    match p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "cover" => 1,
        "front" | "folder" => 2,
        _ => 3,
    }
}
pub fn pictures(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = list(dir)
        .into_iter()
        .filter(|p| is_picture(p) && p.is_file())
        .collect();
    paths.sort_by_key(|p| cover_rank(p));
    paths
}
fn picture_stamp(p: &Path) -> String {
    if p.as_os_str().is_empty() {
        return String::new();
    }
    fs::metadata(p)
        .map(|m| format!("{}:{:?}:{:?}", m.len(), m.modified(), m.created()))
        .unwrap_or_default()
}
// Check metadata off the UI thread. Only enumerate the directory if its entries changed.
pub fn check_cover(dir: &Path, old_folder: &str, current: PathBuf) -> (PathBuf, String, String) {
    let folder = crate::native::stamp(dir);
    let picture = if folder != old_folder || (!current.as_os_str().is_empty() && !current.is_file())
    {
        pictures(dir).into_iter().next().unwrap_or_default()
    } else {
        current
    };
    let stamp = picture_stamp(&picture);
    (picture, stamp, folder)
}
fn files(dir: &Path, recursive: bool, all: &mut Vec<PathBuf>) {
    for p in list(dir) {
        if p.is_dir() {
            if recursive && !p.is_symlink() {
                files(&p, true, all)
            }
        } else {
            all.push(p)
        }
    }
}
#[derive(Clone, Default)]
pub struct Track {
    pub audio: PathBuf,
    pub id: PathBuf,
    pub key: String,
    pub title: String,
    pub artist: String,
    pub start: f64,
    pub end: Option<f64>,
    pub seconds: f64,
    pub info: String,
    pub album: String,
    pub year: String,
    pub label: String,
}
#[derive(Default)]
struct Part {
    start: Option<f64>,
    number: u32,
    artist: String,
    title: String,
}
fn cue(c: &Path, root: &Path) -> Option<(PathBuf, Vec<Part>)> {
    let mut file = None;
    let mut parts = vec![];
    let mut artist = String::new();
    for l in text(&fs::read(c).ok()?).lines() {
        let Some((key, arg)) = l.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let v = arg.trim().trim_matches('"');
        match key.to_ascii_uppercase().as_str() {
            "FILE" => {
                if file.is_some() {
                    return None;
                }
                let p = c.parent()?.join(
                    arg.trim()
                        .rsplit_once(char::is_whitespace)?
                        .0
                        .trim()
                        .trim_matches('"')
                        .replace('\\', "/"),
                );
                if !p.is_file()
                    || !p
                        .canonicalize()
                        .ok()?
                        .starts_with(root.canonicalize().ok()?)
                {
                    return None;
                }
                file = Some(p);
            }
            "TRACK" => {
                let mut it = v.split_whitespace();
                let number = it.next()?.parse().ok()?;
                if !it.next()?.eq_ignore_ascii_case("AUDIO")
                    || parts.iter().any(|p: &Part| p.number == number)
                {
                    return None;
                }
                parts.push(Part {
                    number,
                    artist: artist.clone(),
                    ..Default::default()
                });
            }
            "PERFORMER" => {
                if let Some(p) = parts.last_mut() {
                    p.artist = v.to_string()
                } else {
                    artist = v.to_string()
                }
            }
            "TITLE" => {
                if let Some(p) = parts.last_mut() {
                    p.title = v.to_string()
                }
            }
            "INDEX" if v.starts_with("01") => {
                let times = v
                    .split_whitespace()
                    .nth(1)?
                    .split(':')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                if times.len() != 3 || times[1] >= 60 || times[2] >= 75 {
                    return None;
                }
                let at = times[0] as f64 * 60. + times[1] as f64 + times[2] as f64 / 75.;
                if parts.last_mut()?.start.replace(at).is_some() {
                    return None;
                }
            }
            _ => (),
        }
    }
    if parts.is_empty()
        || parts.iter().any(|p| p.start.is_none())
        || parts.windows(2).any(|p| p[0].start >= p[1].start)
    {
        return None;
    }
    Some((file?, parts))
}
pub fn field(v: &Value) -> String {
    match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_owned(),
        Value::Array(a) => a.iter().map(field).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}
fn join(a: &[&str], sep: &str) -> String {
    a.iter()
        .copied()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}
pub struct Album {
    pub data: Value,
    pub tracks: Vec<Track>,
    pub md: Option<PathBuf>,
    pub summary: String,
    pub rating: f64,
    pub reviewed: bool,
    pub remote: bool,
}
pub fn scan(root: &Path, revision: u64) -> Album {
    let db = read(&root.join(".cratelog.json"));
    let info = read(&root.join("album_info.json"));
    let meta = if info.is_object() {
        &info
    } else {
        &db["metadata"]
    };
    let artist = field(&meta["音乐人"]);
    let mut album = field(&meta["专辑名"]);
    if album.is_empty() {
        album = name(root)
    }
    let year = field(&meta["出版年份"]);
    let label = field(&meta["唱片厂牌"]);
    let mut all = vec![];
    files(root, info.is_object() || flag(&db["_recursive"]), &mut all);
    let local = || all.iter().filter(|p| p.parent() == Some(root));
    let md = local()
        .find(|p| name(p).eq_ignore_ascii_case("AI-Info.md"))
        .cloned();
    let picture = local()
        .filter(|p| is_picture(p))
        .min_by_key(|p| cover_rank(p))
        .cloned()
        .unwrap_or_default();
    let cover_stamp = picture_stamp(&picture);
    let folder_stamp = crate::native::stamp(root);
    let mut marks = HashMap::new();
    if let Some(m) = db["_track_marks"].as_object() {
        marks.extend(m.iter().map(|(k, v)| (k.clone(), v)))
    }
    for t in db["tracks"].as_array().into_iter().flatten() {
        marks.insert(txt(&t["filename"]), t);
    }
    let key = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut cues = HashMap::new();
    for p in all.iter().filter(|p| ext(p) == "cue") {
        if let Some((f, parts)) = cue(p, root) {
            cues.entry(f).or_insert((key(p), parts));
        }
    }
    for source in cues.keys() {
        if !all.contains(source) {
            all.push(source.clone());
        }
    }
    let mut tracks = vec![];
    let mut rows = vec![];
    for file in all {
        if !matches!(
            ext(&file).as_str(),
            "mp3"
                | "mpa"
                | "mp2"
                | "wav"
                | "flac"
                | "ape"
                | "ogg"
                | "opus"
                | "m4a"
                | "aac"
                | "aiff"
                | "aif"
                | "wma"
        ) {
            continue;
        }
        let mut t = Track {
            audio: file.clone(),
            key: key(&file),
            id: file.clone(),
            artist: artist.clone(),
            album: album.clone(),
            year: year.clone(),
            label: label.clone(),
            ..Default::default()
        };
        if let Ok(a) = read_audio(&file, false) {
            let props = a.properties();
            t.seconds = props.duration().as_secs_f64();
            t.info = [
                props.audio_bitrate().map(|n| format!("{n} kbps")),
                props.bit_depth().map(|n| format!("{n} bit")),
                props.sample_rate().map(|n| format!("{n} Hz")),
                props.channels().map(|n| match n {
                    1 => "mono".into(),
                    2 => "stereo".into(),
                    _ => format!("{n} ch"),
                }),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            if let Some(tag) = a.primary_tag().or_else(|| a.first_tag()) {
                t.title = repair(tag.title().as_deref().unwrap_or(""));
                if let Some(v) = tag.artist().filter(|v| !v.trim().is_empty()) {
                    t.artist = repair(&v)
                }
                if t.year.is_empty() {
                    if let Some(y) = tag.year() {
                        t.year = y.to_string()
                    }
                }
            }
        }
        if ext(&file) == "wma" {
            if let Ok(meta) = crate::tags::values(&file) {
                if !field(&meta["title"]).is_empty() {
                    t.title = field(&meta["title"])
                }
                if !field(&meta["artist"]).is_empty() {
                    t.artist = field(&meta["artist"])
                }
                if t.year.is_empty() {
                    t.year = field(&meta["date"])
                }
            }
        }
        let mut push = |mut t: Track| {
            let mark = marks.get(&t.key).copied().unwrap_or(&Value::Null);
            if t.title.is_empty() {
                t.title = t
                    .audio
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string()
            }
            let display = join(&[&t.artist, &t.title], " - ");
            rows.push(json!([
                t.key,
                display,
                t.seconds,
                flag(&mark["highlighted"]),
                flag(&mark["selected"]),
                t.title
            ]));
            tracks.push(t);
        };
        if let Some((id, parts)) = cues
            .remove(&file)
            .filter(|(_, p)| t.seconds <= 0. || p.last().unwrap().start.unwrap() < t.seconds)
        {
            for (i, part) in parts.iter().enumerate() {
                let mut track = t.clone();
                track.key = format!("{id}#track={:02}", part.number);
                track.id = root.join(&track.key);
                track.start = part.start.unwrap();
                track.end = parts.get(i + 1).and_then(|p| p.start);
                track.seconds = (track.end.unwrap_or(t.seconds) - track.start).max(0.);
                if !part.title.is_empty() {
                    track.title = part.title.clone()
                }
                if !part.artist.is_empty() {
                    track.artist = part.artist.clone()
                }
                push(track)
            }
        } else {
            push(t)
        }
    }
    let mut summary = join(&[&artist, &album], " - ");
    if !year.is_empty() {
        summary.push_str(&format!("（{year}）"))
    }
    Album {
        data: json!({"path":root,"revision":revision,"tracks":rows,"cover":picture,"cover_stamp":cover_stamp,"folder_stamp":folder_stamp,"title":join(&[&artist,&album]," — "),"sub":join(&[&year,&label]," · ")}),
        tracks,
        md,
        summary,
        rating: num(&db["rating"]),
        reviewed: !field(&db["personal_comment"]).is_empty(),
        remote: flag(&db["synced"]) || db["remote_id"].is_string(),
    }
}
#[test]
fn encodings() {
    assert_eq!(repair("ÀÏÐÂÎÅ"), "老新闻");
    assert_eq!(repair("François"), "François");
    assert_eq!(repair("ä¸­æ\u{96}\u{87}"), "中文");
}
