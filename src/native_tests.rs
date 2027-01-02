//! End-to-end operation checks. All writes stay under an isolated temporary directory.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
};
struct Sandbox(PathBuf);
impl Drop for Sandbox {
    fn drop(&mut self) {
        if self.0.parent() == Some(std::env::temp_dir().as_path())
            && name(&self.0).starts_with("cratelog-port-")
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn task() -> (Sandbox, Task) {
    let root = std::env::temp_dir().join(format!("cratelog-port-{}", uuid::Uuid::new_v4()));
    let folder = root.join("测试唱片");
    fs::create_dir_all(&folder).unwrap();
    let labels: Value = serde_json::from_str(include_str!("../assets/labels.json")).unwrap();
    let task = Task {
        progress: None,
        op: "settings".into(),
        dir: folder,
        root: root.clone(),
        path: root.join("cratelog_settings.json"),
        config: json!({"language":"zh_CN"}),
        labels: labels["zh_CN"].clone(),
        files: vec![],
        data: json!({}),
        cancel: Default::default(),
        state: json!({"style":{"size":40.0}}),
    };
    (Sandbox(root), task)
}
fn sound(p: &Path) {
    let mut b = vec![];
    let n = 16000u32;
    b.extend(b"RIFF");
    b.extend((36 + n).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(8000u32.to_le_bytes());
    b.extend(n.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(n.to_le_bytes());
    b.resize(n as usize + 44, 0);
    fs::write(p, b).unwrap()
}
fn action(t: &mut Task, op: &str) -> Value {
    t.op = op.into();
    let v = t.run().unwrap_or_else(|e| panic!("{op} · {e}"));
    if v["sheet"].is_object() {
        t.data = v["sheet"]["data"].clone()
    }
    v
}
#[test]
fn settings_review_and_marks() {
    let (_root, mut t) = task();
    let s = action(&mut t, "settings");
    assert_eq!(list(&s["sheet"]["tabs"]).len(), 4);
    t.data["key"] = json!("fake");
    t.data["model"] = json!("test");
    t.data["bold"] = json!(true);
    t.data["disable_tooltips"] = json!(true);
    action(&mut t, "save_settings");
    let cfg = read(&t.path);
    assert_eq!(cfg["subtitle"]["size"], 40);
    assert_eq!(cfg["llm"]["key"], "fake");
    assert_eq!(cfg["disable_tooltips"], true);
    sound(&t.dir.join("one.wav"));
    t.files = catalog::scan(&t.dir, 1).tracks;
    let review = action(&mut t, "review");
    assert_eq!(review["popup"], "review");
    assert_eq!(review["unrated"], "未评分");
    t.data = review["data"].clone();
    t.data["comment"] = json!("好".repeat(10001));
    t.op = "save_review".into();
    assert!(t.run().is_err());
    assert!(!dbpath(&t.dir).exists());
    t.data["rating"] = json!("3.5");
    t.data["comment"] = json!("测试 ★");
    assert_eq!(action(&mut t, "save_review")["review_saved"], true);
    action(&mut t, "selected");
    action(&mut t, "highlighted");
    let db = read(&dbpath(&t.dir));
    assert_eq!(db["rating"], 3.5);
    assert_eq!(db["personal_comment"], "测试 ★");
    assert_eq!(db["tracks"][0]["selected"], true);
    assert_eq!(db["tracks"][0]["highlighted"], true);
    t.op = "save_review".into();
    assert!(t.run().is_err());
}
#[test]
fn tags_batch_cue_and_wma() {
    let (_root, mut t) = task();
    let p = t.dir.join("sample.wav");
    sound(&p);
    for ext in ["flac", "wma", "mp3", "m4a", "ogg"] {
        let mut cmd = crate::cmd(crate::media_tool("ffmpeg"));
        assert!(
            cmd.args(["-nostdin", "-loglevel", "error", "-i"])
                .arg(&p)
                .args(["-metadata", "title=Original", "-metadata", "track=7"])
                .arg(t.dir.join(format!("sample.{ext}")))
                .status()
                .unwrap()
                .success()
        );
    }
    // An .ogg extension does not guarantee Vorbis. Exercise Opus explicitly when available.
    let encoders = crate::cmd(crate::media_tool("ffmpeg"))
        .args(["-hide_banner", "-encoders"])
        .output()
        .unwrap();
    let opus = String::from_utf8_lossy(&encoders.stdout)
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some("libopus"));
    if opus {
        assert!(
            crate::cmd(crate::media_tool("ffmpeg"))
                .args(["-nostdin", "-loglevel", "error", "-i"])
                .arg(&p)
                .args(["-c:a", "libopus", "-metadata", "title=Opus test"])
                .arg(t.dir.join("opus.ogg"))
                .status()
                .unwrap()
                .success()
        );
    }
    t.files = catalog::scan(&t.dir, 1).tracks;
    assert_eq!(t.files.len(), 6 + usize::from(opus));
    if opus {
        assert!(t.files.iter().any(|f| f.title == "Opus test"));
    }
    action(&mut t, "tags");
    t.data["use_artist"] = json!(true);
    t.data["artist"] = json!("老新闻");
    t.data["title"] = json!("Ignored");
    t.data["tracknumber"] = json!("22");
    action(&mut t, "save_tags");
    for f in &t.files {
        let a = tags::values(&f.audio).unwrap();
        assert_eq!(a["artist"], "老新闻");
        assert_ne!(a["title"], "Ignored");
        assert_ne!(a["tracknumber"], "22");
    }
    let cue = t.dir.join("disc.cue");
    fs::write(&cue,"FILE \"sample.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"old\"\r\n    INDEX 01 00:00:00\r\n").unwrap();
    t.files = catalog::scan(&t.dir, 2)
        .tracks
        .into_iter()
        .filter(|v| v.key.contains("#track"))
        .collect();
    action(&mut t, "tags");
    t.data["title"] = json!("新");
    action(&mut t, "save_tags");
    let result = fs::read_to_string(cue).unwrap();
    assert!(result.contains("TITLE \"新\"\r\n    INDEX 01 00:00:00"));
}
#[test]
fn single_search_keeps_target() {
    let (_root, mut t) = task();
    let p = action(&mut t, "single_search");
    assert_eq!(p["popup"], "discogs");
    assert_eq!(p["folder"], "测试唱片");
    assert_eq!(p["labels"]["cancel"], "取消");
    t.data = json!({"_base":t.root,"_dir":t.dir});
    let p = action(&mut t, "single_search");
    assert_eq!(p["data"]["_base"], json!(t.root));
    assert_eq!(p["data"]["_dir"], json!(t.dir));
    assert!(!t.dir.join("album_info.json").exists());
}
#[test]
fn organizer_roundtrip() {
    let (_root, mut t) = task();
    action(&mut t, "manual_input");
    t.data["音乐人"] = json!("A");
    t.data["专辑名"] = json!("B");
    action(&mut t, "save_info");
    let s = action(&mut t, "view_details");
    assert!(field(&s["sheet"]["copy"]).contains("A"));
    let workbook = action(&mut t, "export_excel");
    assert_eq!(&fs::read(field(&workbook["notice"])).unwrap()[..2], b"PK");
    let dialog = action(&mut t, "rename_folder");
    assert_eq!(dialog["popup"], "rename");
    assert_eq!(dialog["data"]["new"], "A - B");
    t.data = dialog["data"].clone();
    action(&mut t, "rename_apply");
    assert!(t.root.join("A - B/album_info.json").exists());
}
fn server(response: Value) -> (String, std::thread::JoinHandle<String>) {
    raw_server("application/json", response.to_string())
}
fn raw_server(mime: &'static str, body: String) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut c, _) = listener.accept().unwrap();
        c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut data = vec![];
        let mut buf = [0; 4096];
        loop {
            let n = c.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let len = String::from_utf8_lossy(&data[..i])
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")?
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap_or(0);
                if data.len() >= i + 4 + len {
                    break;
                }
            }
        }

        write!(c,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        String::from_utf8_lossy(&data).into_owned()
    });
    (format!("http://{addr}/v1"), handle)
}
#[test]
fn local_http_models_and_research() {
    let (_root, mut t) = task();
    for (k, v, route) in [
        (
            "responses",
            json!({"status":"completed","output":[{"type":"message","content":[{"text":"hello"}]}]}),
            "/responses",
        ),
        (
            "gemini",
            json!({"candidates":[{"content":{"parts":[{"text":"hello"}]}}]}),
            ":generateContent",
        ),
        (
            "anthropic",
            json!({"content":[{"type":"text","text":"hello"}]}),
            "/messages",
        ),
        (
            "openai",
            json!({"choices":[{"message":{"content":"hello"}}]}),
            "/chat/completions",
        ),
    ] {
        let (url, h) = server(v);
        let cfg = json!({"key":"test","model":"sample","provider":k,"base":url});
        assert_eq!(
            online::request(&t, &cfg, Some("hello"), None).unwrap(),
            "hello"
        );
        assert!(h.join().unwrap().contains(route))
    }
    let (url, h) = server(json!({"data":[{"id":"m"}]}));
    let cfg = json!({"key":"test","provider":"openai","base":url});
    assert_eq!(online::request(&t, &cfg, None, None).unwrap()[0][0], "m");
    assert!(h.join().unwrap().starts_with("GET /v1/models"));
    let (url, h) = server(json!({"choices":[{"message":{"content":"# 测试"}}]}));
    t.config["llm"] = json!({"provider":"openai","base":url,"model":"m","key":"test"});
    action(&mut t, "ai");
    assert!(h.join().unwrap().contains("作品信息详细整理汇编"));
    assert_eq!(
        fs::read_to_string(t.dir.join("AI-Info.md")).unwrap(),
        "# 测试\n"
    );
    action(&mut t, "ai");
    fs::write(t.dir.join("AI-Info.md"), "new content").unwrap();
    t.op = "ai_replace".into();
    assert!(t.run().is_err());
}
#[test]
fn cancelled_request_keeps_original_markdown() {
    let (_root, mut t) = task();
    let file = t.dir.join("AI-Info.md");
    fs::write(&file, "# Existing").unwrap();
    let (url, server) = server(json!({"choices":[{"message":{"content":"# Replacement"}}]}));
    t.config["llm"] = json!({"key":"fake","model":"m","provider":"openai","base":url});
    action(&mut t, "ai");
    t.op = "ai_replace".into();
    t.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(t.run().is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "# Existing");
    // The cancelled job must not have sent a request. Release the local listener.
    assert!(!server.is_finished());
    let mut cfg = t.config["llm"].clone();
    cfg["key"] = json!("finish");
    t.cancel = Default::default();
    let _ = online::request(&t, &cfg, Some("hello"), None);
    assert!(server.join().unwrap().contains("Bearer finish"));
}
#[test]
fn responses_stream_and_disconnect() {
    let (_root, mut t) = task();
    let (tx, rx) = std::sync::mpsc::channel();
    t.progress = Some(tx);
    let complete = json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"web_search_call","status":"completed"},{"type":"message","content":[{"text":"# 专辑","annotations":[{"url":"https://example.org/source"}]}]}]}});
    let data = ": keepalive\r\n\r\ndata: {\"type\":\"response.web_search_call.searching\"}\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"# Partial\"}\n\n";
    let (url, worker) = raw_server(
        "text/event-stream; charset=utf-8",
        format!("{data}event: response.completed\ndata: {complete}\n\n"),
    );
    let mut cfg = json!({"provider":"responses","key":"test-secret","model":"m","base":url});
    let result = online::request(&t, &cfg, Some("album"), Some("prompt")).unwrap();
    assert_eq!(result, "# 专辑\n\n- <https://example.org/source>");
    let req = worker.join().unwrap();
    assert!(req.starts_with("POST /v1/responses ") && req.contains("\"stream\":true"));
    assert!(rx.try_iter().any(|v| v.contains("Markdown")));
    let file = t.dir.join("AI-Info.md");
    fs::write(&file, "# Original").unwrap();
    t.op = "ai_replace".into();
    t.data = json!({"stamp":stamp(&file)});
    for (body, reason) in [
        (data, "EOF"),
        (
            "data: {\"type\":\"error\",\"message\":\"test-secret rejected\"}\n\n",
            "rejected",
        ),
    ] {
        let (url, worker) = raw_server("text/event-stream", body.to_owned());
        cfg["base"] = json!(url);
        t.config["llm"] = cfg.clone();
        let err = online::research(&t).unwrap_err().to_string();
        assert!(
            err.contains(reason) && !err.contains("test-secret"),
            "{err}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Original");
        worker.join().unwrap();
    }
}
#[test]
fn official_responses_retry_and_validation() {
    let (_root, mut t) = task();
    let (tx, rx) = std::sync::mpsc::channel();
    t.progress = Some(tx);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        let mut requests = vec![];
        for status in [500, 200, 500, 500, 500] {
            let mut c = loop {
                if let Ok((c, _)) = listener.accept() {
                    break c;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10))
            };
            c.set_nonblocking(false).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut data = Vec::new();
            loop {
                let mut buf = [0; 4096];
                let n = c.read(&mut buf).unwrap();
                assert!(n > 0);
                data.extend_from_slice(&buf[..n]);
                if let Some(j) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    if let Ok(v) = serde_json::from_slice::<Value>(&data[j + 4..]) {
                        assert!(data.starts_with(b"POST /v1/responses "));
                        requests.push(v);
                        break;
                    }
                }
            }
            let body=if status==200{json!({"status":"completed","output":[{"type":"web_search_call","status":"completed"},{"type":"message","content":[{"text":"# Album"}]}]})}else{json!({"error":{"message":"failed sample-secret"}})}.to_string();
            write!(c,"HTTP/1.1 {status} Response\r\nx-request-id: req_sample\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
        requests
    });
    let cfg = json!({"provider":"openai","model":"sample","key":"sample-secret","base":base});
    let call = || online::request_api(&t, &cfg, Some("album"), Some("research"), true);
    assert_eq!(call().unwrap(), "# Album");
    let error = call().unwrap_err().to_string();
    assert!(
        error.contains("500")
            && error.contains("req_sample")
            && error.contains("3/3")
            && !error.contains("sample-secret")
    );
    assert!(rx.try_iter().any(|v| v.contains("↻")));
    let calls = worker.join().unwrap();
    assert!(
        calls
            .iter()
            .all(|b| b == &calls[0] && b["tools"][0]["type"] == "web_search")
    );
    let (url, h) = server(
        json!({"status":"completed","output":[{"type":"message","content":[{"text":"hello"}]}]}),
    );
    let cfg = json!({"base":url,"model":"sample","key":"test"});
    assert_eq!(
        online::request_api(&t, &cfg, Some("hello"), None, true).unwrap(),
        "hello"
    );
    let req = h.join().unwrap();
    assert!(req.starts_with("POST /v1/responses ") && !req.contains("web_search"));
    let (url, h) = server(
        json!({"status":"completed","output":[{"type":"message","content":[{"text":"# No search"}]}]}),
    );
    let cfg = json!({"base":url,"model":"sample","key":"test"});
    assert!(online::request_api(&t, &cfg, Some("album"), Some("research"), true).is_err());
    h.join().unwrap();
}
fn sync_receipt(t: &Task) -> Value {
    let mut db = album(&t.dir).unwrap();
    store_album(&t.dir, &mut db, &stamp(&dbpath(&t.dir))).unwrap();
    db["_revision"] = json!(2);
    db["documents"] = json!([]);
    db["images"] = json!([]);
    json!({"schema_version":5,"revision":2,"album":db})
}
#[test]
fn missing_image_receipt() {
    let (_root, mut t) = task();
    sound(&t.dir.join("a.wav"));
    image::RgbImage::new(8, 8)
        .save(t.dir.join("封面.png"))
        .unwrap();
    let (url, h) = server(sync_receipt(&t));
    t.config["url"] = json!(url);
    t.config["token"] = json!("test");
    t.op = "sync".into();
    let before = read(&dbpath(&t.dir));
    assert!(t.run().unwrap_err().to_string().contains("SHA-256"));
    h.join().unwrap();
    assert_eq!(before, read(&dbpath(&t.dir)));
}
#[test]
fn sync_and_conflict() {
    let (_root, mut t) = task();
    sound(&t.dir.join("a.wav"));
    let (url, h) = server(sync_receipt(&t));
    t.config["url"] = json!(url);
    t.config["token"] = json!("test");
    action(&mut t, "sync");
    let request = h.join().unwrap();
    assert!(request.contains("name=\"album\""));
    assert!(request.contains("name=\"revision\""));
    assert_eq!(read(&dbpath(&t.dir))["_revision"], 2);
    let (url, h) = server(
        json!({"album":{"id":"r","_revision":4,"metadata":{"专辑名":"remote"},"tracks":[],"rating":4}}),
    );
    t.config["url"] = json!(url);
    let panel = action(&mut t, "record:r");
    assert!(h.join().unwrap().contains("id=r"));
    assert!(list(&panel["sheet"]["data"]["diffs"]).len() >= 2);
    assert_eq!(read(&dbpath(&t.dir))["_revision"], 2)
}

