use crate::{router, Shared};
use axum::{
    body::Body,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub struct GatewayHandle {
    pub port: u16,
    pub stop: Option<tokio::sync::oneshot::Sender<()>>,
}

fn json_err(code: StatusCode, msg: impl Into<String>) -> Response {
    (
        code,
        Json(json!({ "error": { "message": msg.into(), "type": "modeldeck_error" } })),
    )
        .into_response()
}

async fn ollama_models(sh: &Shared) -> Vec<Value> {
    let base = sh.settings.lock().ollama_url.trim_end_matches('/').to_string();
    let mut out = Vec::new();
    if let Ok(r) = sh
        .http
        .get(format!("{base}/api/tags"))
        .timeout(Duration::from_millis(1200))
        .send()
        .await
    {
        if let Ok(v) = r.json::<Value>().await {
            if let Some(arr) = v.get("models").and_then(|m| m.as_array()) {
                for m in arr {
                    if let Some(n) = m.get("name").and_then(|x| x.as_str()) {
                        out.push(json!({ "name": n, "size": m.get("size").cloned().unwrap_or_default() }));
                    }
                }
            }
        }
    }
    out
}

async fn list_models(State(sh): State<Shared>) -> Response {
    let mut data = Vec::new();
    if router::is_running(&sh) {
        if let Ok(list) = router::models(&sh).await {
            for m in list {
                data.push(json!({
                    "id": m.display, "object": "model", "owned_by": "llama.cpp",
                    "ready": m.status == "loaded", "status": m.status,
                    "ctx": m.ctx, "quant": m.quant, "size_mb": m.size_mb
                }));
                if m.display != m.id {
                    data.push(json!({
                        "id": m.id, "object": "model", "owned_by": "llama.cpp",
                        "ready": m.status == "loaded", "status": m.status
                    }));
                }
            }
        }
    }
    for om in ollama_models(&sh).await {
        data.push(json!({
            "id": om["name"], "object": "model", "owned_by": "ollama", "ready": true
        }));
    }
    Json(json!({ "object": "list", "data": data })).into_response()
}

/// 调用方：本机 / 局域网 IP（IPv4-mapped IPv6 还原成点分十进制）
fn who_label(addr: SocketAddr) -> String {
    if addr.ip().is_loopback() {
        return "本机".to_string();
    }
    match addr.ip() {
        std::net::IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(|v| v.to_string())
            .unwrap_or_else(|| v6.to_string()),
        ip => ip.to_string(),
    }
}

fn ua_label(headers: &HeaderMap) -> String {
    headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().chars().take(60).collect::<String>())
        .unwrap_or_default()
}

/// 局域网电脑名缓存：IP -> (名字, 解析时间)。解析要起进程，不能在请求路径上等
fn name_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, (String, Instant)>> {
    static C: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, (String, Instant)>>,
    > = std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn resolve_lan_name(ip: &str) -> String {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("ping")
            .args(["-a", "-n", "1", "-w", "600", ip])
            .creation_flags(0x08000000)
            .output();
        if let Ok(o) = out {
            // 中文系统：「正在 Ping DESKTOP-ABC [192.168.1.23] 具有 32 字节的数据」
            // 英文系统：「Pinging DESKTOP-ABC [192.168.1.23] with 32 bytes of data」
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                if let Some(p) = line.find('[') {
                    if let Some(word) = line[..p].split_whitespace().last() {
                        let w = word.trim();
                        if !w.is_empty() && !w.eq_ignore_ascii_case("ping") && !w.eq_ignore_ascii_case("pinging") {
                            return w.to_string();
                        }
                    }
                }
            }
        }
    }
    String::new()
}

/// 「IP(电脑名)」：名字第一次拿不到就先用 IP，后台解析好之后后续调用会带上
fn who_with_name(ip: String) -> String {
    if ip == "本机" {
        return ip;
    }
    let now = Instant::now();
    {
        let c = name_cache().lock().unwrap();
        if let Some((n, t)) = c.get(&ip) {
            if !n.is_empty() {
                return format!("{ip}({n})");
            }
            if now.duration_since(*t).as_secs() < 600 {
                return ip;
            }
        }
    }
    name_cache()
        .lock()
        .unwrap()
        .insert(ip.clone(), (String::new(), now));
    let ip2 = ip.clone();
    std::thread::spawn(move || {
        let name = resolve_lan_name(&ip2);
        if let Ok(mut c) = name_cache().lock() {
            c.insert(ip2, (name, Instant::now()));
        }
    });
    ip
}

