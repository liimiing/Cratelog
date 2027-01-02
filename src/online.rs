use crate::native::*;
use reqwest::{Url, blocking::Client};
pub fn http(timeout: u64) -> Res<Client> {
    Ok(Client::builder()
        .user_agent("Cratelog/1.0")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout))
        .connect_timeout(Duration::from_secs(12))
        .build()?)
}
pub fn safe(url: &str) -> Res<Url> {
    let u = Url::parse(url)?;
    if !u.username().is_empty()
        || u.password().is_some()
        || u.fragment().is_some()
        || !(u.scheme() == "https"
            || (u.scheme() == "http"
                && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
    {
        return Err("HTTPS / localhost".into());
    }
    Ok(u)
}
pub fn base(p: &str) -> String {
    match p {
        "gemini" => "https://generativelanguage.googleapis.com/v1beta",
        "anthropic" => "https://api.anthropic.com/v1",
        _ => "https://api.openai.com/v1",
    }
    .into()
}
pub fn request(t: &Task, c: &Value, query: Option<&str>, system: Option<&str>) -> Res {
    let official = safe(&field(&c["base"]))?.host_str() == Some("api.openai.com");
    request_api(
        t,
        c,
        query,
        system,
        official || c["provider"] == "responses",
    )
}

fn cause(e: &(dyn std::error::Error + 'static), key: &str) -> String {
    let mut chain = vec![e.to_string()];
    let mut source = e.source();
    while let Some(err) = source {
        let msg = err.to_string();
        if !chain.contains(&msg) {
            chain.push(msg)
        }
        source = err.source();
    }
    chain.join(" · ").replace(key, "***")
}

// Keep the completed response as the sole authority for text, search status and citations.
fn read_stream(t: &Task, response: reqwest::blocking::Response) -> Res {
    use std::io::{BufRead, BufReader};
    let mut data = String::new();
    let mut writing = false;
    for line in BufReader::new(response)
        .lines()
        .chain(std::iter::once(Ok(String::new())))
    {
        if t.cancelled() {
            return Err(t.l("取消").into());
        }
        let line = line?;
        if let Some(value) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n')
            }
            data.push_str(value.trim_start());
        }
        if !line.is_empty() || data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            break;
        }
        let mut event: Value = serde_json::from_str(&data)?;
        data.clear();
        match event["type"].as_str().unwrap_or_default() {
            "response.completed" | "response.failed" | "response.incomplete" => {
                return Ok(event["response"].take());
            }
            "error" => {
                return Err(format!(
                    "{} · {} · {}",
                    field(&event["code"]),
                    field(&event["message"]),
                    field(&event["error"]["message"])
                )
                .into());
            }
            "response.web_search_call.searching" => {
                t.report(format!("{} · {}", t.l("ai"), t.l("searching")))
            }
            "response.output_text.delta" if !writing => {
                writing = true;
                t.report(format!("{} · Markdown…", t.l("ai")))
            }
            _ => {}
        }
    }
    Err("SSE · EOF · missing response.completed".into())
}
pub(crate) fn request_api(
    t: &Task,
    c: &Value,
    query: Option<&str>,
    system: Option<&str>,
    responses: bool,
) -> Res {
    let kind = txt(&c["provider"]);
    let key = field(&c["key"]);
    if key.is_empty() {
        return Err("API Key".into());
    }
    let mut u = safe(&field(&c["base"]))?;
    if u.query().is_some() {
        return Err("Base URL".into());
    }
    if u.path().trim_matches('/').is_empty() {
        u.set_path(Url::parse(&base(&kind))?.path())
    }
    let client = http(if system.is_some() && responses {
        900
    } else if system.is_some() {
        300
    } else {
        45
    })?;
    let origin = u.origin().ascii_serialization().replace(&key, "***");
    let send = |path: &str, body: Option<Value>, params: &[(String, String)]| -> Res {
        let stage = if system.is_some() {
            t.l("ai")
        } else {
            t.l("检查 LLM 连接")
        };
        for attempt in 0..3 {
            if t.cancelled() {
                return Err(t.l("取消").into());
            }
            t.report(format!(
                "{stage} · {} · {path} · {}/3",
                name(&t.dir),
                attempt + 1
            ));
            let url = format!("{}{path}", u.as_str().trim_end_matches('/'));
            let r = if let Some(b) = &body {
                client.post(url).json(b)
            } else {
                client.get(url).query(params)
            };
            let r = match kind.as_str() {
                "gemini" => r.header("x-goog-api-key", &key),
                "anthropic" => r
                    .header("x-api-key", &key)
                    .header("anthropic-version", "2023-06-01"),
                _ => r.bearer_auth(&key),
            };
            let started = std::time::Instant::now();
            let response = match r.send() {
                Ok(r) => r,
                Err(e) => {
                    if t.cancelled() {
                        return Err(t.l("取消").into());
                    }
                    let stage_name = if e.is_timeout() {
                        "timeout"
                    } else if e.is_connect() {
                        "connect"
                    } else {
                        "send"
                    };
                    let retry_connect = e.is_connect();
                    let detail = format!(
                        "{stage_name} · {origin} · {path} · {}/3 · {:.1}s · {}",
                        attempt + 1,
                        started.elapsed().as_secs_f32(),
                        cause(&e.without_url(), &key)
                    );
                    // Only retry failures before connecting. Replaying an accepted POST could bill twice.
                    if !retry_connect || attempt == 2 {
                        return Err(detail.into());
                    }
                    t.report(format!("{stage} · {detail} · ↻"));
                    for _ in 0..(10 << attempt) {
                        if t.cancelled() {
                            return Err(t.l("取消").into());
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    continue;
                }
            };
            let code = response.status();
            let delay = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
            let request_id = response
                .headers()
                .get("x-request-id")
                .or_else(|| response.headers().get("request-id"))
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .replace(&key, "***");
            let stream = path == "/responses"
                && response
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));
            let result = if code.is_success() {
                let parsed: Res = if stream {
                    read_stream(t, response)
                } else {
                    response.json::<Value>().map_err(|e| e.without_url().into())
                };
                parsed.map_err(|e| {
                    format!(
                        "{} · {origin} · {path} · {:.1}s · {} · {}",
                        if stream { "SSE" } else { "JSON" },
                        started.elapsed().as_secs_f32(),
                        request_id,
                        cause(e.as_ref(), &key)
                    )
                })?
            } else {
                response.json::<Value>().unwrap_or_default()
            };
            if t.cancelled() {
                return Err(t.l("取消").into());
            }
            if code.is_success() {
                return Ok(result);
            }
            let msg = txt(&result["error"]["message"]).replace(&key, "***");
            let reason = field(&result["error"]["code"]).replace(&key, "***");
            let retry = matches!(code.as_u16(), 500 | 502 | 503 | 504)
                || (code.as_u16() == 429
                    && attempt == 0
                    && delay.is_some()
                    && !msg.to_lowercase().contains("quota")
                    && !reason.contains("quota"));
            let seconds = delay.unwrap_or(1 << attempt).max(1);
            if attempt < 2 && retry && seconds <= 15 {
                t.report(format!(
                    "{stage} · HTTP {} · ↻ {}/3 · {}s",
                    code.as_u16(),
                    attempt + 2,
                    seconds
                ));
                for _ in 0..seconds * 10 {
                    if t.cancelled() {
                        return Err(t.l("取消").into());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
            let mut detail = format!("HTTP {code} · {origin} · {path} · {}/3", attempt + 1);
            if !request_id.is_empty() {
                detail.push_str(&format!(" · Request ID {request_id}"))
            }
            for v in [
                reason,
                field(&result["error"]["status"]).replace(&key, "***"),
                msg,
            ] {
                if !v.is_empty() {
                    detail.push_str(" · ");
                    detail.push_str(&v)
                }
            }
            return Err(detail.into());
        }
        Err("Network".into())
    };
    let gem = kind == "gemini";
    let anthropic = kind == "anthropic";
    let Some(q) = query else {
        let mut names = std::collections::BTreeSet::new();
        let mut page = vec![];
        for _ in 0..100 {
            let r = send("/models", None, &page)?;
            for m in list(&r[if gem { "models" } else { "data" }]) {
                if gem
                    && m["supportedGenerationMethods"].is_array()
                    && !list(&m["supportedGenerationMethods"]).contains(&json!("generateContent"))
                {
                    continue;
                }
                let name = txt(&m[if gem { "name" } else { "id" }]);
                if !name.is_empty() {
                    names.insert(name.trim_start_matches("models/").to_string());
                }
            }
            if gem && r["nextPageToken"].is_string() {
                page = vec![("pageToken".into(), txt(&r["nextPageToken"]))]
            } else if anthropic && flag(&r["has_more"]) {
                page = vec![("after_id".into(), txt(&r["last_id"]))]
            } else {
                break;
            }
        }
        if names.is_empty() {
            return Err("No models returned".into());
        }
        return Ok(Value::Array(
            names.into_iter().map(|s| json!([s, s])).collect(),
        ));
    };
    let model = field(&c["model"]);
    if model.is_empty() {
        return Err("Model".into());
    }
    let mut parts = vec![];
    let mut urls = Vec::new();
    if gem {
        let mut b = json!({"contents":[{"role":"user","parts":[{"text":q}]}]});
        if let Some(s) = system {
            b["systemInstruction"] = json!({"parts":[{"text":s}]});
            b["tools"] = json!([{"google_search":{}}])
        }
        let mut target = Url::parse("https://localhost/models/")?;
        target
            .path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .push(model.trim_start_matches("models/"));
        let r = send(&format!("{}:generateContent", target.path()), Some(b), &[])?;
        let c = &r["candidates"][0];
        if c["finishReason"].is_string() && c["finishReason"] != "STOP" {
            return Err(txt(&c["finishReason"]).into());
        }
        parts.extend_from_slice(list(&c["content"]["parts"]));
        for v in list(&c["groundingMetadata"]["groundingChunks"]) {
            urls.push(txt(&v["web"]["uri"]))
        }
    } else if anthropic {
        let mut b = json!({"model":model,"max_tokens":if system.is_some(){8192}else{128},"messages":[{"role":"user","content":q}]});
        if let Some(s) = system {
            b["system"] = json!(s);
            b["tools"] = json!([{"type":"web_search_20250305","name":"web_search"}])
        }
        let r = send("/messages", Some(b), &[])?;
        if matches!(
            r["stop_reason"].as_str(),
            Some("max_tokens" | "pause_turn" | "refusal")
        ) {
            return Err(txt(&r["stop_reason"]).into());
        }
        parts.extend_from_slice(list(&r["content"]));
    } else if responses {
        let mut body = json!({"model":model,"input":q,"store":false});
        if let Some(prompt) = system {
            body["stream"] = json!(true);
            body["instructions"] = json!(prompt);
            body["tools"] = json!([{"type":"web_search"}]);
            body["tool_choice"] = json!("required");
        }
        let r = send("/responses", Some(body), &[])?;
        if r["status"] != "completed" {
            return Err(format!(
                "Responses API · {} · {} · {}",
                field(&r["status"]),
                field(&r["incomplete_details"]["reason"]),
                field(&r["error"]["message"]).replace(&key, "***")
            )
            .into());
        }
        if system.is_some()
            && !list(&r["output"])
                .iter()
                .any(|m| m["type"] == "web_search_call" && m["status"] == "completed")
        {
            return Err(format!("web_search · {}", t.l("search_failed")).into());
        }
        for m in list(&r["output"]) {
            if m["type"] == "message" {
                parts.extend_from_slice(list(&m["content"]))
            }
        }
    } else {
        let mut msgs = vec![];
        if let Some(s) = system {
            msgs.push(json!({"role":"system","content":s}))
        }
        msgs.push(json!({"role":"user","content":q}));
        let r = send(
            "/chat/completions",
            Some(json!({"model":model,"messages":msgs})),
            &[],
        )?;
        let choice = &r["choices"][0];
        if matches!(
            choice["finish_reason"].as_str(),
            Some("length" | "content_filter")
        ) {
            return Err(txt(&choice["finish_reason"]).into());
        }
        let c = &choice["message"]["content"];
        if c.is_array() {
            parts.extend_from_slice(list(c))
        } else {
            parts.push(json!({"text":c}))
        }
    }
    let mut chunks = vec![];
    for part in parts {
        if !flag(&part["thought"]) && part["text"].is_string() {
            chunks.push(txt(&part["text"]))
        }
        for key in ["annotations", "citations"] {
            for a in list(&part[key]) {
                urls.push(txt(&a["url"]))
            }
        }
    }
    let mut result = chunks.join("\n").trim().to_string();
    if result.starts_with("```") && result.ends_with("```") {
        if let Some((_, inner)) = result.split_once('\n') {
            result = inner.trim_end_matches("```").trim().to_owned()
        }
    }
    if result.is_empty()
        || system.is_some()
            && !result
                .lines()
                .any(|l| l.starts_with("# ") || l.starts_with("## "))
    {
        return Err("Empty or incomplete Markdown".into());
    }
    for link in urls {
        if link.starts_with("https://") && !result.contains(&link) {
            result.push_str(&format!("\n\n- <{link}>"))
        }
    }
    Ok(json!(result))
}
pub fn research(t: &Task) -> Res {
    let a = catalog::scan(&t.dir, 0);
    let p = a.md.unwrap_or_else(|| t.dir.join("AI-Info.md"));
    let old = stamp(&p);
    if !old.is_empty() && t.op == "ai" {
        let mut s = sheet(&t.l("ai"), json!({"_dir":t.dir,"stamp":old}));
        text(&mut s, p.display().to_string());
        button(&mut s, "ai_replace", &t.l("覆盖"));
        return show(s);
    }
    if t.op == "ai_replace" {
        check(&p, &field(&t.data["stamp"]))?
    }
    let prompts: Value = serde_json::from_str(include_str!("../assets/research.json"))?;
    let response = request(
        t,
        &t.config["llm"],
        Some(&a.summary),
        Some(prompts[t.lang()].as_str().ok_or("Language")?),
    )?;
    if t.cancelled() {
        return Err(t.l("cancel").into());
    }
    crate::storage::save(&p, format!("{}\n", txt(&response)).as_bytes(), &old)?;
    Ok(done(&format!("{} · {}", name(&t.dir), name(&p))))
}
