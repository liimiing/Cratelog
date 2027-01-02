use crate::{native::*, online};
use reqwest::blocking::Client;
#[path = "discogs_batch.rs"]
pub(crate) mod batch;
pub(crate) use batch::selected_dirs;

fn normalized(s: &str) -> String {
    icu_normalizer::ComposingNormalizer::new_nfkc()
        .normalize(s)
        .chars()
        .filter(|ch| !matches!(*ch, '\u{feff}' | '\u{200b}' | '\u{2060}'))
        .map(|ch| match ch {
            '–' | '—' | '‐' | '‑' | '−' => '-',
            other => other,
        })
        .collect()
}
fn search_terms(q: &str) -> String {
    let q = normalized(q);
    let year = regex::Regex::new(r"\s+-\s*[0-9]{4}\s*-").unwrap();
    let q = year.replace(&q, " ");
    let va = regex::Regex::new(r"(?i)^va(?:\s+|-)[\s-]*").unwrap();
    let clean = va
        .replace(q.trim(), "")
        .replace(['[', ']', '(', ')', '_', '.', '-', '【', '】'], " ");
    let words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        q.trim().into()
    } else {
        words
    }
}
fn track_text(v: &Value) -> String {
    if !v.is_object() {
        return field(v);
    }
    let value = |key: &str, alias: &str| {
        let x = field(&v[key]);
        if x.is_empty() { field(&v[alias]) } else { x }
    };
    [
        value("position", "位置"),
        value("title", "标题"),
        value("duration", "时长"),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("   ")
}
const FIELDS: [&str; 12] = [
    "音乐人",
    "专辑名",
    "出版年份",
    "唱片厂牌",
    "唱片编号",
    "音乐风格",
    "风格标签",
    "备注信息",
    "Discogs ID",
    "国家",
    "曲目表",
    "匹配相似度",
];
fn info(p: &Path) -> PathBuf {
    p.join("album_info.json")
}
pub fn parsed(n: &str) -> Value {
    static DATED: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = DATED.get_or_init(|| {
        regex::Regex::new(r"^(.+?)\s+[-–—－]\s*(\d{4})\s*[-–—－]\s*(.+)$").unwrap()
    });
    if let Some(m) = re.captures(n) {
        return json!({"音乐人":m[1].trim(),"出版年份":m[2].trim(),"专辑名":m[3].trim()});
    }
    static SEP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if let Some(sep) = SEP
        .get_or_init(|| regex::Regex::new(r"\s+(?:--|[-–—－])\s+").unwrap())
        .find(n)
    {
        let (a, b) = (&n[..sep.start()], &n[sep.end()..]);
        json!({"音乐人":a.trim(),"专辑名":b.trim()})
    } else {
        json!({"专辑名":n})
    }
}
pub fn suggested(m: &Value) -> String {
    let mut parts = Vec::new();
    for k in ["音乐人", "出版年份", "专辑名"] {
        let mut clean = String::new();
        for ch in field(&m[k]).trim_matches([' ', '.']).chars() {
            let c = if r#"<>:"/\|?*"#.contains(ch) || ch.is_control() {
                '_'
            } else {
                ch
            };
            if c != '_' || !clean.ends_with('_') {
                clean.push(c)
            }
        }
        if !clean.is_empty() {
            parts.push(clean)
        }
    }
    parts.join(" - ")
}
fn similarity(left: &str, right: &str, artist: bool) -> f64 {
    let norm = |s: &str| {
        let normalized = normalized(s);
        let s = normalized.trim();
        let s = if artist {
            static SUFFIX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            SUFFIX
                .get_or_init(|| regex::Regex::new(r"\s*\([0-9]+\)$").unwrap())
                .replace(s, "")
                .into_owned()
        } else {
            s.to_string()
        };
        let mut v = s
            .to_lowercase()
            .replace('ß', "ss")
            .replace('ς', "σ")
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(500)
            .collect::<String>();
        if v.is_empty() {
            v = s.trim().chars().take(500).collect();
        }
        if artist && matches!(v.as_str(), "va" | "variousartists") {
            v = "various".into()
        }
        v.chars().collect::<Vec<_>>()
    };
    fn matches(a: &[char], b: &[char]) -> usize {
        let mut row = vec![0; b.len() + 1];
        let (mut x, mut y, mut len) = (0, 0, 0);
        for (i, c) in a.iter().enumerate() {
            for j in (0..b.len()).rev() {
                row[j + 1] = if *c == b[j] { 1 + row[j] } else { 0 };
                if row[j + 1] > len || (row[j + 1] == len && i + 1 == x) {
                    x = i + 1;
                    y = j + 1;
                    len = row[j + 1]
                }
            }
        }
        if len == 0 {
            return 0;
        }
        len + matches(&a[..x - len], &b[..y - len]) + matches(&a[x..], &b[y..])
    }
    let a = norm(left);
    let b = norm(right);
    if a == b {
        1.
    } else {
        2. * matches(&a, &b) as f64 / (a.len() + b.len()) as f64
    }
}
fn score(query: &str, m: &Value) -> f64 {
    let a = parsed(&normalized(query));
    let mut total = 45.;
    let mut v = 45. * similarity(&field(&a["专辑名"]), &field(&m["专辑名"]), false);
    if a["音乐人"].is_string() {
        total += 45.;
        v += 45. * similarity(&field(&a["音乐人"]), &field(&m["音乐人"]), true)
    }
    if a["出版年份"].is_string() {
        total += 10.;
        if field(&a["出版年份"]) == normalized(&field(&m["出版年份"])) {
            v += 10.
        }
    }
    v / total
}
fn get(http: &Client, token: &str, path: &str, params: &[(&str, &str)]) -> Res {
    if token.is_empty() {
        return Err("Discogs Token".into());
    }
    let r = http
        .get(format!("https://api.discogs.com/{path}"))
        .query(params)
        .header("Authorization", format!("Discogs token={token}"))
        .send()?
        .error_for_status()?;
    Ok(r.json()?)
}
pub fn results(path: &Path, q: &str) -> Res<Vec<Value>> {
    let token = field(&read(&path.with_file_name("config.json"))["discogs_token"]);
    let clean = search_terms(q);
    let data = get(
        &online::http(30)?,
        &token,
        "database/search",
        &[("q", &clean), ("type", "release"), ("per_page", "100")],
    )?;
    if !data["results"].is_array() {
        return Err("Discogs · results".into());
    }
    let mut hits = Vec::new();
    for v in list(&data["results"]) {
        if v["id"].as_u64().is_none() || field(&v["title"]).is_empty() {
            continue;
        }
        let mut row = v.clone();
        let title = field(&v["title"]);
        let (artist, album) = title.split_once(" - ").unwrap_or(("", &title));
        let mut m = json!({"音乐人":artist,"专辑名":album});
        m["出版年份"] = v["year"].clone();
        row["_score"] = json!(score(q, &m));
        hits.push(row)
    }
    hits.sort_by(|a, b| num(&b["_score"]).total_cmp(&num(&a["_score"])));
    Ok(hits)
}
pub fn details(path: &Path, id: u64) -> Res {
    let token = field(&read(&path.with_file_name("config.json"))["discogs_token"]);
    let r = get(&online::http(16)?, &token, &format!("releases/{id}"), &[])?;
    if r["id"] != id {
        return Err("Discogs ID".into());
    }
    Ok(r)
}
pub fn preview(path: &Path, hit: &Value) -> Res<PathBuf> {
    let id = hit["id"].as_u64().ok_or("Discogs ID")?;
    let cache = path.with_file_name("discogs-cache");
    let dest = cache.join(format!("{id}.jpg"));
    if dest.is_file() {
        return Ok(dest);
    }
    let url = online::safe(
        &["thumb", "cover_image"]
            .iter()
            .map(|k| txt(&hit[*k]))
            .find(|s| !s.is_empty())
            .ok_or("cover")?,
    )?;
    if !url.host_str().is_some_and(|s| s.ends_with(".discogs.com")) {
        return Err("image host".into());
    }
    let mut bytes = Vec::new();
    use std::io::Read;
    online::http(5)?
        .get(url)
        .send()?
        .error_for_status()?
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    let im = image::load_from_memory(&bytes)?
        .thumbnail(240, 240)
        .to_rgb8();
    bytes.clear();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90).encode_image(&im)?;
    fs::create_dir_all(cache)?;
    crate::storage::save(&dest, &bytes, "")?;
    Ok(dest)
}
pub(crate) fn save_picture(t: &Task, dest: &Path, bytes: &[u8]) -> Res<()> {
    // A valid magic number alone does not rule out a truncated download.
    image::load_from_memory(bytes)?;
    if t.cancelled() {
        return Err(t.l("取消").into());
    }
    crate::storage::save(dest, bytes, &stamp(dest))
}
fn release(t: &Task, folder: &Path, id: u64, old: &str) -> Res<Value> {
    let token = field(&read(&t.path.with_file_name("config.json"))["discogs_token"]);
    t.report(format!("Discogs · {} · {}", name(folder), t.l("loading")));
    let http = online::http(40)?;
    let r = get(&http, &token, &format!("releases/{id}"), &[])?;
    if !r["title"].is_string() || r["id"] != id {
        return Err("Discogs release".into());
    }
    let names = |key: &str, part: &str| {
        list(&r[key])
            .iter()
            .map(|v| field(&v[part]))
            .filter(|s| !s.is_empty())
            .take(if key == "labels" && part == "name" {
                2
            } else {
                usize::MAX
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut m = object(&info(folder))?;
    let new = json!({"音乐人":names("artists","name"),"专辑名":r["title"],"出版年份":r["year"],"国家":r["country"],"唱片厂牌":names("labels","name"),"唱片编号":names("labels","catno"),"音乐风格":field(&r["genres"]),"风格标签":field(&r["styles"]),"Discogs ID":id,"曲目表":r["tracklist"],"备注信息":r["notes"],"原始文件夹名":name(folder)});
    m.as_object_mut()
        .unwrap()
        .extend(new.as_object().unwrap().clone());
    m["匹配相似度"] = json!(score(&name(folder), &m));
    if t.cancelled() {
        return Err(t.l("取消").into());
    }
    write_json(&info(folder), &m, old)?;
    download_pictures(t, folder, &r, |img| {
        let url = online::safe(&txt(&img["uri"]))?;
        if !url.host_str().is_some_and(|s| s.ends_with(".discogs.com")) {
            return Err("image host".into());
        }
        let bytes = http.get(url).send()?.error_for_status()?.bytes()?;
        Ok(bytes)
    })
}
pub(crate) fn download_pictures<B: AsRef<[u8]>>(
    t: &Task,
    folder: &Path,
    r: &Value,
    fetch: impl Fn(&Value) -> Res<B>,
) -> Res<Value> {
    let mut skipped = vec![];
    let mut seen = std::collections::HashSet::new();
    for (i, img) in list(&r["images"]).iter().enumerate() {
        if t.cancelled() {
            break;
        }
        if !seen.insert(txt(&img["uri"])) {
            continue;
        }
        let dest = folder.join(if i == 0 {
            "cover.jpg".to_string()
        } else {
            format!("image_{i:02}.jpg")
        });
        t.report(format!(
            "Discogs · {} · {} · {}/{}",
            name(folder),
            name(&dest),
            i + 1,
            list(&r["images"]).len()
        ));
        if fetch(img)
            .and_then(|bytes| save_picture(t, &dest, bytes.as_ref()))
            .is_err()
        {
            skipped.push(i)
        }
    }
    Ok(json!(skipped))
}
fn folders(base: &Path) -> Vec<PathBuf> {
    catalog::list(base)
        .into_iter()
        .filter(|p| p.is_dir() && p.to_str().is_some())
        .collect()
}
fn back(t: &Task, s: &mut Value) {
    if t.data["_base"].is_string() {
        button(s, "org_back", &t.l("organize"))
    }
}
fn table(t: &Task, base: &Path, chosen: &Path) -> Res {
    let files = folders(base);
    let mut s = sheet(
        &t.l("organize"),
        json!({"_base":base,"_dir":chosen,"_files":files}),
    );
    s["organizer"] = json!(true);
    s["wide"] = json!(true);
    s["query"] = json!(t.l("discogs_selected"));
    s["empty"] = json!(t.l("no_folder_selected"));
    s["select_all"] = json!(t.l("org_all"));
    s["clear"] = json!(t.l("org_clear"));
    s["data"]["_picked"] = if t.op != "organize" && t.data["_picked"].is_array() {
        t.data["_picked"].clone()
    } else if t.op != "organize" && files.iter().any(|p| p == chosen) {
        json!([chosen])
    } else {
        json!([])
    };
    s["context_labels"] = json!({});
    for k in [
        "view_details",
        "single_search",
        "manual_input",
        "rename_folder",
        "open_folder",
        "play_folder",
    ] {
        s["context_labels"][k] = json!(t.l(k));
    }
    let pending = t.l("pending");
    let completed = t.l("completed");
    let failed = t.l("scan_failed");
    let controls = [
        "choose_dir",
        "org_player",
        "process",
        "batch_rename",
        "export_excel",
        "org_sync_all",
        "org_play",
        "org_sync",
    ];
    let captions = [
        "select_folder",
        "Cratelog 播放器",
        "org_pending",
        "batch_rename",
        "export_excel",
        "同步全部已扫描专辑",
        "play_folder",
        "同步选中专辑",
    ];
    let buttons = controls
        .iter()
        .zip(captions)
        .map(|(k, l)| json!([k, t.l(l)]))
        .collect::<Vec<_>>();
    push(&mut s, json!([0, "buttons", "", "", buttons]));
    for key in [
        "view_details",
        "single_search",
        "manual_input",
        "rename_folder",
        "open_folder",
    ] {
        button(&mut s, key, &t.l(key))
    }
    push(
        &mut s,
        json!([
            0,
            "columns",
            "",
            "",
            [
                t.l("匹配度"),
                t.l("文件夹"),
                t.l("出版年份"),
                t.l("建议文件夹名"),
                t.l("artist"),
                t.l("album_name"),
                langs()[t.lang()]["status"]
            ]
        ]),
    );
    for (i, p) in files.iter().enumerate() {
        let m = read(&info(p));
        let title = suggested(&m);
        let pct = if m.is_object() {
            format!(
                "{:.0}%",
                100. * m["匹配相似度"]
                    .as_f64()
                    .unwrap_or_else(|| score(&name(p), &m))
            )
        } else {
            "—".into()
        };
        push(
            &mut s,
            json!([
                0,
                "folder",
                format!("org_pick:{i}"),
                format!(
                    "{:03}    {pct:>5}     {}     ·     {}",
                    i + 1,
                    name(p),
                    title
                ),
                p == chosen,{"pct":pct,"dir":name(p),"title":title,"year":field(&m["出版年份"]),"artist":field(&m["音乐人"]),"album":field(&m["专辑名"]),"status":if m.is_object(){&completed}else if info(p).exists(){&failed}else{&pending}}
            ]),
        );
    }
    show(s)
}
pub fn rename_target(dir: &Path, new: &str) -> Res<PathBuf> {
    let n = new.trim();
    if n.is_empty()
        || n.starts_with('.')
        || n.ends_with('.')
        || n.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || n.chars().any(char::is_control)
    {
        return Err("Invalid folder name".into());
    }
    let target = dir.parent().ok_or("Parent")?.join(n);
    if dir == target {
        return Ok(target);
    }
    if target.try_exists()? || target.is_symlink() {
        return Err(format!("{} · already exists", target.display()).into());
    }
    Ok(target)
}
pub fn rename(dir: &Path, new: &str) -> Res<PathBuf> {
    let target = rename_target(dir, new)?;
    if target != dir {
        fs::rename(dir, &target)?;
    }
    Ok(target)
}
fn export(dir: &Path) -> Res<PathBuf> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_freeze_panes(1, 0)?;
    let header = rust_xlsxwriter::Format::new()
        .set_bold()
        .set_background_color(0x283346)
        .set_font_color(0xffb667);
    for (i, k) in FIELDS
        .iter()
        .chain(["文件夹路径", "文件夹名"].iter())
        .enumerate()
    {
        ws.write_string_with_format(0, i as u16, *k, &header)?;
        ws.set_column_width(i as u16, if i < 2 { 36 } else { 20 })?;
    }
    let mut i = 0;
    for p in &folders(dir) {
        let m = read(&info(p));
        if !m.is_object() {
            continue;
        }
        for (j, k) in FIELDS.iter().enumerate() {
            let val = if *k == "曲目表" && m[*k].is_array() {
                list(&m[*k])
                    .iter()
                    .map(track_text)
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                field(&m[*k])
            };
            ws.write_string(
                i as u32 + 1,
                j as u16,
                val.chars().take(32760).collect::<String>(),
            )?;
        }
        ws.write_string(
            i as u32 + 1,
            FIELDS.len() as u16,
            p.to_string_lossy().as_ref(),
        )?;
        ws.write_string(i as u32 + 1, FIELDS.len() as u16 + 1, name(p))?;
        i += 1;
    }
    let dest = dir.join(format!("Cratelog-{}.xlsx", uuid::Uuid::new_v4().simple()));
    crate::storage::save(&dest, &wb.save_to_buffer()?, "")?;
    Ok(dest)
}

pub fn run(t: &Task) -> Res {
    let d = &t.data;
    let dir = &t.dir;
    let op = t.op.as_str();
    let file = info(dir);
    let base = if let Some(b) = d["_base"].as_str() {
        PathBuf::from(b)
    } else if t.root.is_dir() {
        t.root.clone()
    } else {
        dir.clone()
    };
    let mut data =
        json!({"_dir":dir,"_base":d["_base"],"_picked":d["_picked"],"stamp":stamp(&file)});
    match op {
        "organize" | "org_back" => {
            let b = if op == "organize" && d["_dir"].is_string() {
                dir
            } else {
                &base
            };
            table(t, b, dir)
        }
        "org_player" if d["_dir"].is_null() => Ok(json!({"sheet":null,"browse":base})),
        "org_player" => Ok(json!({"sheet":null,"browse":dir})),
        "org_play" => Ok(json!({"browse":dir,"play":true,"sheet":null})),
        "org_sync" | "org_sync_all" => crate::sync::run(t),
        "export_excel" => {
            if !folders(&base).iter().any(|p| read(&info(p)).is_object()) {
                return Err(t.l("no_completed_items").into());
            }
            Ok(json!({"notice":export(&base)?}))
        }
        "view_details" => {
            let m = if file.exists() {
                object(&file)?
            } else {
                album(dir)?["metadata"].clone()
            };
            let mut s = sheet(&t.l(op), data);
            let mut lines = vec![];
            for k in FIELDS {
                let value = if k == "曲目表" && m[k].is_array() {
                    list(&m[k])
                        .iter()
                        .map(track_text)
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    field(&m[k])
                };
                if !value.is_empty() {
                    let line = format!("{}    {value}", t.l(k));
                    text(&mut s, &line);
                    lines.push(line)
                }
            }
            s["copy"] = json!(lines.join("\n"));
            button(&mut s, "copy", &t.l("copy_info"));
            button(&mut s, "manual_input", &t.l("manual_input"));
            button(&mut s, "cover", &t.l("cover"));
            back(t, &mut s);
            show(s)
        }
        "manual_input" => {
            let m = if file.exists() {
                object(&file)?
            } else {
                parsed(&name(dir))
            };
            for k in FIELDS {
                data[k] = if m[k].is_array() && k == "曲目表" {
                    json!(serde_json::to_string_pretty(&m[k])?)
                } else {
                    m[k].clone()
                }
            }
            let mut s = sheet(&t.l(op), data);
            for k in &FIELDS[..11] {
                input(
                    &mut s,
                    0,
                    if matches!(*k, "备注信息" | "曲目表") {
                        "area"
                    } else {
                        "line"
                    },
                    k,
                    &t.l(k),
                )
            }
            button(&mut s, "save_info", &t.l("save"));
            back(t, &mut s);
            show(s)
        }
        "save_info" => {
            let mut m = object(&file)?;
            for k in &FIELDS[..11] {
                let val = if matches!(*k, "备注信息" | "曲目表") && d[*k].is_string() {
                    txt(&d[*k])
                } else {
                    field(&d[*k])
                };
                if k == &"曲目表" && val.trim_start().starts_with('[') {
                    match serde_json::from_str::<Value>(&val) {
                        Ok(arr) if arr.is_array() => m[*k] = arr,
                        Err(e) if m[*k].is_array() => return Err(e.into()),
                        _ => m[*k] = json!(val),
                    }
                } else if val != field(&m[*k]) || (m[*k].is_string() && val != txt(&m[*k])) {
                    m[*k] = json!(val)
                }
            }
            m["匹配相似度"] = json!(score(&name(dir), &m));
            write_json(&file, &m, &txt(&d["stamp"]))?;
            Ok(done(&name(dir)))
        }
        "rename_folder" => {
            let mut n = suggested(&read(&file));
            if n.is_empty() {
                n = name(dir)
            }
            data["new"] = json!(n);
            Ok(
                json!({"popup":"rename","title":t.l(op),"data":data,"current":name(dir),
                "folder":t.l("folder_name"),"suggestion":t.l("suggested_name"),
                "confirm":t.l("confirm"),"cancel":t.l("取消"),"failed":t.l("rename_failed")}),
            )
        }
        "rename_apply" => {
            let dest = rename(dir, &txt(&d["new"]))?;
            Ok(
                json!({"rename_saved":true,"moved":[[dir,dest]],"sheet":null,"reload":true,"notice":t.l("folder_renamed").replace("{name}",&name(&dest))}),
            )
        }
        "single_search" => {
            let mut labels = json!({});
            let language = t.lang();
            for k in [
                "select_album",
                "folder",
                "search_keyword",
                "re_search",
                "searching",
                "found_results",
                "no_results",
                "artist",
                "album_name",
                "year",
                "artist_label",
                "album_name_label",
                "year_label",
                "label_label",
                "catalog_no_label",
                "style_label",
                "tracklist_label",
                "confirm",
                "cancel",
                "manual_input",
                "loading",
                "no_cover",
                "configure_token",
                "search_failed",
                "country_label",
                "discogs_id_label",
            ] {
                labels[k] = json!(
                    langs()[&language][k]
                        .as_str()
                        .or_else(|| langs()["en_US"][k].as_str())
                        .unwrap_or(k)
                );
            }
            Ok(
                json!({"popup":"discogs","tips":t.state["tips"],"data":data,"labels":labels,"path":t.path,"folder":name(dir)}),
            )
        }
        "release_apply" => {
            let skipped = release(
                t,
                dir,
                d["id"].as_u64().ok_or("Discogs ID")?,
                &txt(&d["stamp"]),
            )?;
            Ok(done(&format!(
                "{} · {} {}",
                name(dir),
                t.l("skipped"),
                skipped
            )))
        }
        "batch_rename" => {
            let mut s = sheet(&t.l(op), d.clone());
            let mut moves = vec![];
            for dir in folders(&base) {
                let n = suggested(&read(&info(&dir)));
                if !n.is_empty() && n != name(&dir) {
                    let key = format!("move{}", moves.len());
                    s["data"][&key] = json!(true);
                    input(&mut s, 0, "bool", &key, &format!("{}  →  {n}", name(&dir)));
                    moves.push(json!([dir, n]));
                }
            }
            if moves.is_empty() {
                return Ok(json!({"notice":t.l("no_items_to_process")}));
            }
            s["data"]["moves"] = json!(moves);
            button(&mut s, "rename_many", &t.l("confirm"));
            back(t, &mut s);
            show(s)
        }
        "rename_many" => {
            let mut moved = vec![];
            let mut errors = vec![];
            for (i, pair) in list(&d["moves"]).iter().enumerate() {
                if t.cancelled() {
                    break;
                }
                if flag(&d[format!("move{i}")]) {
                    let from = PathBuf::from(txt(&pair[0]));
                    match rename(&from, &txt(&pair[1])) {
                        Ok(to) => moved.push(json!([from, to])),
                        Err(e) => errors.push(e.to_string()),
                    }
                }
            }
            Ok(
                json!({"reload":true,"moved":moved,"sheet":null,"notice":format!("{} · {}",moved.len(),errors.join(" · "))}),
            )
        }
        "process" | "query_selected" | "process_selected" => batch::run_batch(t, &base),
        _ => Err(format!("Unknown operation · {op}").into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multilingual_matching() {
        for (a, b) in [
            ("Cafe\u{301}", "Café"),
            ("ｶﾞﾗｽ", "ガラス"),
            ("ＡＢＣ", "abc"),
            ("Straße", "STRASSE"),
            ("ΜΈΛΟΣ", "μέλοσ"),
            ("老新闻", "老新闻"),
        ] {
            assert_eq!(similarity(a, b, false), 1., "{a} {b}");
        }
        assert!(similarity("★", "♫", false) < 1.);
        assert_eq!(
            search_terms("ＶＡ　— １９７１ —  Café_【音楽】 & #1 + C%"),
            "Café 音楽 & #1 + C%"
        );
        assert_eq!(search_terms("Vangelis - 1977 - Spiral"), "Vangelis Spiral");
        let txt = track_text(&json!({"位置":"A1","标题":"樂曲 «Été» 🎵","时长":"3:17"}));
        assert_eq!(txt, "A1   樂曲 «Été» 🎵   3:17");
    }
    #[test]
    fn rank() {
        assert_eq!(
            score(
                "Artist - 1971 - Album",
                &json!({"音乐人":"Artist (2)","出版年份":1971,"专辑名":"Album"})
            ),
            1.
        );
        assert!(score("A - B", &json!({"音乐人":"x","专辑名":"y"})) < 0.4);
    }
}