#[test]
fn responses_refused_reports_endpoint() {
    let (_root, t) = task();
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let cfg = json!({"provider":"responses","base":format!("http://{addr}/v1"),"key":"sample-secret","model":"example"});
    let e = online::request(&t, &cfg, Some("album"), Some("prompt"))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains(&addr.to_string())
            && e.contains("connect")
            && e.contains("/responses")
            && e.contains("3/3")
            && !e.contains("sample-secret"),
        "{e}"
    );
}

#[test]
fn rename_dialog() {
    let (_root, mut t) = task();
    let old = t.dir.clone();
    t.data = json!({"_base":t.root,"_dir":old});
    let p = action(&mut t, "rename_folder");
    assert_eq!(p["data"]["new"], name(&old));
    assert_eq!(p["cancel"], "取消");
    assert_eq!(p["data"]["_base"], json!(t.root));
    assert_eq!(p["data"]["_dir"], json!(old));
    assert!(old.is_dir());
    assert_eq!(
        organizer::suggested(&json!({"音乐人":" A//B.","出版年份":1971,"专辑名":"...C:?D"})),
        "A_B - 1971 - C_D"
    );
    fs::create_dir(t.root.join("Taken")).unwrap();
    t.op = "rename_apply".into();
    for invalid in ["", "../outside", "a/b", "Taken"] {
        t.data["new"] = json!(invalid);
        assert!(t.run().is_err());
        assert!(old.is_dir());
    }
    t.data["new"] = json!("测试 - 成功");
    assert_eq!(t.run().unwrap()["rename_saved"], true);
    assert!(t.root.join("测试 - 成功").is_dir());
}

