pub(crate) use crate::{
    Path, PathBuf, Value,
    catalog::{self, ext, field, name, read},
    flag, json, num, txt,
};
use crate::{online, organizer, player, services, sync, tags};
pub(crate) use std::{fs, io::Write, time::Duration};
pub type Res<T = Value> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub struct Task {
    pub progress: Option<std::sync::mpsc::Sender<String>>,
    pub op: String,
    pub data: Value,
    pub dir: PathBuf,
    pub root: PathBuf,
    pub config: Value,
    pub path: PathBuf,
    pub labels: Value,
    pub files: Vec<catalog::Track>,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub state: Value,
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn object(path: &Path) -> Res {
    if !path.exists() {
        return Ok(json!({}));
    }
    let v = read(path);
    if !v.is_object() {
        return Err(format!("JSON · {}", path.display()).into());
    }
    Ok(v)
}
pub fn stamp(p: &Path) -> String {
    p.metadata()
        .map(|m| format!("{}:{:?}", m.len(), m.modified()))
        .unwrap_or_default()
}
pub fn check(p: &Path, expected: &str) -> Res<()> {
    if stamp(p) != expected {
        return Err(format!("File changed · {}", p.display()).into());
    }
    Ok(())
}
pub fn atomic(path: &Path, bytes: &[u8], expected: &str) -> Res<()> {
    let tmp = path.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Res<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        check(path, expected)?;
        if expected.is_empty() {
            #[cfg(not(windows))]
            fs::hard_link(&tmp, path)?;
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                let wide = |p: &Path| {
                    p.as_os_str()
                        .encode_wide()
                        .chain(Some(0))
                        .collect::<Vec<u16>>()
                };
                let (from, to) = (wide(&tmp), wide(path));
                // Same directory, no replacement even if another writer won the race.
                if unsafe {
                    windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr())
                } == 0
                {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
        } else {
            fs::rename(&tmp, path)?
        }
        Ok(())
    })();
    let _ = fs::remove_file(tmp);
    result
}
pub fn write_json(p: &Path, v: &Value, expected: &str) -> Res<()> {
    atomic(p, &serde_json::to_vec_pretty(v)?, expected)
}
pub fn dbpath(dir: &Path) -> PathBuf {
    dir.join(".cratelog.json")
}
pub fn album(dir: &Path) -> Res {
    if !dir.is_dir() {
        return Err("Missing folder".into());
    }
    let mut db = object(&dbpath(dir))?;
    if db["id"].is_null() {
        db["id"] = json!(uuid::Uuid::new_v4().to_string())
    }
    for (k, v) in [
        ("_revision", json!(0)),
        ("rating", json!(0)),
        ("personal_comment", json!("")),
        ("metadata", json!({})),
        ("tracks", json!([])),
        ("_track_marks", json!({})),
    ] {
        if db[k].is_null() {
            db[k] = v
        }
    }
    let info = dir.join("album_info.json");
    if info.exists() {
        db["metadata"] = object(&info)?
    }
    db["local_path"] = json!(dir);
    let a = catalog::scan(dir, 0);
    db["tracks"] = Value::Array(
        list(&a.data["tracks"])
            .iter()
            .map(|t| {
                let mut track = json!({"filename":t[0],"highlighted":t[3],"selected":t[4]});
                if let Some((cue, index)) = t[0].as_str().and_then(|key| key.rsplit_once("#track="))
                    && cue.to_ascii_lowercase().ends_with(".cue")
                    && index.parse::<usize>().is_ok()
                {
                    track["display_name"] = json!(format!("{index} {}", txt(&t[5])).trim_end())
                }
                track
            })
            .collect(),
    );
    Ok(db)
}
pub fn store_album(dir: &Path, db: &mut Value, stamp: &str) -> Res<()> {
    for t in list(&db["tracks"]).to_vec() {
        db["_track_marks"][txt(&t["filename"])] =
            json!({"selected":t["selected"],"highlighted":t["highlighted"]})
    }
    write_json(&dbpath(dir), db, stamp)
}
pub fn open_file(p: &Path) -> Res<()> {
    if !p.is_dir() {
        return Err("Folder unavailable".into());
    }
    let exe = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(exe).arg(p).spawn()?;
    Ok(())
}
pub fn done(message: &str) -> Value {
    json!({"sheet":null,"reload":true,"notice":message})
}
pub fn sheet(title: &str, data: Value) -> Value {
    json!({"title":title,"items":[],"buttons":[],"tab":num(&data["_tab"]),"data":data})
}
pub fn push(s: &mut Value, item: Value) {
    s["items"].as_array_mut().unwrap().push(item)
}
pub fn show(s: Value) -> Res {
    Ok(json!({"sheet":s}))
}
pub fn button(s: &mut Value, op: &str, name: &str) {
    let first = list(&s["buttons"]).is_empty();
    s["buttons"]
        .as_array_mut()
        .unwrap()
        .push(json!([op, name, first]))
}
pub fn input(s: &mut Value, tab: usize, kind: &str, key: &str, label: &str) {
    push(s, json!([tab, kind, key, label]))
}
pub fn text(s: &mut Value, v: impl Into<String>) {
    push(s, json!([null, "text", "", v.into()]))
}
pub fn langs() -> &'static Value {
    static L: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    L.get_or_init(|| serde_json::from_str(include_str!("../assets/forms.json")).unwrap())
}
impl Task {
    pub fn lang(&self) -> String {
        static LABELS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let all = LABELS
            .get_or_init(|| serde_json::from_str(include_str!("../assets/labels.json")).unwrap());
        all.as_object()
            .unwrap()
            .iter()
            .find(|(_, v)| **v == self.labels)
            .map(|(k, _)| k.clone())
            .unwrap_or_else(|| "zh_CN".into())
    }
    pub fn l(&self, k: &str) -> String {
        if let Some(s) = self.labels[k].as_str() {
            return s.into();
        }
        let lang = self.lang();
        let m = langs();
        if let Some(v) = m[&lang][k].as_str() {
            return v.into();
        }
        if let Some((key, _)) = m["zh_CN"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, v)| *v == k)
        {
            return m[&lang][key].as_str().unwrap_or(k).into();
        }
        k.into()
    }
    pub fn report(&self, message: impl Into<String>) {
        if let Some(tx) = &self.progress {
            let _ = tx.send(message.into());
        }
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn run(&self) -> Res {
        let op = self.op.as_str();
        let d = &self.data;
        let dir = &self.dir;
        match op {
            k if k.starts_with("record:") => sync::run(self),
            "settings" | "save_settings" | "llm_check" | "last_auth" | "last_finish"
            | "last_disconnect" => self.settings(),
            "review" => {
                let path = dbpath(dir);
                let db = object(&path)?;
                Ok(json!({"popup":"review",
                    "data":{"_dir":dir,"_stamp":stamp(&path),"rating":num(&db["rating"]),"comment":db["personal_comment"]},
                    "title":self.l("Cratelog · 评价"),
                    "hint":self.l("专辑评分 · 点击星星左半或右半，支持半星"),
                    "unrated":self.l("未评分"),"comment":self.l("个人评论"),
                    "save":self.l("save"),"cancel":self.l("取消"),"clear":self.l("清除评分"),
                    "too_long":self.l("个人评论最多 10000 字。")
                }))
            }
            "save_review" | "highlighted" | "selected" => {
                let path = dbpath(dir);
                let old = stamp(&path);
                let mut db = album(dir)?;
                if op == "save_review" {
                    check(&path, &txt(&d["_stamp"]))?;
                    let rating = field(&d["rating"]).parse::<f64>()?;
                    if !(0. ..=5.).contains(&rating) || rating * 2. != (rating * 2.).round() {
                        return Err("Rating".into());
                    }
                    if txt(&d["comment"]).chars().count() > 10000 {
                        return Err(self.l("个人评论最多 10000 字。").into());
                    }
                    db["rating"] = json!(rating);
                    db["personal_comment"] = d["comment"].clone();
                } else {
                    for t in db["tracks"].as_array_mut().unwrap() {
                        if self.files.iter().any(|f| f.key == t["filename"]) {
                            t[op] = json!(!flag(&t[op]))
                        }
                    }
                }
                store_album(dir, &mut db, &old)?;
                if op == "save_review" {
                    return Ok(
                        json!({"review_saved":true,"reload":true,"notice":self.l("评价已保存本地；点击同步当前专辑上传")}),
                    );
                }
                Ok(done(&self.l("loaded")))
            }
            "open_folder" => {
                open_file(dir)?;
                Ok(json!({}))
            }
            "search" => {
                let mut u = reqwest::Url::parse("https://search.douban.com/music/subject_search")?;
                let a = catalog::scan(dir, 0);
                u.query_pairs_mut()
                    .append_pair("search_text", &txt(&a.data["title"]).replace(" — ", " "));
                Ok(json!({"web":u.as_str()}))
            }
            "site" => Ok(json!({"web":"https://like-mix.com"})),
            "status" | "about" => {
                let mut s = sheet(&self.l(op), json!({}));
                if op == "status" {
                    s["copy"] = self.state["status"].clone();
                    button(&mut s, "copy", &self.l("copy_info"));
                    for k in ["status", "now", "details", "audio", "subtitle"] {
                        text(&mut s, field(&self.state[k]))
                    }
                } else {
                    s["about"] = json!(true);
                    s["description"] = json!(format!(
                        "{} HITLIKE",
                        self.l("音乐收藏 · 整理 · 聆听\n\n开发者：")
                    ));
                    s["copyright"] = json!(self.l("© 2026 HITLIKE. All rights reserved."));
                    button(&mut s, "site", "like-mix.com ↗");
                }
                show(s)
            }
            "cover" => {
                let files = catalog::pictures(dir);
                if files.is_empty() {
                    return Err(self.l("cover").into());
                }
                Ok(json!({"popup":"photo","files":files}))
            }
            "document" | "reader" => {
                let p = catalog::scan(dir, 0).md.ok_or("AI-Info.md")?;
                let md = catalog::text(&fs::read(&p)?);
                let mut s = sheet(&self.l("reader"), json!({"_dir":dir}));
                let re = regex::Regex::new(r"!\[[^\]]*\]\(([^)]+)\)")?;
                let mut start = 0;
                for cap in re.captures_iter(&md) {
                    let m = cap.get(0).unwrap();
                    let file = dir.join(&cap[1]);
                    if file.is_file() && file.canonicalize()?.starts_with(dir.canonicalize()?) {
                        push(
                            &mut s,
                            json!([0, "md", "", crate::math::render(&md[start..m.start()])]),
                        );
                        push(&mut s, json!([0, "picture", "", file]));
                        start = m.end();
                    }
                }
                push(
                    &mut s,
                    json!([0, "md", "", crate::math::render(&md[start..])]),
                );
                push(&mut s, json!([1, "text", "", md]));

                Ok(
                    json!({"popup":"markdown","title":format!("{} · {}",name(&p),name(dir)),"items":s["items"],"source":md,"raw":self.l("original"),"copy":self.l("复制全文"),"close":self.l("close")}),
                )
            }
            "tags" | "save_tags" => tags::run(self),
            "ai" | "ai_replace" => online::research(self),
            "sync" | "batch" | "resolve" | "remote" | "merge" | "push_merge" => sync::run(self),
            _ => organizer::run(self),
        }
    }

    fn settings(&self) -> Res {
        let c = &self.config;
        let mut d = self.data.clone();
        let mut note = String::new();
        let mut web = Value::Null;
        if self.op == "settings" {
            for k in ["url", "token", "mpv", "disable_tooltips", "language"] {
                d[k] = c[k].clone()
            }
            if txt(&d["language"]).is_empty() {
                d["language"] = json!("auto")
            }
            for k in ["size", "font", "bold", "color"] {
                d[k] = self.state["style"][k].clone()
            }
            d["size"] = json!(d["size"].as_f64().unwrap_or(55.) as i32);
            if txt(&d["color"]).is_empty() {
                d["color"] = json!("#FFFFFF")
            }
            for k in ["provider", "key", "base", "model"] {
                d[k] = c["llm"][k].clone()
            }
            if txt(&d["provider"]).is_empty() {
                d["provider"] = json!("openai")
            }
            if txt(&d["base"]).is_empty() {
                d["base"] = json!(online::base(&txt(&d["provider"])))
            }
            let l = &c["lastfm"];
            d["lf_key"] = l["key"].clone();
            d["lf_secret"] = json!(services::secret(&txt(&l["secret"])).unwrap_or_default());
            for k in ["session", "username", "enabled"] {
                d[k] = l[k].clone()
            }
            d["_lfkey"] = d["lf_key"].clone();
            d["_lfsecret"] = d["lf_secret"].clone();
            d["discogs_token"] =
                read(&self.path.with_file_name("config.json"))["discogs_token"].clone();
        }
        if d["_lfkey"] != d["lf_key"]
            || d["_lfsecret"] != d["lf_secret"]
            || self.op == "last_disconnect"
        {
            d["username"] = Value::Null;
            d["session"] = Value::Null;
            d["enabled"] = json!(false);
            d["_lfkey"] = d["lf_key"].clone();
            d["_lfsecret"] = d["lf_secret"].clone();
            d["_auth"] = Value::Null;
        }
        let llm = json!({"key":field(&d["key"]),"base":field(&d["base"]),"provider":d["provider"],"model":field(&d["model"])});
        let mut lf = json!({"enabled":flag(&d["enabled"]),"secret":field(&d["lf_secret"]),"key":field(&d["lf_key"]),"username":d["username"],"session":d["session"]});
        match self.op.as_str() {
            "save_settings" => {
                let size = field(&d["size"]).parse::<u32>()?;
                let col = field(&d["color"]);
                let color = col.trim_start_matches('#');
                if !(8..=300).contains(&size)
                    || color.len() != 6
                    || !color.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err("8–300 · #RRGGBB".into());
                }
                if flag(&lf["enabled"]) && field(&lf["session"]).is_empty() {
                    return Err(self.l("请先完成浏览器授权").into());
                }
                if !field(&d["url"]).is_empty() {
                    online::safe(&field(&d["url"]))?;
                }
                if !field(&llm["base"]).is_empty() {
                    online::safe(&field(&llm["base"]))?;
                }
                lf["secret"] = json!(protect(&txt(&lf["secret"]))?);
                let style = json!({"font":d["font"],"size":size,"color":format!("#{color}"),"bold":flag(&d["bold"])});
                let patch = json!({"language":d["language"],"mpv":d["mpv"],"url":d["url"],"token":d["token"],"disable_tooltips":flag(&d["disable_tooltips"]),"subtitle":style,"llm":llm,"lastfm":lf});
                player::save_config(
                    &self.path.with_file_name("config.json"),
                    json!({"language":d["language"],"discogs_token":d["discogs_token"]}),
                )?;
                player::save_config(&self.path, patch)?;
                return Ok(
                    json!({"sheet":null,"settings":true,"notice":self.l("语言设置将在重启后应用")}),
                );
            }
            "llm_check" => {
                let model = field(&llm["model"]);
                let result = online::request(
                    self,
                    &llm,
                    if model.is_empty() {
                        None
                    } else {
                        Some("hello")
                    },
                    None,
                )?;
                if result.is_array() {
                    d["_models"] = result;
                    note = self.l("已获取模型，请选择")
                } else {
                    note = format!(
                        "{} · {}",
                        self.l("模型已应答"),
                        txt(&result).chars().take(150).collect::<String>()
                    )
                }
            }
            "last_auth" | "last_finish" => {
                let init = self.op == "last_auth";
                lf["session"] = Value::Null;
                if field(&lf["key"]).is_empty() || field(&lf["secret"]).is_empty() {
                    return Err("Last.fm API Key / Shared Secret".into());
                }
                let data = services::call(
                    &online::http(20)?,
                    &lf,
                    if init {
                        "auth.getToken"
                    } else {
                        "auth.getSession"
                    },
                    &if init {
                        json!({})
                    } else {
                        json!({"token":d["_auth"]})
                    },
                )
                .ok_or("Last.fm")?;
                if data["error"].is_number() {
                    return Err(txt(&data["message"]).into());
                }
                if init {
                    d["_auth"] = data["token"].clone();
                    let mut u = reqwest::Url::parse("https://www.last.fm/api/auth/")?;
                    u.query_pairs_mut()
                        .append_pair("api_key", &field(&lf["key"]))
                        .append_pair("token", &field(&d["_auth"]));
                    web = json!(u.as_str())
                } else {
                    d["session"] = json!(protect(
                        data["session"]["key"].as_str().ok_or("Last.fm session")?
                    )?);
                    d["username"] = data["session"]["name"].clone();
                    d["enabled"] = json!(true);
                }
            }
            _ => (),
        }
        let mut s = sheet(&self.l("settings"), d.clone());
        s["settings"] = json!(true);
        s["cancel"] = json!(self.l("取消"));
        s["message"] = json!(note);
        s["tabs"] = json!([self.l("常规"), self.l("字幕"), "LLM", "Last.fm"]);
        let langs = [
            ("auto", "Auto"),
            ("zh_CN", "简体中文"),
            ("zh_TW", "繁體中文"),
            ("en_US", "English"),
            ("ja_JP", "日本語"),
            ("ko_KR", "한국어"),
            ("fr_FR", "Français"),
            ("de_DE", "Deutsch"),
            ("es_ES", "Español"),
            ("pt_BR", "Português"),
            ("ru_RU", "Русский"),
            ("hi_IN", "हिन्दी"),
            ("ar_SA", "العربية"),
        ];
        s["choices"] = json!({"color":[["#FFFFFF","#FFFFFF"],["#FFE599","#FFE599"],["#FFD369","#FFD369"],["#89CFF0","#89CFF0"],["#B4FFCB","#B4FFCB"],["#FFC8DD","#FFC8DD"],["#F09E53","#F09E53"]],"language":langs,"provider":[["openai",self.l("OpenAI 兼容")],["responses","OpenAI Responses"],["anthropic",self.l("Anthropic 消息")],["gemini",self.l("Gemini 原生")]],"model":d["_models"]});
        for (tab, kind, key, label) in [
            (0, "choice", "language", "界面语言"),
            (0, "text", "", "语言设置将在重启后应用"),
            (0, "bool", "disable_tooltips", "关闭控件气泡帮助提醒"),
            (0, "line", "url", "同步 API（HTTPS）"),
            (0, "secret", "token", "同步令牌（保存后长期有效）"),
            (0, "secret", "discogs_token", "Discogs Token"),
            (0, "line", "mpv", "mpv 路径（可留空自动检测）"),
            (0, "btn", "choose_file", "选择文件"),
            (1, "combo", "font", "字体"),
            (1, "line", "size", "字号"),
            (1, "combo", "color", "选择颜色"),
            (1, "bool", "bold", "字幕加粗"),
            (2, "choice", "provider", "LLM 提供商"),
            (2, "secret", "key", "API Key"),
            (2, "line", "base", "Base URL"),
            (2, "combo", "model", "模型"),
            (2, "btn", "llm_check", "检查 LLM 连接"),
            (
                2,
                "text",
                "",
                "模型留空时查询列表，选定后发送 hello。联网搜索取决于服务和模型。",
            ),
            (3, "bool", "enabled", "启用 Last.fm"),
            (3, "line", "lf_key", "API Key"),
            (3, "secret", "lf_secret", "Shared Secret"),
            (3, "btn", "last_auth", "浏览器授权"),
            (3, "btn", "last_finish", "完成授权并启用"),
            (3, "btn", "last_disconnect", "断开"),
        ] {
            input(&mut s, tab, kind, key, &self.l(label))
        }
        input(&mut s, 3, "text", "", &field(&d["username"]));
        button(&mut s, "save_settings", &self.l("save"));
        Ok(json!({"sheet":s,"web":web}))
    }
}
fn protect(value: &str) -> Res<String> {
    #[cfg(not(windows))]
    {
        return Ok(value.to_string());
    }
    #[cfg(windows)]
    {
        if value.is_empty() {
            return Ok(String::new());
        }
        use base64::Engine;
        use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
        let input = CRYPT_INTEGER_BLOB {
            cbData: value.len() as _,
            pbData: value.as_ptr().cast_mut(),
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe {
            if CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                &mut out,
            ) == 0
            {
                return Err("Last.fm DPAPI".into());
            }
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            LocalFree(out.pbData.cast());
            Ok(format!("dpapi:{encoded}"))
        }
    }
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod native_tests;