/// 一次模型调用的日志上下文：谁、调哪个模型、流式还是普通、开始时间
#[derive(Clone)]
struct CallLog {
    who: String,
    model: String,
    stream: bool,
    ua: String,
    started: Instant,
}

impl CallLog {
    fn new(who: String, model: &str, stream: bool, ua: String) -> Self {
        Self {
            who,
            model: model.to_string(),
            stream,
            ua,
            started: Instant::now(),
        }
    }

    fn write(&self, status: Option<StatusCode>, usage: Option<(u64, u64)>, note: &str) {
        let mut parts = vec![format!("{} 调用 {}", self.who, self.model)];
        parts.push(if self.stream { "流式".into() } else { "普通".into() });
        if let Some(s) = status {
            if !s.is_success() {
                parts.push(format!("HTTP {}", s.as_u16()));
            }
        }
        parts.push(format!("{:.1}s", self.started.elapsed().as_secs_f32()));
        if let Some((p, c)) = usage {
            parts.push(format!("输入 {p} tok / 输出 {c} tok"));
        }
        if !note.is_empty() {
            parts.push(note.to_string());
        }
        if !self.ua.is_empty() {
            parts.push(self.ua.clone());
        }
        crate::oplog::log("调用", &parts.join(" · "));
    }
}

/// 从 OpenAI 格式的返回体里取 token 用量
fn usage_of(b: &[u8]) -> Option<(u64, u64)> {
    let v: Value = serde_json::from_slice(b).ok()?;
    let u = v.get("usage")?;
    let p = u.get("prompt_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
    let c = u.get("completion_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
    Some((p, c))
}

fn json_bytes(code: StatusCode, msg: impl Into<String>) -> (StatusCode, axum::body::Bytes) {
    let v = json!({ "error": { "message": msg.into(), "type": "modeldeck_error" } });
    (code, axum::body::Bytes::from(v.to_string()))
}

fn json_response(code: StatusCode, b: axum::body::Bytes) -> Response {
    Response::builder()
        .status(code.as_u16())
        .header("content-type", "application/json")
        .body(Body::from(b))
        .unwrap()
}

/// 流式转发；上游直接报错时不假装成 SSE，而是回可读的 JSON，并在流结束时记一条调用日志
async fn sse_logged(resp: reqwest::Response, call: CallLog) -> Response {
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        call.write(Some(status), None, "上游拒绝");
        return json_err(
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            format!("上游返回错误：{body}"),
        );
    }
    // 流式先记一条「开始」（客户端中途断开也不会丢），结束时再补一条耗时
    call.clone().write(Some(status), None, "开始");
    let stream = resp
        .bytes_stream()
        .map(|c| c.map_err(std::io::Error::other))
        .chain(futures_util::stream::once(async move {
            call.write(Some(status), None, "结束");
            Ok::<axum::body::Bytes, std::io::Error>(axum::body::Bytes::new())
        }));
    Response::builder()
        .status(status.as_u16())
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn proxy_json(
    url: &str,
    body: &Value,
    cli: &reqwest::Client,
) -> (StatusCode, axum::body::Bytes) {
    match cli
        .post(url)
        .json(body)
        .timeout(Duration::from_secs(600))
        .send()
        .await
    {
        Ok(r) => {
            let status = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let b = r.bytes().await.unwrap_or_default();
            (status, b)
        }
        Err(e) => json_bytes(
            StatusCode::BAD_GATEWAY,
            format!("上游请求失败：{e}"),
        ),
    }
}

async fn proxy_json_retry(
    url: &str,
    body: &Value,
    cli: &reqwest::Client,
    sh: &crate::Shared,
    model: &str,
) -> (StatusCode, axum::body::Bytes) {
    let first = cli
        .post(url)
        .json(body)
        .timeout(Duration::from_secs(600))
        .send()
        .await;
    match first {
        Ok(r) if !r.status().is_server_error() => {
            let status = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let b = r.bytes().await.unwrap_or_default();
            (status, b)
        }
        Ok(r) => {
            // 刚加载完的瞬间上游可能返回 5xx：再确保一次已加载并重试
            let msg = r.text().await.unwrap_or_default();
            tokio::time::sleep(Duration::from_millis(800)).await;
            let _ = router::ensure_loaded(sh, model).await;
            match cli.post(url).json(body).timeout(Duration::from_secs(600)).send().await {
                Ok(r2) if !r2.status().is_server_error() => {
                    let status =
                        StatusCode::from_u16(r2.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
                    let b = r2.bytes().await.unwrap_or_default();
                    (status, b)
                }
                Ok(r2) => {
                    let b = r2.bytes().await.unwrap_or_default();
                    json_bytes(
                        StatusCode::SERVICE_UNAVAILABLE,
                        format!("上游返回错误：{}", String::from_utf8_lossy(&b)),
                    )
                }
                Err(e) => json_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("上游请求失败：{e}；首次错误：{msg}"),
                ),
            }
        }
        Err(e) => json_bytes(
            StatusCode::BAD_GATEWAY,
            format!("上游请求失败：{e}"),
        ),
    }
}

async fn chat(
    State(sh): State<Shared>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    chat_like(sh, addr, headers, body, false).await
}

/// 老的 /v1/completions 也走同一套逻辑，但上游要用 /v1/completions（prompt 而不是 messages）
async fn completions(
    State(sh): State<Shared>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    chat_like(sh, addr, headers, body, true).await
}

async fn chat_like(
    sh: Shared,
    addr: SocketAddr,
    headers: HeaderMap,
    body: axum::body::Bytes,
    is_completion: bool,
) -> Response {
    let who = who_with_name(who_label(addr));
    let ua = ua_label(&headers);
    let up_path = if is_completion {
        "/v1/completions"
    } else {
        "/v1/chat/completions"
    };
    let mut v: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            crate::oplog::log("调用", &format!("{who} 请求体不是合法 JSON：{e}"));
            return json_err(StatusCode::BAD_REQUEST, format!("请求体不是合法 JSON：{e}"));
        }
    };
    let model = v
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    if model.is_empty() {
        return json_err(StatusCode::BAD_REQUEST, "缺少 model 字段");
    }
    let stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);
    let cli = sh.http.clone();

    // 1) 先看 llama 服务目录里有没有这个模型（id / 别名 / gguf 路径都认）
    let mut in_router = false;
    let mut resolved = model.clone();
    if router::is_running(&sh) {
        if let Ok(list) = router::models(&sh).await {
            if let Some(hit) = list.iter().find(|m| router::matches(m, &model)) {
                in_router = true;
                resolved = hit.id.clone();
            }
        }
    }
    if in_router {
        let call = CallLog::new(who.clone(), &resolved, stream, ua.clone());
        // 把「等模型加载」的时间单独记出来：局域网调用慢，十有八九卡在这一步
        let load_t0 = std::time::Instant::now();
        let rid = match router::ensure_loaded(&sh, &resolved).await {
            Ok(id) => id,
            Err(e) => {
                call.write(Some(StatusCode::SERVICE_UNAVAILABLE), None, "加载失败");
                return json_err(StatusCode::SERVICE_UNAVAILABLE, e);
            }
        };
        let load_s = load_t0.elapsed().as_secs_f32();
        let note = if load_s > 0.2 {
            format!("等待加载 {load_s:.1}s")
        } else {
            String::new()
        };
        let port = match sh.service.lock().as_ref().map(|s| s.port) {
            Some(p) => p,
            None => {
                call.write(Some(StatusCode::SERVICE_UNAVAILABLE), None, "服务未启动");
                return json_err(StatusCode::SERVICE_UNAVAILABLE, "服务未启动");
            }
        };
        v["model"] = json!(rid);
        let url = format!("http://127.0.0.1:{port}{up_path}");
        if !note.is_empty() {
            crate::oplog::log("调用", &format!("{who} 等 {resolved} {note}"));
        }
        if stream {
            let r = match cli.post(&url).json(&v).send().await {
                Ok(r) => r,
                Err(e) => {
                    call.write(Some(StatusCode::BAD_GATEWAY), None, "上游连接失败");
                    return json_err(StatusCode::BAD_GATEWAY, format!("上游请求失败：{e}"));
                }
            };
            if r.status().is_server_error() {
                // 上游偶尔在刚加载完时返回 5xx，等一下重试一次
                tokio::time::sleep(Duration::from_millis(800)).await;
                let _ = router::ensure_loaded(&sh, &resolved).await;
                return match cli.post(&url).json(&v).send().await {
                    Ok(r2) => sse_logged(r2, call).await,
                    Err(e) => {
                        call.write(Some(StatusCode::BAD_GATEWAY), None, "上游连接失败");
                        json_err(StatusCode::BAD_GATEWAY, format!("上游请求失败：{e}"))
                    }
                };
            }
            return sse_logged(r, call).await;
        }
        let (st, b) = proxy_json_retry(&url, &v, &cli, &sh, &resolved).await;
        call.write(Some(st), usage_of(&b), &note);
        return json_response(st, b);
    }

    // 2) 落到 Ollama
    let base = sh.settings.lock().ollama_url.trim_end_matches('/').to_string();
    let ollama = ollama_models(&sh).await;
    let known = ollama
        .iter()
        .any(|m| m.get("name").and_then(|x| x.as_str()) == Some(model.as_str()));
    if known || model.contains(':') {
        let call = CallLog::new(who.clone(), &format!("ollama:{model}"), stream, ua.clone());
        let url = format!("{base}{up_path}");
        if stream {
            return match cli
                .post(&url)
                .json(&v)
                .timeout(Duration::from_secs(600))
                .send()
                .await
            {
                Ok(r) => sse_logged(r, call).await,
                Err(e) => {
                    call.write(Some(StatusCode::BAD_GATEWAY), None, "Ollama 连接失败");
                    json_err(StatusCode::BAD_GATEWAY, format!("Ollama 请求失败：{e}"))
                }
            };
        }
        let (st, b) = proxy_json(&url, &v, &cli).await;
        call.write(Some(st), usage_of(&b), "");
        return json_response(st, b);
    }

    crate::oplog::log("调用", &format!("{who} 调用 {model} · 模型不在服务中"));
    json_err(
        StatusCode::NOT_FOUND,
        format!(
            "模型「{model}」不在服务中。本机服务目录里的模型会自动加载，Ollama 模型需形如 qwen3:8b。"
        ),
    )
}

