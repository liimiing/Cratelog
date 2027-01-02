use crate::{native::*, online, organizer, services};
use reqwest::{
    Url,
    blocking::{
        Client, RequestBuilder,
        multipart::{Form, Part},
    },
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io::Read};
const MB: usize = 1024 * 1024;
fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}
fn canonical(v: &Value) -> String {
    match v {
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) => {
            let mut keys = m.keys().collect::<Vec<_>>();
            keys.sort();
            format!(
                "{{{}}}",
                keys.into_iter()
                    .map(|k| format!("{}: {}", json!(k), canonical(&m[k])))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        _ => v.to_string(),
    }
}
fn payload(db: &Value) -> Value {
    let mut p = db.clone();
    p.as_object_mut()
        .unwrap()
        .retain(|k, _| !k.starts_with('_'));
    if let Some(path) = p["local_path"].as_str() {
        p["local_path"] = json!(services::sync_path(path));
    }
    p
}
fn digest(v: &Value) -> String {
    let mut p = payload(v);
    if p["rating"].is_number() && num(&p["rating"]).fract() == 0. {
        p["rating"] = json!(num(&p["rating"]) as i64)
    }
    sha(canonical(&p).as_bytes())
}
#[derive(Debug)]
struct RevisionConflict;
impl std::fmt::Display for RevisionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HTTP 409 · Version conflict")
    }
}
impl std::error::Error for RevisionConflict {}
struct Server {
    api: Url,
    http: Client,
    token: String,
}
impl Server {
    fn new(t: &Task) -> Res<Self> {
        let api = online::safe(&field(&t.config["url"]))?;
        let token = field(&t.config["token"]);
        if token.is_empty() {
            return Err("API Token".into());
        }
        Ok(Self {
            api,
            http: online::http(90)?,
            token,
        })
    }
    fn send(&self, r: RequestBuilder) -> Res {
        let request = r
            .bearer_auth(&self.token)
            .header("X-Cratelog-Token", &self.token)
            .build()?;
        if request
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok()?.parse::<usize>().ok())
            .is_some_and(|n| n > 20_000_000)
        {
            return Err("20 MB".into());
        }
        let resp = self.http.execute(request).map_err(|e| e.without_url())?;
        let status = resp.status();
        let v = resp.json::<Value>().unwrap_or_default();
        if status.as_u16() == 409 && v["code"].is_null() && v["error"] == "Version conflict" {
            return Err(RevisionConflict.into());
        }
        if !status.is_success() || !v.is_object() || v["error"].is_string() {
            return Err(format!(
                "HTTP {status} · {} {}",
                field(&v["code"]),
                field(&v["error"]).replace(&self.token, "***")
            )
            .into());
        }
        Ok(v)
    }
    fn get(&self, k: &str, v: &str) -> Res {
        self.send(self.http.get(self.api.clone()).query(&[(k, v)]))
    }
    fn attachment(&self, rec: &Value, item: &Value, group: &str) -> Res<Vec<u8>> {
        let mut page = self.api.join("cratelog.php")?;
        let hash = txt(&item["sha256"]);
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("SHA-256".into());
        }
        let limit = if group == "images" {
            page.query_pairs_mut().append_pair("image", &hash);
            10 * MB
        } else {
            page.query_pairs_mut()
                .append_pair("album", &field(&rec["id"]))
                .append_pair("document", &hash);
            5 * MB
        };
        let mut bytes = vec![];
        self.http
            .get(page)
            .send()?
            .error_for_status()?
            .take((limit + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit || sha(&bytes) != hash {
            return Err("Attachment SHA-256".into());
        }
        Ok(bytes)
    }
}
fn group(p: &Path) -> Option<&'static str> {
    match ext(p).as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "gif" => Some("images"),
        "md" | "txt" | "doc" | "docx" | "pdf" | "rtf" | "htm" | "html" | "mht" | "mhtml" => {
            Some("documents")
        }
        _ => None,
    }
}
fn snapshot(folder: &Path) -> Res {
    let mut db = album(folder)?;
    db["images"] = json!([]);
    db["documents"] = json!([]);
    let mut files = catalog::list(folder);
    files.sort_by_key(|p| {
        !p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "cover" | "front" | "folder"
            )
        })
    });
    for p in files.into_iter().filter(|p| p.is_file()) {
        if let Some(g) = group(&p) {
            let mut f = fs::File::open(&p)?;
            let mut hash = Sha256::new();
            let mut buf = [0u8; 65536];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            let h = hash
                .finalize()
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect::<String>();
            db[g]
                .as_array_mut()
                .unwrap()
                .push(json!({"filename":name(&p),"sha256":h}));
        }
    }
    Ok(db)
}
fn picture(bytes: Vec<u8>) -> Res<Vec<u8>> {
    if bytes.len() <= 400 * 1024 {
        return Ok(bytes);
    }
    use image::ImageFormat;
    let format = image::guess_format(&bytes)?;
    if format == ImageFormat::Gif && bytes.len() <= 10 * MB {
        return Ok(bytes);
    }
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err("Image > 10 MB".into());
    }
    let im = image::load_from_memory_with_format(&bytes, format)?;
    let mut out = vec![];
    for size in [1600, 1200, 960, 720, 540, 400, 320, 256] {
        out.clear();
        let scaled = im.thumbnail(size.min(im.width()), size.min(im.height()));
        if format == ImageFormat::Jpeg {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
                .encode_image(&scaled.to_rgb8())?;
        } else {
            scaled.write_to(&mut std::io::Cursor::new(&mut out), format)?;
        }
        if out.len() <= 400 * 1024 {
            break;
        }
    }
    Ok(if out.len() < bytes.len() { out } else { bytes })
}
fn validate(wire: &Value) -> Res<()> {
    let tracks = list(&wire["tracks"]);
    if tracks.len() > 5000 {
        return Err("≤ 5000 tracks".into());
    }
    if txt(&wire["personal_comment"]).len() > 40000 {
        return Err("personal_comment > 40000 UTF-8 bytes".into());
    }
    let mut keys = BTreeSet::new();
    for row in tracks {
        let k = txt(&row["filename"]);
        if k.len() > 512
            || k.contains(['\\', ':'])
            || k.bytes().any(|b| b < 32)
            || k.split('/').any(|s| matches!(s, "" | "." | ".."))
            || !keys.insert(k.clone())
        {
            return Err(format!("Track · {k} · {} / 512 UTF-8 bytes", k.len()).into());
        }
        if txt(&row["display_name"]).len() > 1024 {
            return Err(format!("{k} · display_name > 1024 UTF-8 bytes").into());
        }
    }
    for item in list(&wire["documents"]).iter().chain(list(&wire["images"])) {
        let k = txt(&item["filename"]);
        if k.is_empty() || k.len() > 512 || k.contains(['\\', '/']) || k.bytes().any(|b| b < 32) {
            return Err(format!("Attachment · {k}").into());
        }
    }
    Ok(())
}
fn unchanged_except_number(db: &Value, latest: &Value) -> bool {
    if db["id"] != latest["id"] || !latest["metadata"].is_object() || !latest["_revision"].is_u64()
    {
        return false;
    }
    let Some(previous) = db["_synced"].as_str() else {
        return false;
    };
    if digest(latest) == previous {
        return true;
    }
    let mut check = latest.clone();
    if let Some(v) = db["metadata"].get("编号") {
        check["metadata"]["编号"] = v.clone()
    } else {
        check["metadata"].as_object_mut().unwrap().remove("编号");
    }
    digest(&check) == previous
}
type Download = (PathBuf, String, Vec<u8>);
fn upload(
    t: &Task,
    s: &Server,
    folder: &Path,
    merge: Option<(Value, Vec<Download>)>,
) -> Res<String> {
    let dbp = dbpath(folder);
    let info = folder.join("album_info.json");
    let before = stamp(&dbp);
    let imark = stamp(&info);
    let reconcile = merge.is_some();
    let (mut db, downloads) = if let Some(v) = merge {
        v
    } else {
        (snapshot(folder)?, Vec::new())
    };
    let parts = organizer::parsed(&name(folder));
    let matched = parts["音乐人"].is_string() && !reconcile;
    if !db["metadata"].is_object() {
        return Err("album_info.json".into());
    }
    if db["metadata"].get("厂牌编号").is_some() {
        let current = field(&db["metadata"]["唱片编号"]);
        let legacy = field(&db["metadata"]["厂牌编号"]);
        if current.is_empty() && !legacy.is_empty() {
            db["metadata"]["唱片编号"] = db["metadata"]["厂牌编号"].clone()
        }
        if current.is_empty() || legacy.is_empty() || current == legacy {
            db["metadata"].as_object_mut().unwrap().remove("厂牌编号");
        }
    }
    let mut checked = false;
    if matched {
        for k in ["音乐人", "专辑名", "出版年份"] {
            if field(&db["metadata"][k]).is_empty() {
                if !parts[k].is_null() {
                    db["metadata"][k] = parts[k].clone()
                }
            } else if !checked
                && parts[k].is_string()
                && services::text_key(&field(&db["metadata"][k]))
                    != services::text_key(&field(&parts[k]))
            {
                let records = s.get("catalog", "1")?;
                checked = true;
                if !records["catalog"].is_array() {
                    return Err("API catalog".into());
                }
                if services::candidate_exists(&records["catalog"], folder, &db, &parts) {
                    return Err(format!("{} · {}", k, t.l("resolve")).into());
                }
            }
        }
    }
    let required = if reconcile {
        5
    } else if list(&db["tracks"]).iter().any(|r| {
        let k = txt(&r["filename"]);
        k.contains('/') || k.contains("#track=")
    }) {
        4
    } else if matched
        || list(&db["documents"])
            .iter()
            .any(|r| !txt(&r["filename"]).to_ascii_lowercase().ends_with(".md"))
    {
        3
    } else {
        1
    };
    if required > 1 && num(&s.get("capabilities", "1")?["schema_version"]) < required as f64 {
        return Err(format!("API schema ≥ {required}").into());
    }
    if list(&db["images"]).len() > 100 {
        return Err("≤ 100 images".into());
    }
    let mut wire = payload(&db);
    validate(&wire)?;
    let mut items = vec![];
    let mut skipped = vec![];
    let mut total = 0usize;
    let metadata_cost = wire.to_string().len();
    db["_skipped_images"] = json!({});
    db["_skipped_documents"] = json!({});
    db["_image_uploads"] = json!({});
    for g in ["documents", "images"] {
        let mut prepared = vec![];
        let mut trailing = false;
        for f in list(&wire[g]) {
            if t.cancelled() {
                return Err(t.l("cancel").into());
            }
            let filename = txt(&f["filename"]);
            let p = folder.join(&filename);
            // Reconcile retains the chosen website copy. Do not re-encode or replace it.
            if downloads.iter().any(|(path, _, _)| path == &p) {
                continue;
            }
            let bytes =
                if trailing || (g == "documents" && fs::metadata(&p)?.len() > (5 * MB) as u64) {
                    None
                } else {
                    let bytes = fs::read(&p)?;
                    if sha(&bytes) != f["sha256"] {
                        return Err(filename.into());
                    }
                    Some(if g == "images" {
                        picture(bytes)?
                    } else {
                        bytes
                    })
                };
            if bytes.is_none()
                || total + bytes.as_ref().map(Vec::len).unwrap_or(0) + metadata_cost + 65536
                    > 20_000_000
            {
                if g == "documents" && bytes.is_some() {
                    return Err("20 MB".into());
                }
                trailing = g == "images";
                db[format!("_skipped_{g}")][&filename] = f["sha256"].clone();
                skipped.push(filename);
                continue;
            }
            let bytes = bytes.unwrap();
            let hash = sha(&bytes);
            if g == "images" {
                db["_image_uploads"][&filename] = json!({(txt(&f["sha256"])):hash})
            }
            prepared.push(json!({"filename":filename,"sha256":hash}));
            total += bytes.len() + 512;
            items.push((g, filename, bytes));
        }
        wire[g] = Value::Array(prepared);
    }
    if list(&wire["documents"]).len() > 10 {
        return Err("≤ 10 documents".into());
    }
    // PHP replaces attachment lists on an ordinary POST. Preserve existing files when some uploads were skipped.
    let retain = reconcile || !skipped.is_empty();
    if retain && !reconcile && num(&s.get("capabilities", "1")?["schema_version"]) < 5. {
        return Err("API schema ≥ 5".into());
    }
    let post = |revision: u64| -> Res {
        check(&dbp, &before)?;
        check(&info, &imark)?;
        if t.cancelled() {
            return Err(t.l("取消").into());
        }
        for (p, old, _) in &downloads {
            check(p, old)?;
        }
        let album = wire.to_string();
        if album.len() > 2 * MB {
            return Err("album JSON > 2 MiB".into());
        }
        let mut form = Form::new()
            .text("album", album)
            .text("revision", revision.to_string())
            .text("match_folder", if matched { "1" } else { "0" })
            .text("reconcile", if retain { "1" } else { "0" });
        for (g, n, b) in &items {
            form = form.part(
                format!("{g}[]"),
                Part::bytes(b.clone())
                    .file_name(n.clone())
                    .mime_str("application/octet-stream")?,
            )
        }
        let request = s.http.post(s.api.clone()).multipart(form);
        s.send(request)
    };
    let mut revision = db["_revision"].as_u64().ok_or("Local revision")?;
    let res = match post(revision) {
        Err(e) if e.is::<RevisionConflict>() && !reconcile && db["_synced"].is_string() => {
            let latest = s.get("id", &txt(&db["id"]))?["album"].clone();
            if !unchanged_except_number(&db, &latest) {
                return Err(format!("{} · {}", t.l("resolve"), e).into());
            }
            // Only the revision is resubmitted. The server owns and preserves the catalog number.
            revision = latest["_revision"].as_u64().ok_or("API revision")?;
            post(revision)?
        }
        other => other?,
    };
    if num(&res["schema_version"]) < 2. || res["revision"].as_u64().is_none_or(|n| n == 0) {
        return Err("API revision".into());
    }
    let mut saved = res["album"].clone();
    if !saved.is_object() {
        saved = s.get("id", &txt(&db["id"]))?["album"].clone()
    }
    if saved["id"].as_str().is_none_or(str::is_empty)
        // Folder matching can switch to another record with an independent revision history.
        || (saved["id"] == db["id"] && res["revision"].as_u64() <= Some(revision))
        || (saved["id"] != db["id"] && !matched)
        || saved["_revision"] != res["revision"]
        || !saved["metadata"].is_object()
    {
        return Err("API album · id / revision / metadata".into());
    }
    for group in ["documents", "images"] {
        for f in list(&wire[group]) {
            if !list(&saved[group])
                .iter()
                .any(|v| v["filename"] == f["filename"] && v["sha256"] == f["sha256"])
            {
                return Err(format!(
                    "{} · {} · SHA-256 · {}",
                    group,
                    txt(&f["filename"]),
                    t.l("resolve")
                )
                .into());
            }
        }
    }
    let saved = &saved;
    db["_revision"] = res["revision"].clone();
    db["_synced"] = json!(digest(saved));
    for k in ["id", "metadata", "rating", "personal_comment", "tracks"] {
        if !saved[k].is_null() {
            db[k] = saved[k].clone()
        }
    }
    check(&dbp, &before)?;
    check(&info, &imark)?;
    // Commit downloads only after the server has accepted the revision and confirmed every hash.
    for (p, old, b) in &downloads {
        check(p, old)?;
        let g = group(p).ok_or("Attachment")?;
        let filename = name(p);
        let hash = sha(b);
        if !list(&saved[g])
            .iter()
            .any(|f| f["filename"] == filename && f["sha256"] == hash)
        {
            return Err(format!("Attachment SHA-256 · {filename}").into());
        }
        let files = db[g].as_array_mut().ok_or("Attachment list")?;
        files.retain(|f| f["filename"] != filename);
        files.push(json!({"filename":filename,"sha256":hash}));
    }
    for (p, old, b) in downloads {
        crate::storage::save(&p, &b, &old)?;
    }
    write_json(&info, &db["metadata"], &imark)?;
    store_album(folder, &mut db, &before)?;
    let mut notice = name(folder);
    if !list(&wire["documents"]).is_empty() {
        notice.push_str(&format!(
            " · {} {}",
            t.l("服务端已确认附件："),
            list(&wire["documents"])
                .iter()
                .map(|d| txt(&d["filename"]))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(if skipped.is_empty() {
        notice
    } else {
        format!("{} · {} {}", notice, t.l("skipped"), skipped.join(", "))
    })
}

fn candidates(t: &Task, s: &Server) -> Res {
    let rows = s.get("catalog", "1")?;
    let records = &rows["catalog"];
    let best = services::lookup(records, &t.dir);
    let mut sheet = sheet(&t.l("resolve"), json!({"_dir":t.dir,"query":""}));
    if let Some(row) = best {
        text(
            &mut sheet,
            format!("{} — {}", field(&row["artist"]), field(&row["album"])),
        );
        button(
            &mut sheet,
            &format!("record:{}", field(&row["id"])),
            &t.l("查看远端记录"),
        )
    }
    let search = field(&t.data["query"]).to_lowercase();
    sheet["data"]["query"] = json!(search);
    input(&mut sheet, 0, "line", "query", &t.l("single_search"));
    input(&mut sheet, 0, "btn", "resolve", &t.l("re_search"));
    for row in list(records)
        .iter()
        .filter(|v| Some(*v) != best)
        .filter(|v| v.to_string().to_lowercase().contains(&search))
        .take(250)
    {
        let line = format!(
            "{} — {}  ·  {}  {}",
            field(&row["artist"]),
            field(&row["album"]),
            field(&row["year"]),
            field(&row["label"])
        );
        input(
            &mut sheet,
            0,
            "btn",
            &format!("record:{}", field(&row["id"])),
            &line,
        )
    }
    show(sheet)
}
fn compare(t: &Task, s: &Server, id: &str) -> Res {
    let local = snapshot(&t.dir)?;
    let remote = s.get("id", id)?["album"].clone();
    if field(&remote["id"]) != id
        || !remote["metadata"].is_object()
        || remote["_revision"].is_null()
    {
        return Err("Invalid remote revision".into());
    }
    let mut panel = sheet(
        &t.l("resolve"),
        json!({"_dir":t.dir,"remote":remote,"local_id":local["id"],"fingerprint":digest(&local),"stamp":stamp(&dbpath(&t.dir)),"rev":local["_revision"]}),
    );
    let mut diffs = vec![];
    let mut add = |k: &str, fieldname: &str, label: &str, a: &Value, b: &Value| {
        if a == b {
            return;
        }
        let key = format!("take{}", diffs.len());
        let chosen = matches!(a, Value::Null) || *a == "" || *a == json!([]);
        panel["data"][&key] = json!(chosen);
        let short = |v: &Value| {
            if v.is_string() {
                field(v)
            } else {
                v.to_string()
            }
        };
        let cap = format!(
            "{label}   ·   {}   ⇄   {}",
            short(a).chars().take(84).collect::<String>(),
            short(b).chars().take(84).collect::<String>()
        );
        input(&mut panel, 0, "bool", &key, &cap);
        diffs.push(json!([k, fieldname]));
    };
    let keys = local["metadata"]
        .as_object()
        .unwrap()
        .keys()
        .chain(remote["metadata"].as_object().unwrap().keys())
        .collect::<BTreeSet<_>>();
    for k in keys {
        if k != "编号" {
            add(
                "metadata",
                k,
                k,
                &local["metadata"][k],
                &remote["metadata"][k],
            )
        }
    }
    for k in ["rating", "personal_comment"] {
        add(
            "main",
            k,
            &t.l(if k == "rating" {
                "评分"
            } else {
                "个人评论"
            }),
            &local[k],
            &remote[k],
        )
    }
    for a in list(&local["tracks"]) {
        if let Some(b) = list(&remote["tracks"])
            .iter()
            .find(|v| v["filename"] == a["filename"])
        {
            for k in ["highlighted", "selected"] {
                let n = txt(&a["filename"]);
                add(k, &n, &format!("{} · {n}", t.l(k)), &a[k], &b[k])
            }
        }
    }
    for group in ["images", "documents"] {
        for r in list(&remote[group]) {
            let n = txt(&r["filename"]);
            let a = list(&local[group])
                .iter()
                .find(|v| v["filename"] == n)
                .map(|v| &v["sha256"])
                .unwrap_or(&Value::Null);
            add(group, &n, &n, a, &r["sha256"])
        }
    }
    panel["message"] = json!(format!("☐ {}     ☑ {}", t.l("本地"), t.l("远端")));
    panel["data"]["diffs"] = json!(diffs);
    button(&mut panel, "local_all", &t.l("采用本地"));
    button(&mut panel, "remote_all", &t.l("采用远端"));
    button(&mut panel, "merge", &t.l("提交并统一两端"));
    button(&mut panel, "resolve", &t.l("resolve"));
    show(panel)
}
fn merge(t: &Task, s: &Server) -> Res {
    let d = &t.data;
    let dir = &t.dir;
    let remote = &d["remote"];
    check(&dbpath(dir), &txt(&d["stamp"]))?;
    let mut db = snapshot(dir)?;
    if !dbpath(dir).exists() {
        db["id"] = d["local_id"].clone();
    }
    if digest(&db) != d["fingerprint"] || db["_revision"] != d["rev"] {
        return Err("Local revision changed".into());
    }
    let latest = s.get("id", &field(&remote["id"]))?;
    if latest["album"] != *remote {
        return Err("Remote revision changed".into());
    }
    let mut downloads = vec![];
    for (i, x) in list(&d["diffs"]).iter().enumerate() {
        if !flag(&d[format!("take{i}")]) {
            continue;
        }
        let key = txt(&x[1]);
        let topic = txt(&x[0]);
        match topic.as_str() {
            "metadata" => {
                if let Some(v) = remote["metadata"].get(&key) {
                    db["metadata"][&key] = v.clone()
                } else {
                    db["metadata"].as_object_mut().unwrap().remove(&key);
                }
            }
            "main" => db[&key] = remote[&key].clone(),
            "selected" | "highlighted" => {
                let r = list(&remote["tracks"])
                    .iter()
                    .find(|v| v["filename"] == key)
                    .ok_or("Track")?;
                for track in db["tracks"].as_array_mut().unwrap() {
                    if track["filename"] == key {
                        track[&topic] = r[&topic].clone()
                    }
                }
            }
            "images" | "documents" => {
                let p = dir.join(&key);
                if key.starts_with('.')
                    || key.contains(['/', ':', '\\', '*', '?', '"', '|', '<', '>'])
                    || key.chars().any(char::is_control)
                    || group(&p) != Some(&topic)
                    || p.is_symlink()
                {
                    return Err("Invalid attachment".into());
                }
                let r = list(&remote[&topic])
                    .iter()
                    .find(|v| v["filename"] == key)
                    .ok_or("Attachment")?;
                let old = stamp(&p);
                if t.op == "push_merge" {
                    if t.cancelled() {
                        return Err(t.l("取消").into());
                    }
                    downloads.push((p, old, s.attachment(remote, r, &topic)?));
                }
            }
            _ => return Err("Invalid field".into()),
        }
    }
    db["id"] = remote["id"].clone();
    db["_revision"] = remote["_revision"].clone();
    if let Some(v) = remote["metadata"].get("编号") {
        db["metadata"]["编号"] = v.clone()
    }
    let dest = organizer::suggested(&db["metadata"]);
    if t.op == "merge" {
        let mut panel = sheet(&t.l("resolve"), d.clone());
        text(&mut panel, format!("{}   →   {}", dir.display(), dest));
        input(&mut panel, 0, "bool", "rename", &t.l("rename_folder"));
        button(&mut panel, "push_merge", &t.l("确认提交"));
        button(&mut panel, "resolve", &t.l("resolve"));
        return show(panel);
    }
    if t.cancelled() {
        return Err(t.l("cancel").into());
    }
    if flag(&d["rename"]) {
        if field(&db["metadata"]["音乐人"]).is_empty()
            || field(&db["metadata"]["专辑名"]).is_empty()
            || dest.len() > 240
        {
            return Err(t.l("rename_failed").into());
        }
        organizer::rename_target(dir, &dest)?;
    }
    let backup = dir.join(format!(".cratelog-backup-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&backup)?;
    for f in [dbpath(dir), dir.join("album_info.json")] {
        if f.is_file() {
            crate::storage::save(&backup.join(name(&f)), &fs::read(&f)?, "")?;
        }
    }
    for (p, _, _) in &downloads {
        if p.exists() {
            crate::storage::save(&backup.join(name(p)), &fs::read(p)?, "")?;
        }
    }
    if flag(&d["rename"]) {
        db["local_path"] = json!(dir.with_file_name(&dest))
    }
    let result = upload(t, s, dir, Some((db, downloads)))?;
    let mut out = done(&result);
    out["refresh_catalog"] = json!(true);
    if flag(&d["rename"]) {
        let to = organizer::rename(dir, &dest)?;
        out["moved"] = json!([[dir, to]])
    }
    Ok(out)
}
fn collect(p: &Path, dirs: &mut Vec<PathBuf>) {
    let files = catalog::list(p);
    if files.iter().any(|f| {
        name(f) == "album_info.json"
            || matches!(
                ext(f).as_str(),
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
            )
    }) {
        dirs.push(p.to_path_buf())
    }
    for folder in files.iter().filter(|p| p.is_dir()) {
        collect(folder, dirs)
    }
}
pub fn run(t: &Task) -> Res {
    let s = Server::new(t)?;
    match t.op.as_str() {
        "resolve" | "remote" => candidates(t, &s),
        "merge" | "push_merge" => merge(t, &s),
        op if op.starts_with("record:") => compare(t, &s, &op[7..]),
        "batch" | "org_sync_all" | "org_sync" => {
            let mut dirs = vec![];
            if t.op == "batch" {
                collect(&t.root, &mut dirs)
            } else if t.op == "org_sync" {
                dirs = crate::organizer::selected_dirs(t)?;
            } else {
                dirs = catalog::list(Path::new(&txt(&t.data["_base"])))
                    .into_iter()
                    .filter(|p| p.is_dir())
                    .collect()
            }
            let mut log = vec![];
            let count = dirs.len();
            for (i, p) in dirs.into_iter().enumerate() {
                t.report(format!("{}/{} · {}", i + 1, count, name(&p)));
                if t.cancelled() {
                    break;
                }
                match upload(t, &s, &p, None) {
                    Ok(n) => log.push(format!("✓ {n}")),
                    Err(e) => log.push(format!("× {} · {e}", name(&p))),
                }
            }
            if t.cancelled() {
                log.insert(0, t.l("同步已取消"))
            }
            let mut panel = sheet(&t.l("batch"), json!({}));
            text(&mut panel, log.join("\n"));
            Ok(json!({"sheet":panel,"reload":true,"refresh_catalog":true}))
        }
        _ => {
            let name = upload(t, &s, &t.dir, None)?;
            let mut result = done(&name);
            result["refresh_catalog"] = json!(true);
            Ok(result)
        }
    }
}

#[test]
fn retains_picture_format() {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(10, 10)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let mut buf = bytes.into_inner();
    buf.resize(420000, 0);
    let output = picture(buf).unwrap();
    assert_eq!(
        image::guess_format(&output).unwrap(),
        image::ImageFormat::Png
    );
    assert!(
        image::load_from_memory(&output)
            .unwrap()
            .color()
            .has_alpha()
    );
}