#[test]
fn discogs_selected_batch() {
    let (_sandbox, mut t) = task();
    let paths: Vec<_> = [
        "01 - Café",
        "02 - 老新闻",
        "03 - Ａ＆Ｂ",
        "04 - 繁體中文",
        "05 - ガラス",
        "06 - Волна",
    ]
    .iter()
    .map(|n| {
        let p = t.root.join(n);
        fs::create_dir(&p).unwrap();
        p
    })
    .collect();
    let existing = paths[5].join("album_info.json");
    fs::write(&existing, "{}").unwrap();
    t.data = json!({"_base":t.root,"_dir":paths[2],"_picked":[paths[5],paths[0],paths[2],paths[3],paths[3],t.root.join("../outside")]});
    let prompt = action(&mut t, "query_selected");
    assert_eq!(prompt["sheet"]["data"]["refresh_existing"], false);
    let picked = organizer::selected_dirs(&t).unwrap();
    assert_eq!(
        picked,
        vec![
            paths[0].clone(),
            paths[2].clone(),
            paths[3].clone(),
            paths[5].clone()
        ]
    );
    let mut calls = vec![];
    t.op = "process_selected".into();
    let result =
        organizer::batch::execute(&t, &t.root, picked.clone(), Duration::ZERO, |p, old| {
            calls.push(p.to_owned());
            if p == paths[0] {
                return Err("network".into());
            }
            if p == paths[2] {
                return Ok(None);
            }
            write_json(&p.join("album_info.json"), &json!({"专辑名":name(p)}), old)?;
            Ok(Some("123".into()))
        })
        .unwrap();
    assert_eq!(calls, picked[..3]);
    assert_eq!(fs::read_to_string(&existing).unwrap(), "{}");
    for i in [1, 4] {
        assert!(!paths[i].join("album_info.json").exists())
    }
    assert_eq!(
        read(&paths[3].join("album_info.json"))["专辑名"],
        "04 - 繁體中文"
    );
    let msg = txt(&result["sheet"]["message"]);
    for word in ["查询失败 1", "已完成 1", "未找到 1", "已跳过 1"] {
        assert!(msg.contains(word), "{msg}")
    }
    t.data["refresh_existing"] = json!(true);
    let mut visited = false;
    organizer::batch::execute(
        &t,
        &t.root,
        vec![paths[5].clone()],
        Duration::ZERO,
        |_, old| {
            assert!(!old.is_empty());
            visited = true;
            Ok(None)
        },
    )
    .unwrap();
    assert!(visited);
    fs::write(&existing, "{\"edit\":true}").unwrap();
    organizer::batch::execute(
        &t,
        &t.root,
        vec![paths[5].clone()],
        Duration::ZERO,
        |_, _| panic!("changed"),
    )
    .unwrap();
    let mut count = 0;
    organizer::batch::execute(&t, &t.root, picked, Duration::ZERO, |_, _| {
        count += 1;
        t.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(None)
    })
    .unwrap();
    assert_eq!(count, 1);
    t.data["_picked"] = json!([]);
    assert!(organizer::selected_dirs(&t).is_err());
}
#[test]
fn discogs_album_text_roundtrip() {
    let (_sandbox, mut t) = task();
    let path = t.dir.join("album_info.json");
    let original = json!({"音乐人":"王菲","专辑名":"老新闻","曲目表":[{"标题":"老新闻","时长":"3:00","位置":"A1"}]});
    let text = original.to_string();
    let mut utf16 = vec![255, 254];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    for bytes in [
        utf16,
        encoding_rs::GBK.encode(&text).0.to_vec(),
        format!("\u{feff}{text}").into_bytes(),
    ] {
        fs::write(&path, bytes).unwrap();
        assert_eq!(read(&path), original);
        let detail = action(&mut t, "view_details");
        assert!(txt(&detail["sheet"]["copy"]).contains("A1   老新闻   3:00"));
    }
    action(&mut t, "manual_input");
    let value = "  Café · Cafe\u{301} · 樂 · ☆ · 🎵 \n  день & 100% + #1  ";
    t.data["备注信息"] = json!(value);
    action(&mut t, "save_info");
    assert_eq!(read(&path)["备注信息"], value);
    assert_eq!(read(&path)["曲目表"], original["曲目表"]);
}