async fn health() -> Response {
    Json(json!({ "status": "ok", "service": "modeldeck" })).into_response()
}

/// 定长比较，避免按字符提前返回泄露密钥前缀
fn same_key(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut d = 0u8;
    for i in 0..a.len() {
        d |= a[i] ^ b[i];
    }
    d == 0
}

fn header_key(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        let v = v.trim();
        if let Some(rest) = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")) {
            return Some(rest.trim().to_string());
        }
        if !v.is_empty() {
            return Some(v.to_string());
        }
    }
    if let Some(v) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        return Some(v.trim().to_string());
    }
    None
}

fn query_key(q: Option<&str>) -> Option<String> {
    for kv in q?.split('&') {
        if let Some(v) = kv.strip_prefix("api_key=") {
            let v = v.replace("%2D", "-").replace("%2d", "-").replace("%5F", "_");
            return Some(v);
        }
    }
    None
}

/// API 密钥校验：设置里填了密钥才生效；本机默认免密（可在设置里关掉）
async fn auth_mw(
    State(sh): State<Shared>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let (key, local_free) = {
        let s = sh.settings.lock();
        (s.api_key.trim().to_string(), s.api_key_local_free)
    };
    if key.is_empty() {
        return next.run(req).await;
    }
    // 浏览器的 CORS 预检、健康检查不带密钥，必须放行，否则前端和探活全挂
    if req.method() == axum::http::Method::OPTIONS || req.uri().path() == "/health" {
        return next.run(req).await;
    }
    if addr.ip().is_loopback() && local_free {
        return next.run(req).await;
    }
    let given = header_key(req.headers())
        .or_else(|| query_key(req.uri().query()))
        .unwrap_or_default();
    if same_key(&given, &key) {
        return next.run(req).await;
    }
    let who = who_with_name(who_label(addr));
    let reason = if given.is_empty() { "未带密钥" } else { "密钥错误" };
    crate::oplog::log(
        "调用",
        &format!("{who} 调用 {} 被拒绝（{reason}）", req.uri().path()),
    );
    json_err(
        StatusCode::UNAUTHORIZED,
        format!(
            "API 密钥缺失或错误（{reason}）。请在请求头带 Authorization: Bearer <密钥>，密钥见「设置 → 服务端口 → API 密钥」。"
        ),
    )
}

