use super::*;
use std::collections::{HashMap, HashSet};

// Match exact paths against a fresh, non-recursive scan. Never expand an empty selection.
pub(crate) fn selected_dirs(t: &Task) -> Res<Vec<PathBuf>> {
    let base = PathBuf::from(t.data["_base"].as_str().ok_or("Folder")?);
    let selected: HashSet<_> = list(&t.data["_picked"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let paths: Vec<_> = folders(&base)
        .into_iter()
        .filter(|p| p.to_str().is_some_and(|s| selected.contains(s)))
        .collect();
    if paths.is_empty() {
        return Err(t.l("no_folder_selected").into());
    }
    Ok(paths)
}
pub(super) fn run_batch(t: &Task, base: &Path) -> Res {
    let targets = if t.op == "process" {
        folders(base)
    } else {
        selected_dirs(t)?
    };
    if t.op == "query_selected" {
        let existing: Vec<_> = targets.iter().filter(|p| info(p).exists()).collect();
        if !existing.is_empty() {
            let mut data = t.data.clone();
            data["_versions"] = json!(
                existing
                    .iter()
                    .map(|p| json!([p, stamp(&info(p))]))
                    .collect::<Vec<_>>()
            );
            data["refresh_existing"] = json!(false);
            let mut dialog = sheet(&t.l("discogs_selected"), data);
            text(
                &mut dialog,
                format!(
                    "{} · {} / {}",
                    t.l("completed"),
                    existing.len(),
                    targets.len()
                ),
            );
            input(
                &mut dialog,
                0,
                "bool",
                "refresh_existing",
                &t.l("org_replace"),
            );
            for p in existing {
                text(&mut dialog, name(p))
            }
            dialog["cancel"] = json!(t.l("取消"));
            button(&mut dialog, "process_selected", &t.l("confirm"));
            return show(dialog);
        }
    }
    let token = field(&read(&t.path.with_file_name("config.json"))["discogs_token"]);
    if token.is_empty() || token == "YOUR_DISCOGS_TOKEN_HERE" {
        return Err(t.l("configure_token").into());
    }
    execute(t, base, targets, Duration::from_millis(2050), |p, old| {
        let hits = results(&t.path, &name(p))?;
        if t.cancelled() {
            return Err(t.l("取消").into());
        }
        let Some(id) = hits
            .first()
            .filter(|v| num(&v["_score"]) >= 0.4)
            .and_then(|v| v["id"].as_u64())
        else {
            return Ok(None);
        };
        let skipped = release(t, p, id, old)?;
        let n = list(&skipped).len();
        Ok(Some(if n == 0 {
            id.to_string()
        } else {
            format!("{} · {} {}", id, t.l("skipped"), n)
        }))
    })
}
pub(crate) fn execute(
    t: &Task,
    base: &Path,
    targets: Vec<PathBuf>,
    delay: Duration,
    mut query: impl FnMut(&Path, &str) -> Res<Option<String>>,
) -> Res {
    let replace = t.op == "process_selected" && flag(&t.data["refresh_existing"]);
    let versions: HashMap<_, _> = list(&t.data["_versions"])
        .iter()
        .map(|v| (PathBuf::from(txt(&v[0])), txt(&v[1])))
        .collect();
    let mut log = Vec::new();
    let mut status = HashMap::new();
    let mut pending = vec![];
    let mut skipped = 0;
    for p in targets {
        if info(&p).exists() && !(replace && versions.contains_key(&p)) {
            skipped += 1;
            continue;
        }
        pending.push(p);
    }
    let mut good = 0;
    let mut missed = 0;
    let mut failed = 0;
    let success = t.l("completed");
    let missing = t.l("not_found");
    let error = t.l("search_failed");
    for (i, p) in pending.iter().enumerate() {
        if i > 0 {
            let now = std::time::Instant::now();
            while now.elapsed() < delay && !t.cancelled() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if t.cancelled() {
            break;
        }
        t.report(format!(
            "Discogs · {}/{} · {} · {}",
            i + 1,
            pending.len(),
            t.l("searching"),
            name(p)
        ));
        let old = versions
            .get(p)
            .filter(|_| replace)
            .map(String::as_str)
            .unwrap_or("");
        let result = (|| {
            if !p.is_dir() || p.is_symlink() {
                return Err(t.l("scan_failed").into());
            }
            check(&info(p), old)?;
            query(p, old)
        })();
        let (label, detail) = match result {
            Ok(Some(id)) => {
                good += 1;
                (&success, id)
            }
            Ok(None) => {
                missed += 1;
                (&missing, String::new())
            }
            Err(_) if t.cancelled() => break,
            Err(e) => {
                failed += 1;
                (&error, e.to_string())
            }
        };
        status.insert(p.clone(), label);
        log.push(format!("{} · {}  {}", name(p), label, detail));
    }
    let mut out = table(t, base, &t.dir)?;
    for item in out["sheet"]["items"].as_array_mut().unwrap() {
        if item[1] == "folder" {
            let path = base.join(txt(&item[5]["dir"]));
            if let Some(state) = status.get(&path) {
                item[5]["status"] = json!(state)
            }
        }
    }
    let mut summary = format!(
        "{} {}   {} {}   {} {}   {} {}",
        success,
        good,
        missing,
        missed,
        error,
        failed,
        t.l("skipped"),
        skipped
    );
    if t.cancelled() {
        summary = format!("{} · {summary}", t.l("取消"))
    }
    log.insert(0, summary);
    out["sheet"]["message"] = json!(log.join("\n"));
    out["reload"] = json!(good > 0);
    Ok(out)
}
