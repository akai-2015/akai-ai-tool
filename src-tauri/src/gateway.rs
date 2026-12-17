use crate::{router, Shared};
use axum::{
    body::Body,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;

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

fn sse(resp: reqwest::Response) -> Response {
    let status = resp.status();
    let stream = resp.bytes_stream().map(|c| c.map_err(std::io::Error::other));
    Response::builder()
        .status(status.as_u16())
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn proxy_json(url: &str, body: &Value, cli: &reqwest::Client) -> Response {
    match cli
        .post(url)
        .json(body)
        .timeout(Duration::from_secs(600))
        .send()
        .await
    {
        Ok(r) => {
            let status = r.status();
            let b = r.bytes().await.unwrap_or_default();
            Response::builder()
                .status(status.as_u16())
                .header("content-type", "application/json")
                .body(Body::from(b))
                .unwrap()
        }
        Err(e) => json_err(StatusCode::BAD_GATEWAY, format!("上游请求失败：{e}")),
    }
}

async fn proxy_json_retry(
    url: &str,
    body: &Value,
    cli: &reqwest::Client,
    sh: &crate::Shared,
    model: &str,
) -> Response {
    let first = cli
        .post(url)
        .json(body)
        .timeout(Duration::from_secs(600))
        .send()
        .await;
    match first {
        Ok(r) if !r.status().is_server_error() => {
            let status = r.status();
            let b = r.bytes().await.unwrap_or_default();
            Response::builder()
                .status(status.as_u16())
                .header("content-type", "application/json")
                .body(Body::from(b))
                .unwrap()
        }
        Ok(r) => {
            // 刚加载完的瞬间上游可能返回 5xx：再确保一次已加载并重试
            let msg = r.text().await.unwrap_or_default();
            tokio::time::sleep(Duration::from_millis(800)).await;
            let _ = router::ensure_loaded(sh, model).await;
            match cli.post(url).json(body).timeout(Duration::from_secs(600)).send().await {
                Ok(r2) if !r2.status().is_server_error() => {
                    let status = r2.status();
                    let b = r2.bytes().await.unwrap_or_default();
                    Response::builder()
                        .status(status.as_u16())
                        .header("content-type", "application/json")
                        .body(Body::from(b))
                        .unwrap()
                }
                Ok(r2) => {
                    let b = r2.bytes().await.unwrap_or_default();
                    json_err(
                        StatusCode::SERVICE_UNAVAILABLE,
                        format!("上游返回错误：{}", String::from_utf8_lossy(&b)),
                    )
                }
                Err(e) => json_err(
                    StatusCode::BAD_GATEWAY,
                    format!("上游请求失败：{e}；首次错误：{msg}"),
                ),
            }
        }
        Err(e) => json_err(StatusCode::BAD_GATEWAY, format!("上游请求失败：{e}")),
    }
}

async fn chat(State(sh): State<Shared>, body: axum::body::Bytes) -> Response {
    let mut v: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, format!("请求体不是合法 JSON：{e}")),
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
        let rid = match router::ensure_loaded(&sh, &resolved).await {
            Ok(id) => id,
            Err(e) => return json_err(StatusCode::SERVICE_UNAVAILABLE, e),
        };
        let port = match sh.service.lock().as_ref().map(|s| s.port) {
            Some(p) => p,
            None => return json_err(StatusCode::SERVICE_UNAVAILABLE, "服务未启动"),
        };
        v["model"] = json!(rid);
        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        if stream {
            let r = match cli.post(&url).json(&v).send().await {
                Ok(r) => r,
                Err(e) => return json_err(StatusCode::BAD_GATEWAY, format!("上游请求失败：{e}")),
            };
            if r.status().is_server_error() {
                // 上游偶尔在刚加载完时返回 5xx，等一下重试一次
                tokio::time::sleep(Duration::from_millis(800)).await;
                let _ = router::ensure_loaded(&sh, &resolved).await;
                return match cli.post(&url).json(&v).send().await {
                    Ok(r2) => sse(r2),
                    Err(e) => json_err(StatusCode::BAD_GATEWAY, format!("上游请求失败：{e}")),
                };
            }
            return sse(r);
        }
        return proxy_json_retry(&url, &v, &cli, &sh, &resolved).await;
    }

    // 2) 落到 Ollama
    let base = sh.settings.lock().ollama_url.trim_end_matches('/').to_string();
    let ollama = ollama_models(&sh).await;
    let known = ollama
        .iter()
        .any(|m| m.get("name").and_then(|x| x.as_str()) == Some(model.as_str()));
    if known || model.contains(':') {
        let url = format!("{base}/v1/chat/completions");
        if stream {
            return match cli
                .post(&url)
                .json(&v)
                .timeout(Duration::from_secs(600))
                .send()
                .await
            {
                Ok(r) => sse(r),
                Err(e) => json_err(StatusCode::BAD_GATEWAY, format!("Ollama 请求失败：{e}")),
            };
        }
        return proxy_json(&url, &v, &cli).await;
    }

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
        .route("/v1/completions", post(chat))
        .route("/health", get(health))
        .layer(tower_http::cors::CorsLayer::permissive())
        .with_state(sh);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tauri::async_runtime::spawn(async move {
        let _ = axum::serve(listener, app)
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