pub async fn start(sh: Shared, port: u16) -> Result<GatewayHandle, String> {
    // 局域网开关打开时对外绑 0.0.0.0（手机 / 别的电脑能连），否则只给本机用
    let lan = sh.settings.lock().allow_lan;
    let host = if lan { std::net::Ipv4Addr::UNSPECIFIED } else { std::net::Ipv4Addr::LOCALHOST };
    let listener = tokio::net::TcpListener::bind((host, port))
        .await
        .map_err(|e| format!("端口 {port} 绑定失败：{e}"))?;
    let app = Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/chat/completions", post(chat))
        .route("/v1/completions", post(completions))
        .route("/health", get(health))
        .layer(tower_http::cors::CorsLayer::permissive())
        .layer(axum::middleware::from_fn_with_state(sh.clone(), auth_mw))
        .with_state(sh);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tauri::async_runtime::spawn(async move {
        // with_connect_info 是调用日志拿客户端 IP 的前提，别退回 app（否则 handler 取不到地址）
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async {
            let _ = rx.await;
        })
        .await;
    });
    Ok(GatewayHandle {
        port,
        stop: Some(tx),
    })
}

#[cfg(test)]
mod call_log_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn loopback_is_local_machine() {
        let a = SocketAddr::from((Ipv4Addr::LOCALHOST, 54321));
        assert_eq!(who_label(a), "本机");
    }

    #[test]
    fn ipv4_mapped_v6_shows_dotted_ip() {
        // Windows 上 0.0.0.0 监听时局域网连接常以 ::ffff:192.168.x.x 形式出现
        let v6 = Ipv4Addr::new(192, 168, 1, 23).to_ipv6_mapped();
        let a = SocketAddr::new(IpAddr::V6(v6), 5000);
        assert_eq!(who_label(a), "192.168.1.23");
    }

    #[test]
    fn api_key_compare_is_exact() {
        assert!(same_key("sk-akai-ab", "sk-akai-ab"));
        assert!(!same_key("sk-akai-ab", "sk-akai-abc"));
        assert!(!same_key("sk-akai-ab", "sk-akai-ac"));
        assert!(!same_key("", "sk-akai-ab"));
    }

    #[test]
    fn api_key_read_from_bearer_and_x_api_key() {
        let mut h = HeaderMap::new();
        h.insert("authorization", "Bearer sk-akai-123".parse().unwrap());
        assert_eq!(header_key(&h).as_deref(), Some("sk-akai-123"));
        let mut h = HeaderMap::new();
        h.insert("x-api-key", "sk-akai-456".parse().unwrap());
        assert_eq!(header_key(&h).as_deref(), Some("sk-akai-456"));
        // 只给密钥、不加 Bearer 前缀也认，方便简单的脚本
        let mut h = HeaderMap::new();
        h.insert("authorization", "sk-akai-789".parse().unwrap());
        assert_eq!(header_key(&h).as_deref(), Some("sk-akai-789"));
        assert_eq!(header_key(&HeaderMap::new()), None);
    }

    #[test]
    fn api_key_read_from_query() {
        assert_eq!(
            query_key(Some("foo=1&api_key=sk-akai-abc&x=2")).as_deref(),
            Some("sk-akai-abc")
        );
        assert_eq!(query_key(Some("foo=1")), None);
        assert_eq!(query_key(None), None);
    }

    #[test]
    fn usage_is_parsed_from_openai_body() {        let b = br#"{"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":8,"total_tokens":128}}"#;
        assert_eq!(usage_of(b), Some((120, 8)));
        // Ollama 的 /v1 返回同样带 usage；没有 usage 就不要瞎报
        assert_eq!(usage_of(br#"{"choices":[]}"#), None);
        assert_eq!(usage_of(b"not json"), None);
    }
}
