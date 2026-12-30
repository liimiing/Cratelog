use crate::native::*;
use lofty::{
    config::WriteOptions,
    file::TaggedFileExt,
    tag::{ItemKey, Tag, TagExt},
};
const KEYS: [(&str, &str, ItemKey); 10] = [
    ("title", "曲名", ItemKey::TrackTitle),
    ("artist", "艺术家", ItemKey::TrackArtist),
    ("album", "专辑", ItemKey::AlbumTitle),
    ("albumartist", "专辑艺术家", ItemKey::AlbumArtist),
    ("date", "发行年份 / 日期", ItemKey::RecordingDate),
    ("tracknumber", "音轨编号", ItemKey::TrackNumber),
    ("discnumber", "碟号", ItemKey::DiscNumber),
    ("genre", "流派", ItemKey::Genre),
    ("composer", "作曲者", ItemKey::Composer),
    ("comment", "备注", ItemKey::Comment),
];
fn ffkey(k: &str) -> &str {
    match k {
        "albumartist" => "album_artist",
        "tracknumber" => "track",
        "discnumber" => "disc",
        _ => k,
    }
}
fn ff() -> std::process::Command {
    let p = crate::media_tool("ffmpeg");
    let mut c = crate::cmd(p);
    c.args(["-nostdin", "-v", "error", "-protocol_whitelist", "file"]);
    c
}
pub fn values(p: &Path) -> Res {
    let mut v = json!({});
    if ext(p) == "wma" {
        let out = ff()
            .arg("-i")
            .arg(p)
            .args(["-f", "ffmetadata", "pipe:1"])
            .output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let key = key.to_lowercase();
            for (k, _, _) in KEYS {
                if key == ffkey(k)
                    || key == k
                    || matches!(
                        (k, key.as_str()),
                        ("comment", "description")
                            | ("artist", "author")
                            | ("date", "year")
                            | ("discnumber", "wm/partofset")
                    )
                {
                    v[k] = json!(
                        val.replace("\\=", "=")
                            .replace("\\;", ";")
                            .replace("\\#", "#")
                            .replace("\\\\", "\\")
                    )
                }
            }
        }
    } else {
        let a = catalog::read_audio(p, false)?;
        for (k, _, key) in KEYS {
            let text = a
                .primary_tag()
                .and_then(|s| s.get_string(&key))
                .or_else(|| a.tags().iter().find_map(|s| s.get_string(&key)))
                .unwrap_or("");
            v[k] = json!(catalog::repair(text));
        }
    }
    Ok(v)
}
fn cue_text(path: &Path, no: usize, patch: &Value) -> Res<()> {
    let raw = fs::read(path)?;
    let text = catalog::text(&raw);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines = text.lines().map(str::to_string).collect::<Vec<_>>();
    let idx = |l: &String| {
        let mut it = l.split_whitespace();
        if it.next()?.eq_ignore_ascii_case("TRACK") {
            it.next()?.parse::<usize>().ok()
        } else {
            None
        }
    };
    let first = lines
        .iter()
        .position(|l| idx(l) == Some(no))
        .ok_or("CUE TRACK")?;
    for (k, label) in [("title", "TITLE"), ("artist", "PERFORMER")] {
        let Some(v) = patch[k].as_str() else { continue };
        if v.contains(['\r', '\n', '"']) {
            return Err("CUE · invalid quote or line break".into());
        }
        let row = format!("    {label} \"{v}\"");
        let old = lines
            .iter()
            .enumerate()
            .skip(first + 1)
            .take_while(|(_, l)| idx(l).is_none())
            .find(|(_, l)| {
                l.split_whitespace()
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case(label))
            })
            .map(|(i, _)| i);
        if let Some(i) = old {
            lines[i] = row
        } else {
            lines.insert(first + 1, row)
        }
    }
    let mut out = lines.join(newline);
    if text.ends_with('\n') {
        out.push_str(newline)
    }
    let bytes = if raw.starts_with(&[255, 254]) || raw.starts_with(&[254, 255]) {
        let le = raw[0] == 255;
        let mut b = raw[..2].to_vec();
        b.extend(
            out.encode_utf16()
                .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() }),
        );
        b
    } else if std::str::from_utf8(&raw).is_ok() {
        if raw.starts_with(&[239, 187, 191]) {
            out.insert(0, '\u{feff}')
        }
        out.into_bytes()
    } else {
        let enc = if encoding_rs::GBK.decode(&raw).2 {
            encoding_rs::WINDOWS_1252
        } else {
            encoding_rs::GBK
        };
        let (b, _, bad) = enc.encode(&out);
        if bad {
            return Err("CUE encoding".into());
        }
        b.into_owned()
    };
    fs::write(path, bytes)?;
    Ok(())
}
fn write_one(source: &Path, tmp: &Path, changes: &Value, cue: Option<usize>) -> Res<()> {
    if let Some(n) = cue {
        fs::copy(source, tmp)?;
        cue_text(tmp, n, changes)?;
        return Ok(());
    }
    if ext(source) == "wma" {
        let mut cmd = ff();
        cmd.arg("-i").arg(source).args([
            "-map",
            "0",
            "-c",
            "copy",
            "-map_metadata",
            "0",
            "-map_chapters",
            "0",
        ]);
        for (k, v) in changes.as_object().unwrap() {
            cmd.arg("-metadata").arg(format!("{}={}", ffkey(k), txt(v)));
        }
        let res = cmd.arg("-n").arg(tmp).output()?;
        if !res.status.success() {
            return Err(String::from_utf8_lossy(&res.stderr).into_owned().into());
        }
    } else {
        fs::copy(source, tmp)?;
        let mut file = catalog::read_audio(tmp, true)?;
        let ty = file.primary_tag_type();
        if file.primary_tag().is_none() {
            file.insert_tag(Tag::new(ty));
        }
        let tag = file.primary_tag_mut().ok_or("Tag format")?;
        for (k, _, key) in KEYS {
            let Some(value) = changes[k].as_str() else {
                continue;
            };
            tag.remove_key(&key);
            if !value.is_empty() && !tag.insert_text(key, value.into()) {
                return Err(format!("{} · {k}", name(source)).into());
            }
        }
        tag.save_to_path(tmp, WriteOptions::default())?;
    }
    let reread = values(tmp)?;
    for (k, v) in changes.as_object().unwrap() {
        if field(&reread[k]) != field(v) {
            return Err(format!("{} · {k} · verification failed", name(source)).into());
        }
    }
    Ok(())
}
struct Pending {
    file: PathBuf,
    temp: PathBuf,
    original: String,
}
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temp);
    }
}
pub fn run(t: &Task) -> Res {
    let dir = &t.dir;
    if t.op == "tags" {
        let batch = t.files.len() > 1;
        let first = t.files.first().ok_or("No track selected")?;
        let mut records = vec![];
        let mut common = Value::Null;
        for f in &t.files {
            let (p, part) = if let Some((cue, n)) = f.key.rsplit_once("#track=") {
                if batch {
                    return Err(t
                        .l("批量标签编辑仅支持独立音频文件，请取消选择 CUE 曲目后重试。")
                        .into());
                }
                (dir.join(cue), Some(n.parse::<usize>()?))
            } else {
                (f.audio.clone(), None)
            };
            let old = stamp(&p);
            let v = if part.is_some() {
                json!({"title":f.title,"artist":f.artist})
            } else {
                values(&p).map_err(|e| format!("{} · {e}", name(&p)))?
            };
            if common.is_null() {
                common = v.clone()
            } else {
                for (k, _, _) in KEYS {
                    if common[k] != v[k] {
                        common[k] = json!("")
                    }
                }
            }
            records.push(json!({"file":p,"stamp":old,"values":v,"cue":part}))
        }
        let mut data = common.clone();
        data["_dir"] = json!(dir);
        data["_records"] = json!(records);
        let mut s = sheet(
            &if batch {
                format!("{}  × {}", t.l("all"), t.files.len())
            } else {
                format!("{} · {}", t.l("tags"), first.key)
            },
            data,
        );
        for (k, caption, _) in KEYS {
            if batch && matches!(k, "title" | "tracknumber")
                || records[0]["cue"].is_number() && !matches!(k, "title" | "artist")
            {
                continue;
            }
            if batch {
                input(&mut s, 0, "bool", &format!("use_{k}"), &t.l(caption))
            }
            input(
                &mut s,
                0,
                if k == "comment" { "area" } else { "line" },
                k,
                &t.l(caption),
            )
        }
        button(&mut s, "save_tags", &t.l("save"));
        return show(s);
    }
    let records = list(&t.data["_records"]);
    let mut pending = vec![];
    for rec in records {
        let file = PathBuf::from(txt(&rec["file"]));
        let old = txt(&rec["stamp"]);
        check(&file, &old)?;
        let mut changes = json!({});
        for (k, _, _) in KEYS {
            if records.len() > 1
                && (!flag(&t.data[format!("use_{k}")]) || matches!(k, "title" | "tracknumber"))
            {
                continue;
            }
            if t.data[k].is_string() && field(&t.data[k]) != field(&rec["values"][k]) {
                changes[k] = t.data[k].clone()
            }
        }
        if changes == json!({}) {
            continue;
        }
        let temp = file.with_file_name(format!(".{}.{}", uuid::Uuid::new_v4(), ext(&file)));
        let item = Pending {
            file,
            temp,
            original: old,
        };
        write_one(
            &item.file,
            &item.temp,
            &changes,
            rec["cue"].as_u64().map(|n| n as usize),
        )?;
        pending.push(item)
    }
    if t.cancelled() {
        return Err(t.l("cancel").into());
    }
    for item in &pending {
        check(&item.file, &item.original)?;
    }
    for item in &pending {
        check(&item.file, &item.original)?;
        fs::rename(&item.temp, &item.file)?;
    }
    Ok(done(&format!("{} · {}", t.l("tags"), pending.len())))
}
