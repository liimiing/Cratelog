use crate::{
    Value,
    catalog::{Track, field, read},
    flag, json, num, txt,
};
use md5::{Digest, Md5};
use reqwest::blocking::Client;
use rusqlite::{Connection, params};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn client() -> Option<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(6))
        .build()
        .ok()
}
pub fn catalog(cfg: &Value) -> Receiver<Value> {
    let (tx, rx) = channel();
    let url = txt(&cfg["url"]);
    let token = txt(&cfg["token"]);
    if token.is_empty() || url.is_empty() {
        return rx;
    }
    thread::spawn(move || {
        let Ok(url) = crate::online::safe(&url) else {
            return;
        };
        let Some(http) = client() else { return };
        let response = http
            .get(url)
            .query(&[("catalog", "1")])
            .bearer_auth(&token)
            .header("X-Cratelog-Token", token)
            .send();
        if let Ok(r) = response
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json::<Value>())
        {
            if r["catalog"].is_array() {
                let _ = tx.send(r["catalog"].clone());
            }
        }
    });
    rx
}
pub(crate) fn sync_path(s: &str) -> &str {
    let s = if s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.as_bytes().get(1) == Some(&b':')
    {
        &s[2..]
    } else {
        s
    };
    if let Some(i) = s.find("/.mounty/") {
        &s[i + "/.mounty".len()..]
    } else if s.ends_with("/.mounty") {
        ""
    } else {
        s
    }
}
pub(crate) fn text_key(s: &str) -> String {
    icu_normalizer::ComposingNormalizer::new_nfc()
        .normalize(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn norm(s: &str) -> String {
    text_key(sync_path(&s.replace('\\', "/")).trim_end_matches('/'))
}
fn filename_key(s: &str) -> String {
    text_key(&s.replace(
        |ch: char| r#"_<>:"/\|?*＜＞：＂／＼｜？＊"#.contains(ch),
        " ",
    ))
}
fn match_name<'a>(rows: &'a [Value], m: &Value) -> Vec<&'a Value> {
    for key in [text_key, filename_key] {
        let a = key(&field(&m["音乐人"]));
        let b = key(&field(&m["专辑名"]));
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let matches = rows
            .iter()
            .filter(|r| key(&field(&r["artist"])) == a && key(&field(&r["album"])) == b)
            .collect::<Vec<_>>();
        if !matches.is_empty() {
            return matches;
        }
    }
    vec![]
}
pub(crate) fn candidate_exists(records: &Value, dir: &Path, db: &Value, parsed: &Value) -> bool {
    let rows = crate::native::list(records);
    let path = norm(&dir.to_string_lossy());
    rows.iter()
        .any(|r| r["id"] == db["id"] || r["path"].as_str().is_some_and(|p| norm(p) == path))
        || !match_name(rows, &db["metadata"]).is_empty()
        || !match_name(rows, parsed).is_empty()
}
pub fn lookup<'a>(records: &'a Value, dir: &Path) -> Option<&'a Value> {
    let rows = records.as_array()?;
    let db = read(&dir.join(".cratelog.json"));
    if let Some(id) = db["id"].as_str().filter(|id| !id.is_empty())
        && let Some(row) = rows.iter().find(|r| r["id"] == id)
    {
        return Some(row);
    }
    let path = norm(&dir.to_string_lossy());
    let mut matching = rows
        .iter()
        .filter(|r| r["path"].as_str().is_some_and(|p| norm(p) == path));
    if let Some(first) = matching.next() {
        return matching.next().is_none().then_some(first);
    }
    let m = read(&dir.join("album_info.json"));
    let parsed = crate::organizer::parsed(&crate::catalog::name(dir));
    for metadata in [if m.is_object() { &m } else { &db["metadata"] }, &parsed] {
        let mut matches = match_name(rows, metadata);
        if matches.is_empty() {
            continue;
        }
        if matches.len() > 1 {
            matches.retain(|r| field(&r["year"]) == field(&metadata["出版年份"]))
        }
        return if matches.len() == 1 {
            Some(matches[0])
        } else {
            None
        };
    }
    None
}
pub fn paths(records: &Value, rows: &mut [Value]) {
    let keys: std::collections::HashSet<_> = records
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["path"].as_str().map(norm))
        .collect();
    for r in rows {
        r[3] = json!(keys.contains(&norm(&txt(&r[0]))));
    }
}
pub fn web(url: &str, id: &str) -> Option<String> {
    let mut parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return None;
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.path_segments_mut().ok()?.pop().push("cratelog.php");
    parsed.query_pairs_mut().append_pair("album", id);
    Some(parsed.to_string())
}
pub(crate) fn secret(v: &str) -> Option<String> {
    if !v.starts_with("dpapi:") {
        return Some(v.to_owned());
    }
    #[cfg(not(windows))]
    {
        None
    }
    #[cfg(windows)]
    {
        use base64::Engine;
        use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
        let mut data = base64::engine::general_purpose::STANDARD
            .decode(&v[6..])
            .ok()?;
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as _,
            pbData: data.as_mut_ptr(),
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe {
            if CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                &mut out,
            ) == 0
                || out.pbData.is_null()
            {
                return None;
            }
            let text = String::from_utf8(
                std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec(),
            )
            .ok();
            LocalFree(out.pbData.cast());
            text
        }
    }
}
pub(crate) fn call(http: &Client, cfg: &Value, method: &str, track: &Value) -> Option<Value> {
    let mut fields = BTreeMap::<String, String>::new();
    for (k, v) in track.as_object()? {
        fields.insert(k.clone(), field(v));
    }
    fields.insert("api_key".into(), txt(&cfg["key"]));
    if let Some(session) = cfg["session"].as_str() {
        fields.insert("sk".into(), secret(session)?);
    }
    fields.insert("method".into(), method.into());
    let mut sig = Md5::new();
    for (k, v) in &fields {
        sig.update(k.as_bytes());
        sig.update(v.as_bytes())
    }
    sig.update(secret(cfg["secret"].as_str()?)?.as_bytes());
    let sig = sig
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    fields.insert("api_sig".into(), sig);
    fields.insert("format".into(), "json".into());
    http.post("https://ws.audioscrobbler.com/2.0/")
        .form(&fields)
        .send()
        .ok()?
        .json()
        .ok()
}
fn flush(db: &Connection, http: &Client, cfg: &Value, path: &Path) -> rusqlite::Result<()> {
    let mut q=db.prepare("SELECT id,payload FROM pending WHERE username=? AND api_key=? AND error IS NULL ORDER BY id LIMIT 50")?;
    let rows = q
        .query_map(params![txt(&cfg["username"]), txt(&cfg["key"])], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, raw) in rows {
        if read(path)["lastfm"] != *cfg {
            break;
        }
        let Ok(payload) = serde_json::from_str(&raw) else {
            continue;
        };
        let Some(r) = call(http, cfg, "track.scrobble", &payload) else {
            break;
        };
        if !r["scrobbles"].is_object() {
            break;
        }
        let code = field(&r["scrobbles"]["scrobble"]["ignoredMessage"]["code"]);
        if !code.is_empty() && code != "0" {
            db.execute(
                "UPDATE pending SET error=? WHERE id=?",
                params![format!("Last.fm ignored: {code}"), id],
            )?;
        } else {
            db.execute("DELETE FROM pending WHERE id=?", [id])?;
        }
    }
    Ok(())
}
#[derive(Default)]
struct Listening {
    previous: Option<(Instant, f64)>,
    elapsed: f64,
    timestamp: u64,
    now: bool,
    sent: bool,
}
impl Listening {
    fn advance(&mut self, pos: f64, clock: Instant) {
        if let Some((then, old)) = self.previous {
            let delta = pos - old;
            let elapsed = clock.duration_since(then).as_secs_f64();
            if delta > 0. && elapsed < 5. && delta <= elapsed + 0.75 {
                self.elapsed += delta;
            }
        }
        self.previous = Some((clock, pos))
    }
}
pub struct Lastfm {
    listening: Listening,
    pipe: Option<Sender<Option<Value>>>,
    db: Option<Connection>,
    cfg: Value,
}
impl Lastfm {
    pub fn new(path: PathBuf, cfg: Value) -> Self {
        let mut service = Self {
            listening: Listening::default(),
            pipe: None,
            db: None,
            cfg: cfg.clone(),
        };
        if !flag(&cfg["enabled"])
            || ["username", "session", "secret", "key"]
                .iter()
                .any(|k| field(&cfg[*k]).is_empty())
        {
            return service;
        }
        let file = path.with_file_name("cratelog_lastfm_queue.sqlite");
        let Ok(db) = Connection::open(&file) else {
            return service;
        };
        if db.execute("CREATE TABLE IF NOT EXISTS pending(id INTEGER PRIMARY KEY,username TEXT,api_key TEXT,payload TEXT,error TEXT DEFAULT NULL)",[]).is_err(){return service}
        let (tx, rx) = channel::<Option<Value>>();
        service.pipe = Some(tx);
        service.db = Some(db);
        thread::spawn(move || {
            let (Ok(db), Some(http)) = (Connection::open(file), client()) else {
                return;
            };
            loop {
                let msg = match rx.recv_timeout(Duration::from_secs(60)) {
                    Ok(t) => t,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => break,
                };
                if read(&path)["lastfm"] != cfg {
                    break;
                }
                if let Some(t) = msg {
                    let _ = call(&http, &cfg, "track.updateNowPlaying", &t);
                } else {
                    let _ = flush(&db, &http, &cfg, &path);
                }
            }
        });
        service
    }
    pub fn begin(&mut self) {
        self.listening = Listening {
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            ..Default::default()
        };
    }
    pub fn reset(&mut self) {
        self.listening.previous = None
    }
    pub fn sample(&mut self, t: &Track, state: &Value) {
        let (Some(pipe), Some(db)) = (&self.pipe, &self.db) else {
            return;
        };
        if state["playback"] != "playing" || t.artist.is_empty() || t.title.is_empty() {
            self.reset();
            return;
        }
        let l = &mut self.listening;
        l.advance(num(&state["position"]), Instant::now());
        let duration = num(&state["duration"]);
        if l.now && (l.sent || duration <= 30. || l.elapsed < (duration / 2.).min(240.)) {
            return;
        }
        let mut payload = json!({"artist":t.artist,"track":t.title,"album":t.album});
        if duration > 0. {
            payload["duration"] = json!(duration.round() as u64)
        }
        if !l.now {
            l.now = true;
            let _ = pipe.send(Some(payload));
            return;
        }
        payload["timestamp"] = json!(l.timestamp);
        if db
            .execute(
                "INSERT INTO pending(username,api_key,payload) VALUES(?,?,?)",
                params![
                    txt(&self.cfg["username"]),
                    txt(&self.cfg["key"]),
                    payload.to_string()
                ],
            )
            .is_ok()
        {
            l.sent = true;
            let _ = pipe.send(None);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sync_unicode_paths() {
        let path = Path::new(r"D:\唱片\Björk - Café");
        let row =
            json!({"path":"/Volumes/Music/.mounty/唱片/Bjo\u{308}rk - Cafe\u{301}","id":"one"});
        let records = json!([row]);
        assert_eq!(lookup(&records, path).unwrap()["id"], "one");
        assert!(lookup(&json!([row, row]), path).is_none());
        assert_eq!(filename_key("A：B／C"), filename_key("A_B_C"));
    }
    #[test]
    fn seek_is_not_listening() {
        let mut l = Listening::default();
        let now = Instant::now();
        l.advance(1., now);
        l.advance(120., now + Duration::from_secs(1));
        l.advance(121., now + Duration::from_secs(2));
        assert_eq!(l.elapsed, 1.)
    }
    #[test]
    fn web_link() {
        assert_eq!(
            web("https://example.org/api.php", "a b").unwrap(),
            "https://example.org/cratelog.php?album=a+b"
        )
    }
}