#[test]
fn organizer_actions_and_locales() {
    let (_sandbox, mut t) = task();
    t.data = json!({});
    let panel = action(&mut t, "organize");
    assert_eq!(panel["sheet"]["data"]["_picked"], json!([]));
    let mut actions = Vec::new();
    for a in list(&panel["sheet"]["buttons"]) {
        actions.push(txt(&a[0]))
    }
    for item in list(&panel["sheet"]["items"]) {
        if item[1] == "buttons" {
            for a in list(&item[4]) {
                actions.push(txt(&a[0]))
            }
        }
    }
    for k in [
        "choose_dir",
        "org_player",
        "process",
        "batch_rename",
        "export_excel",
        "org_sync_all",
        "org_sync",
        "org_play",
        "view_details",
        "single_search",
        "manual_input",
        "rename_folder",
        "open_folder",
    ] {
        assert!(actions.contains(&k.to_owned()), "{k}")
    }
    for lang in langs().as_object().unwrap().values() {
        for key in [
            "discogs_selected",
            "org_pending",
            "org_all",
            "org_clear",
            "org_replace",
            "skipped",
            "status",
        ] {
            assert!(!field(&lang[key]).is_empty(), "{key}")
        }
    }
    t.data["_dir"] = json!(t.dir);
    let play = action(&mut t, "org_play");
    assert_eq!(play["browse"], json!(t.dir));
    assert!(flag(&play["play"]));
    let pick = action(&mut t, "org_player");
    assert_eq!(pick["browse"], json!(t.dir));
    let second = t.root.join("未选择");
    fs::create_dir(&second).unwrap();
    let (url, h) = server(sync_receipt(&t));
    t.config["url"] = json!(url);
    t.config["token"] = json!("test");
    t.data = json!({"_base":t.root,"_picked":[t.dir]});
    action(&mut t, "org_sync");
    assert!(h.join().unwrap().contains("name=\"album\""));
    assert!(!dbpath(&second).exists());
}

#[test]
fn organizer_batch_rename() {
    let (_temp, mut t) = task();
    let other = t.root.join("另一个");
    fs::create_dir(&other).unwrap();
    for p in [&t.dir, &other] {
        write_json(
            &p.join("album_info.json"),
            &json!({"音乐人":"Björk","专辑名":"愛：A/B?","出版年份":1993}),
            "",
        )
        .unwrap();
    }
    t.data = json!({"_base":t.root});
    action(&mut t, "batch_rename");
    assert_eq!(list(&t.data["moves"]).len(), 2);
    for i in 0..2 {
        t.data[format!("move{i}")] = json!(t.data["moves"][i][0] == json!(t.dir));
    }
    let v = action(&mut t, "rename_many");
    assert_eq!(list(&v["moved"]).len(), 1);
    assert!(other.is_dir());
    assert!(t.root.join("Björk - 1993 - 愛：A_B_").is_dir());
}

#[test]
#[ignore = "set CRATELOG_TEST_WEB to the existing PHP source directory; needs php with pdo_sqlite"]
fn sync_php_isolated() {
    let (_sandbox, mut t) = task();
    let web = PathBuf::from(std::env::var_os("CRATELOG_TEST_WEB").unwrap());
    let docroot = t.root.join("web");
    fs::create_dir(&docroot).unwrap();
    for file in fs::read_dir(web).unwrap().flatten() {
        let p = file.path();
        if matches!(ext(&p).as_str(), "php" | "sql")
            && name(&p).starts_with("cratelog")
            && name(&p) != "cratelog_config.php"
        {
            fs::copy(&p, docroot.join(name(&p))).unwrap();
        }
    }
    let db = t.root.join("test.sqlite");
    let token = uuid::Uuid::new_v4().simple().to_string();
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let url = format!("http://{addr}/cratelog_api.php");
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _server = Server(
        std::process::Command::new("php")
            .args([
                "-d",
                "display_errors=0",
                "-d",
                "xdebug.mode=off",
                "-d",
                "post_max_size=20M",
                "-d",
                "upload_max_filesize=10M",
                "-S",
                &addr.to_string(),
                "-t",
            ])
            .arg(&docroot)
            .env("CRATELOG_API_TOKEN", &token)
            .env("CRATELOG_DSN", format!("sqlite:{}", db.display()))
            .env("CRATELOG_DATA_DIR", t.root.join("data"))
            .env("CRATELOG_IMAGE_DIR", t.root.join("images"))
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let http = online::http(4).unwrap();
    for _ in 0..80 {
        if http.get(&url).send().is_ok_and(|r| r.status() == 401) {
            break;
        }
        std::thread::sleep(Duration::from_millis(75))
    }
    t.config = json!({"url":url,"token":token});
    t.dir = t.root.join("Björk - 1993 - 老新聞 & Café");
    let disc = t.dir.join("CD 1");
    fs::create_dir_all(&disc).unwrap();
    sound(&disc.join("碟.wav"));
    fs::write(
        disc.join("碟.cue"),
        "FILE \"碟.wav\" WAVE\n TRACK 01 AUDIO\n TITLE \"樂曲 & Été\"\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    let meta = t.dir.join("album_info.json");
    write_json(
        &meta,
        &json!({"音乐人":"Björk","专辑名":"老新聞 & Café","厂牌编号":"A#45","出版年份":1993}),
        "",
    )
    .unwrap();
    image::DynamicImage::new_rgb8(16, 16)
        .save(t.dir.join("封面.png"))
        .unwrap();
    let doc = t.dir.join("繁體 + 100% & #1.htm");
    fs::write(&doc, b"<p>test</p>").unwrap();
    action(&mut t, "review");
    t.data = json!({"rating":3.5,"comment":"第一行\n  第二行 🎵"});
    action(&mut t, "save_review");
    t.files = catalog::scan(&t.dir, 1).tracks;
    action(&mut t, "highlighted");
    action(&mut t, "selected");
    let payload = action(&mut t, "sync");
    assert!(flag(&payload["refresh_catalog"]));
    let id = txt(&read(&dbpath(&t.dir))["id"]);
    let fetch = || {
        http.get(&url)
            .query(&[("id", &id)])
            .bearer_auth(&token)
            .send()
            .unwrap()
            .json::<Value>()
            .unwrap()["album"]
            .clone()
    };
    let first = fetch();
    assert_eq!(first["metadata"]["唱片编号"], "A#45");
    assert_eq!(first["rating"], 3.5);
    assert_eq!(first["personal_comment"], "第一行\n  第二行 🎵");
    assert_eq!(first["tracks"][0]["display_name"], "01 樂曲 & Été");
    assert_eq!(first["tracks"][0]["filename"], "CD 1/碟.cue#track=01");
    assert!(flag(&first["tracks"][0]["selected"]) && flag(&first["tracks"][0]["highlighted"]));
    assert_eq!(first["images"][0]["filename"], "封面.png");
    assert_eq!(first["documents"][0]["filename"], name(&doc));
    assert_eq!(first["_revision"], 1);
    let page = format!("http://{addr}/cratelog.php");
    let detail = http
        .get(&page)
        .query(&[("album", &id)])
        .send()
        .unwrap()
        .text()
        .unwrap();
    assert!(
        detail.contains("01 樂曲 &amp; Été"),
        "detail missing CUE title"
    );
    fs::write(t.dir.join("AI-Info.md"), "# 作品简介\n繁體與简体").unwrap();
    action(&mut t, "sync");
    let second = fetch();
    assert_eq!(second["_revision"], 2);
    assert_eq!(list(&second["documents"]).len(), 2);
    fs::write(&doc, vec![42u8; 5 * 1024 * 1024 + 1]).unwrap();
    action(&mut t, "sync");
    assert_eq!(list(&fetch()["documents"]).len(), 2);
    fs::write(&doc, b"<p>test</p>").unwrap();
    let sql = rusqlite::Connection::open(&db).unwrap();
    let mut m = fetch()["metadata"].clone();
    m["编号"] = json!("902");
    sql.execute(
        "update cratelog_albums set metadata=?, revision=revision+1 where id=?",
        rusqlite::params![m.to_string(), id],
    )
    .unwrap();
    action(&mut t, "sync");
    assert_eq!(read(&meta)["编号"], "902");
    assert_eq!(fetch()["_revision"], 5);
    sql.execute(
        "update cratelog_albums set personal_comment='remote edit', revision=revision+1 where id=?",
        [&id],
    )
    .unwrap();
    assert!(t.run().unwrap_err().to_string().contains("409"));
    assert_eq!(fetch()["personal_comment"], "remote edit");
    assert_eq!(read(&dbpath(&t.dir))["_revision"], 5);
    fs::remove_file(&doc).unwrap();
    action(&mut t, &format!("record:{id}"));
    for i in 0..list(&t.data["diffs"]).len() {
        t.data[format!("take{i}")] = json!(true);
    }
    action(&mut t, "merge");
    sql.execute_batch("CREATE TRIGGER reject_sync BEFORE UPDATE ON cratelog_albums BEGIN SELECT RAISE(ABORT, 'test rejection'); END;").unwrap();
    t.op = "push_merge".into();
    assert!(t.run().is_err());
    assert!(!doc.exists());
    assert_eq!(read(&dbpath(&t.dir))["_revision"], 5);
    sql.execute_batch("DROP TRIGGER reject_sync").unwrap();
    action(&mut t, "push_merge");
    assert_eq!(fs::read(&doc).unwrap(), b"<p>test</p>");
    assert_eq!(read(&dbpath(&t.dir))["personal_comment"], "remote edit");
    assert_eq!(fetch()["_revision"], 7);
    let path = dbpath(&t.dir);
    let mut old = read(&path);
    old["id"] = json!(uuid::Uuid::new_v4().to_string());
    old["_revision"] = json!(50);
    write_json(&path, &old, &stamp(&path)).unwrap();
    action(&mut t, "sync");
    assert_eq!(read(&path)["id"], id);
    assert_eq!(fetch()["_revision"], 8);
}

#[test]
fn discogs_replace_cover_and_booklet() {
    let (_sandbox, t) = task();
    let jpg = |c| {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&image::RgbImage::from_pixel(8, 8, image::Rgb(c)))
            .unwrap();
        bytes
    };
    let first = jpg([20, 10, 20]);
    let second = jpg([255, 120, 25]);
    let cover = t.dir.join("cover.jpg");
    let other = t.dir.join("image_01.jpg");
    let front = t.dir.join("Front.jpg");
    fs::write(&front, &first).unwrap();
    let before = catalog::scan(&t.dir, 1).data;
    let release = json!({"images":[{"uri":"front"},{"uri":"booklet"}]});
    let download =
        |data: &[u8]| organizer::download_pictures(&t, &t.dir, &release, |_| Ok(data)).unwrap();
    assert_eq!(download(&first), json!([]));
    for p in [&cover, &other] {
        assert_eq!(fs::read(p).unwrap(), first);
    }
    assert_eq!(download(&second), json!([]));
    assert_eq!(download(&first[..16]), json!([0, 1]));
    for p in [&cover, &other] {
        assert_eq!(fs::read(p).unwrap(), second);
    }
    assert_eq!(catalog::check_cover(&t.dir, "", front.clone()).0, cover);
    let current = catalog::scan(&t.dir, 2).data;
    assert_eq!(current["cover"], json!(cover));
    assert_eq!(catalog::pictures(&t.dir)[0], cover);
    assert_eq!(before["cover"], json!(front));
    let mut replacement = first.clone();
    replacement.extend_from_slice(&[0; 16]);
    fs::write(&cover, replacement).unwrap();
    let (path, key, folder) =
        catalog::check_cover(&t.dir, &txt(&current["folder_stamp"]), cover.clone());
    assert_eq!(path, cover);
    assert_ne!(current["cover_stamp"], key);
    fs::remove_file(&cover).unwrap();
    assert_eq!(catalog::check_cover(&t.dir, &folder, cover).0, front);
    t.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(organizer::save_picture(&t, &other, &first).is_err());
    assert_eq!(fs::read(other).unwrap(), second);
    assert_eq!(fs::read(front).unwrap(), first);
}

#[test]
fn direct_save_preserves_file_and_detects_changes() {
    use std::io::Read;
    let (_root, t) = task();
    for file in [
        ".cratelog.json",
        "album_info.json",
        "AI-Info.md",
        "cover.jpg",
        "歌曲.flac",
        "window.json.local",
        "config.json",
        "export.xlsx",
    ] {
        let path = t.dir.join(file);
        let mut data = vec![13u8; 300_000];
        data.extend_from_slice("外接硬盘 ★".as_bytes());
        crate::storage::save(&path, &data, "").unwrap();
        let mut handle = fs::File::open(&path).unwrap();
        let old = stamp(&path);
        let new = "音樂".as_bytes();
        crate::storage::save(&path, new, &old).unwrap();
        let mut actual = vec![];
        handle.read_to_end(&mut actual).unwrap();
        assert_eq!(actual, new, "{file} must stay in place");
        assert!(crate::storage::save(&path, &data, &old).is_err());
        assert!(crate::storage::save(&path, &data, "").is_err());
        assert_eq!(fs::read(&path).unwrap(), new);
    }
}
#[test]
fn direct_save_keeps_recovery_on_error() {
    let (_root, t) = task();
    let path = t.dir.join("missing").join("album_info.json");
    let item = crate::storage::Pending::new(path.clone(), String::new()).unwrap();
    let pending = item.temp.clone();
    let recovery = pending.parent().unwrap();
    fs::write(&pending, b"new").unwrap();
    let err = item.commit().unwrap_err().to_string();
    assert!(err.contains(&recovery.display().to_string()));
    assert_eq!(fs::read(&pending).unwrap(), b"new");
    assert_eq!(
        fs::read_to_string(recovery.join("target.txt")).unwrap(),
        path.display().to_string()
    );
    fs::remove_file(&pending).unwrap();
    fs::remove_file(recovery.join("target.txt")).unwrap();
    fs::remove_dir(recovery).unwrap();
}

#[test]
fn rating_reopen_and_clear_on_existing_file() {
    let (_root, mut t) = task();
    let path = dbpath(&t.dir);
    for (rating, note) in [(4.5, "錄音 ★"), (1.5, "短"), (0.0, "")] {
        t.data = action(&mut t, "review")["data"].clone();
        t.data["rating"] = json!(rating);
        t.data["comment"] = json!(note);
        assert_eq!(action(&mut t, "save_review")["review_saved"], true);
        let saved = action(&mut t, "review");
        assert_eq!(num(&saved["data"]["rating"]), rating);
        assert_eq!(saved["data"]["comment"], note);
        assert_eq!(fs::read_dir(&t.dir).unwrap().count(), 1);
        assert!(path.is_file());
    }
}
