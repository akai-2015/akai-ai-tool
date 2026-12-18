pub mod config;
pub mod discovery;
pub mod download;
pub mod gateway;
pub mod hostinfo;
pub mod monitor;
pub mod oplog;
pub mod procs;
pub mod router;
pub mod updates;

use config::Settings;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Clone, Default)]
pub struct ModelStat {
    pub tps: f32,
    pub tokens_total: u64,
    pub last_tokens: u64,
    pub last_tick: u64,
}

#[derive(Clone)]
pub struct Shared {
    pub settings: Arc<Mutex<Settings>>,
    pub service: Arc<Mutex<Option<router::Service>>>,
    pub stats: Arc<Mutex<HashMap<String, ModelStat>>>,
    pub last_used: Arc<Mutex<HashMap<String, u64>>>,
    pub gpu: Arc<Mutex<monitor::GpuInfo>>,
    pub memory: Arc<Mutex<monitor::MemInfo>>,
    pub downloads: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub gateway: Arc<Mutex<Option<gateway::GatewayHandle>>>,
    pub cpu: Arc<Mutex<hostinfo::CpuInfo>>,
    pub disk: Arc<Mutex<hostinfo::DiskInfo>>,
    pub http: reqwest::Client,
}

#[derive(Serialize)]
pub struct EnvReport {
    pub llama_server: Option<String>,
    pub llama_build: String,
    pub models_dir: String,
    pub gguf_dirs: Vec<String>,
    pub models: Vec<discovery::ModelFile>,
    pub ollama_running: bool,
    pub ollama_version: String,
    pub ollama_models: Vec<serde_json::Value>,
    pub ollama_exe: Option<String>,
    pub gpu: monitor::GpuInfo,
    pub memory: monitor::MemInfo,
    pub cpu: hostinfo::CpuInfo,
    pub disk: hostinfo::DiskInfo,
    pub service_running: bool,
    pub service_port: u16,
    pub router_port: u16,
    pub app_version: String,
}

async fn ollama_probe(sh: &Shared) -> (bool, String, Vec<serde_json::Value>) {
    let base = sh.settings.lock().ollama_url.trim_end_matches('/').to_string();
    let cli = sh.http.clone();
    let running = cli
        .get(format!("{base}/api/version"))
        .timeout(Duration::from_millis(900))
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false);
    let mut version = String::new();
    let mut models = Vec::new();
    if running {
        if let Ok(r) = cli.get(format!("{base}/api/version")).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                version = v.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
            }
        }
        if let Ok(r) = cli.get(format!("{base}/api/tags")).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                if let Some(arr) = v.get("models").and_then(|m| m.as_array()) {
                    for m in arr {
                        models.push(json!({
                            "name": m.get("name").cloned().unwrap_or_default(),
                            "size": m.get("size").cloned().unwrap_or_default(),
                            "family": m.get("details").and_then(|d| d.get("family")).cloned().unwrap_or_default(),
                            "params": m.get("details").and_then(|d| d.get("parameter_size")).cloned().unwrap_or_default(),
                            "quant": m.get("details").and_then(|d| d.get("quantization_level")).cloned().unwrap_or_default()
                        }));
                    }
                }
            }
        }
    }
    (running, version, models)
}

#[tauri::command]
fn get_settings(shared: State<'_, Shared>) -> Settings {
    shared.settings.lock().clone()
}

fn yn(b: bool) -> &'static str {
    if b {
        "开"
    } else {
        "关"
    }
}

#[tauri::command]
fn save_settings(shared: State<'_, Shared>, settings: Settings) -> Result<(), String> {
    let old = shared.settings.lock().clone();
    settings.save()?;
    // 只记真正变化的项，避免每次保存都刷一长串
    let mut ch: Vec<String> = Vec::new();
    if old.service_port != settings.service_port {
        ch.push(format!("对外端口 {}→{}", old.service_port, settings.service_port));
    }
    if old.router_port != settings.router_port {
        ch.push(format!("内部端口 {}→{}", old.router_port, settings.router_port));
    }
    if old.allow_lan != settings.allow_lan {
        ch.push(format!("局域网 {}→{}", yn(old.allow_lan), yn(settings.allow_lan)));
    }
    if old.max_loaded != settings.max_loaded {
        ch.push(format!("同时驻留 {}→{}", old.max_loaded, settings.max_loaded));
    }
    if old.models_dir != settings.models_dir {
        ch.push(format!("模型目录 → {}", settings.models_dir));
    }
    if old.llama_server_path != settings.llama_server_path {
        ch.push("llama-server 路径已改".into());
    }
    if old.preload_model != settings.preload_model {
        ch.push(format!("预加载模型 → {}", settings.preload_model));
    }
    if old.auto_start_service != settings.auto_start_service {
        ch.push(format!("开机启动服务 {}", yn(settings.auto_start_service)));
    }
    if old.theme != settings.theme {
        ch.push(format!("主题 → {}", settings.theme));
    }
    if old.api_key != settings.api_key {
        ch.push(if settings.api_key.trim().is_empty() {
            "API 密钥已清除（接口不校验密钥）".into()
        } else {
            "API 密钥已更新".into()
        });
    }
    if old.api_key_local_free != settings.api_key_local_free {
        ch.push(format!("本机免密钥 {}", yn(settings.api_key_local_free)));
    }
    if ch.is_empty() {
        oplog::log("设置", "保存设置（内容无变化）");
    } else {
        oplog::log("设置", &format!("保存设置：{}", ch.join("，")));
    }
    *shared.settings.lock() = settings;
    Ok(())
}

/// 生成一个随机 API 密钥：sk-akai- + 32 位十六进制。
/// 不引第三方随机库，用标准库 RandomState（由操作系统随机种子派生）+ 时间/进程号搅一起。
#[tauri::command]
fn gen_api_key() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hex = String::with_capacity(32);
    for i in 0u64..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.write_u32(std::process::id());
        hex.push_str(&format!("{:016x}", h.finish()));
    }
    format!("sk-akai-{hex}")
}

// ---------------- 操作日志 ----------------
#[tauri::command]
fn op_log(kind: String, msg: String) {
    oplog::log(&kind, &msg);
}

#[tauri::command]
fn op_log_read(lines: usize) -> String {
    oplog::tail(lines)
}

#[tauri::command]
fn op_log_path() -> String {
    oplog::path().to_string_lossy().to_string()
}

#[tauri::command]
fn op_log_clear() {
    oplog::clear();
}

#[tauri::command]
async fn env_report(shared: State<'_, Shared>) -> Result<EnvReport, String> {
    let sh = shared.inner().clone();
    let s = sh.settings.lock().clone();
    let models = discovery::scan_models(&s.gguf_dirs);
    let llama = discovery::find_llama_server(&s.llama_server_path, &s.gguf_dirs)
        .map(|p| p.to_string_lossy().to_string());
    let (running, version, omodels) = ollama_probe(&sh).await;
    if let Some(g) = monitor::query_gpu().await {
        *sh.gpu.lock() = g;
    }
    let mem = monitor::memory();
    *sh.memory.lock() = mem.clone();
    let service_port = sh
        .gateway
        .lock()
        .as_ref()
        .map(|g| g.port)
        .unwrap_or(s.service_port);
    let gpu = sh.gpu.lock().clone();
    let cpu = sh.cpu.lock().clone();
    let disk = if s.models_dir.trim().is_empty() {
        sh.disk.lock().clone()
    } else {
        hostinfo::disk_for_path(&s.models_dir)
    };
    Ok(EnvReport {
        llama_build: if llama.is_some() { router::local_build(&sh) } else { String::new() },
        llama_server: llama,
        models_dir: s.models_dir.clone(),
        gguf_dirs: s.gguf_dirs.clone(),
        models,
        ollama_running: running,
        ollama_version: version,
        ollama_models: omodels,
        ollama_exe: discovery::ollama_exe().map(|p| p.to_string_lossy().to_string()),
        gpu,
        memory: mem,
        cpu,
        disk,
        service_running: router::is_running(&sh),
        service_port,
        router_port: s.router_port,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

// ---------------- 服务（单端口多模型） ----------------

#[tauri::command]
async fn service_start(app: AppHandle, shared: State<'_, Shared>) -> Result<u16, String> {
    let sh = shared.inner().clone();

    // 1) 对外单端口网关：没起就先按 service_port 起（被占自动顺延）
    if sh.gateway.lock().is_none() {
        let base = sh.settings.lock().service_port;
        let mut last_err = String::new();
        let mut started = None;
        for p in base..base.saturating_add(20) {
            match gateway::start(sh.clone(), p).await {
                Ok(h) => {
                    started = Some(h);
                    break;
                }
                Err(e) => last_err = e,
            }
        }
        match started {
            Some(h) => {
                let real = h.port;
                {
                    let mut s = sh.settings.lock();
                    s.service_port = real;
                    let _ = s.save();
                }
                *sh.gateway.lock() = Some(h);
                let _ = app.emit("gateway", json!({ "running": true, "port": real }));
            }
            None => return Err(format!("网关端口无法启动：{last_err}")),
        }
    }

    // 2) 模型服务（内部 router，按需加载模型）
    let port = sh.settings.lock().router_port;
    let real = router::start(sh.clone(), port).await.map_err(|e| {
        oplog::log("服务", &format!("启动模型服务失败：{e}"));
        e
    })?;
    let _ = app.emit("service", json!({ "running": true, "port": real }));
    oplog::log("服务", &format!("启动服务 · 对外 {} · 内部 {}", sh.gateway.lock().as_ref().map(|g| g.port).unwrap_or(0), real));
    preload_models(&sh).await;
    Ok(real)
}

/// 启动/重启服务后把「预设加载」的模型依次驻留（第一个模型 + 只加载白名单），最多到同时驻留上限
async fn preload_models(sh: &Shared) {
    let s = sh.settings.lock().clone();
    let mut list: Vec<String> = Vec::new();
    if !s.preload_model.trim().is_empty() {
        list.push(s.preload_model.clone());
    }
    for m in s.preload_models.iter().chain(s.only_load.iter()) {
        if !list.iter().any(|x| x.eq_ignore_ascii_case(m)) {
            list.push(m.clone());
        }
    }
    if list.is_empty() {
        return;
    }
    let max = s.max_loaded.max(1) as usize;
    if list.len() > max {
        crate::oplog::log(
            "模型",
            &format!(
                "预设加载 {} 个模型，但「同时驻留」上限是 {max}，只加载前 {max} 个",
                list.len()
            ),
        );
    }
    for m in list.into_iter().take(max) {
        if let Err(e) = router::ensure_loaded(sh, &m).await {
            crate::oplog::log("模型", &format!("预设加载 {m} 失败：{e}"));
        }
    }
}

#[tauri::command]
async fn service_restart(app: AppHandle, shared: State<'_, Shared>) -> Result<u16, String> {
    let sh = shared.inner().clone();
    let port = sh.settings.lock().router_port;
    let real = router::restart(sh.clone(), port).await.map_err(|e| {
        oplog::log("服务", &format!("重启模型服务失败：{e}"));
        e
    })?;
    let _ = app.emit("service", json!({ "running": true, "port": real }));
    oplog::log("服务", &format!("重启模型服务 · 内部端口 {real}"));

    // 网关要是也没起来，顺手补一个
    if sh.gateway.lock().is_none() {
        let base = sh.settings.lock().service_port;
        if let Ok(h) = gateway::start(sh.clone(), base).await {
            let p = h.port;
            *sh.gateway.lock() = Some(h);
            let _ = app.emit("gateway", json!({ "running": true, "port": p }));
        }
    }
    Ok(real)
}

#[tauri::command]
fn service_stop(app: AppHandle, shared: State<'_, Shared>) -> Result<(), String> {
    router::stop(&shared);
    shared.stats.lock().clear();
    let _ = app.emit("service", json!({ "running": false, "port": null }));

    if let Some(mut h) = shared.gateway.lock().take() {
        if let Some(tx) = h.stop.take() {
            let _ = tx.send(());
        }
    }
    let port = shared.settings.lock().service_port;
    let _ = app.emit("gateway", json!({ "running": false, "port": port }));
    oplog::log("服务", "停止服务（模型服务与网关已关闭）");
    Ok(())
}

#[tauri::command]
async fn service_state(shared: State<'_, Shared>) -> Result<serde_json::Value, String> {
    let sh = shared.inner().clone();
    let (running, port) = {
        let g = sh.service.lock();
        (g.is_some(), g.as_ref().map(|s| s.port))
    };
    Ok(json!({ "running": running, "port": port }))
}

#[tauri::command]
fn service_log(lines: usize) -> String {
    router::tail_service_log(lines)
}

#[tauri::command]
async fn list_models(shared: State<'_, Shared>) -> Result<Vec<router::ModelInfo>, String> {
    router::models(&shared).await
}

#[tauri::command]
async fn load_model(shared: State<'_, Shared>, id: String) -> Result<String, String> {
    // 加载成功/失败在 router::ensure_loaded 里统一记日志（含网关自动路由）
    router::ensure_loaded(&shared, &id).await
}

#[tauri::command]
async fn unload_model(shared: State<'_, Shared>, id: String) -> Result<(), String> {
    let r = router::unload(&shared, &id).await;
    oplog::log(
        "模型",
        &match &r {
            Ok(_) => format!("卸载模型 {id}"),
            Err(e) => format!("卸载模型 {id} 失败：{e}"),
        },
    );
    r
}

#[tauri::command]
async fn model_params(shared: State<'_, Shared>, id: String) -> Result<serde_json::Value, String> {
    let s = shared.settings.lock().clone();
    let o = s.overrides.get(&id).cloned().unwrap_or_default();
    Ok(json!({
        "alias": if o.alias.is_empty() { s.alias_for(&id) } else { o.alias },
        "ctx": s.ctx_for(&id),
        "ctx_override": o.ctx,
        "gpu_layers": s.ngl_for(&id),
        "extra": o.extra,
        "load_mode": o.load_mode,
        "flash_attn": o.flash_attn,
        "kv_type": o.kv_type,
        "think": o.think,
        "default_ctx": s.default_ctx,
        "default_gpu_layers": s.gpu_layers,
        "default_parallel": s.default_parallel,
    }))
}

#[tauri::command]
async fn save_model_params(
    app: AppHandle,
    shared: State<'_, Shared>,
    id: String,
    alias: String,
    ctx: u32,
    gpu_layers: i32,
    extra: String,
    restart: bool,
) -> Result<(), String> {
    let sh = shared.inner().clone();
    {
        let mut s = sh.settings.lock();
        let old = s.overrides.get(&id).cloned().unwrap_or_default();
        // 只改这里管的三项，加载方式/思考模式等启动开关保持原样
        s.overrides.insert(
            id.clone(),
            config::ModelOverride {
                alias,
                ctx,
                gpu_layers,
                extra,
                ..old
            },
        );
        s.save()?;
    }
    oplog::log("模型", &format!("保存模型参数 {id} · ctx {ctx} · GPU 层 {gpu_layers}"));
    if restart && router::is_running(&sh) {
        let port = sh.settings.lock().router_port;
        router::restart(sh.clone(), port).await?;
        let _ = app.emit("service", json!({ "running": true, "port": port }));
    }
    Ok(())
}

/// 保存「启动设置」：上下文长度、加载方式、思考模式、Flash Attention、KV 缓存类型、高级参数。
/// 这些都会写进 presets.ini，只有重启模型服务才对已驻留的模型生效。
#[tauri::command]
async fn save_launch(
    app: AppHandle,
    shared: State<'_, Shared>,
    id: String,
    ctx: u32,
    load_mode: String,
    flash_attn: String,
    kv_type: String,
    think: String,
    extra: String,
    restart: bool,
) -> Result<(), String> {
    let sh = shared.inner().clone();
    {
        let mut s = sh.settings.lock();
        let old = s.overrides.get(&id).cloned().unwrap_or_default();
        s.overrides.insert(
            id.clone(),
            config::ModelOverride {
                ctx,
                load_mode: load_mode.trim().to_string(),
                flash_attn: flash_attn.trim().to_string(),
                kv_type: kv_type.trim().to_string(),
                think: think.trim().to_string(),
                extra,
                ..old
            },
        );
        s.save()?;
    }
    oplog::log(
        "模型",
        &format!(
            "保存启动设置 {id} · ctx {} · 加载方式 {} · 思考 {} · FA {} · KV {}",
            if ctx == 0 { "自动".to_string() } else { ctx.to_string() },
            if load_mode.is_empty() { "自动".to_string() } else { load_mode.clone() },
            if think.is_empty() { "默认".to_string() } else { think.clone() },
            if flash_attn.is_empty() { "自动".to_string() } else { flash_attn.clone() },
            if kv_type.is_empty() { "默认".to_string() } else { kv_type.clone() },
        ),
    );
    if restart && router::is_running(&sh) {
        let port = sh.settings.lock().router_port;
        router::restart(sh.clone(), port).await?;
        let _ = app.emit("service", json!({ "running": true, "port": port }));
    }
    Ok(())
}

// ---------------- 进程占用（内存 / 显存 / GPU） ----------------

#[tauri::command]
fn procs_list() -> Vec<procs::ProcInfo> {
    procs::snapshot()
}

#[tauri::command]
fn proc_kill(pid: u32) -> Result<(), String> {
    procs::kill(pid)
}

/// 同时驻留的模型数（1~8），改动会重启模型服务生效
#[tauri::command]
async fn set_max_loaded(
    app: AppHandle,
    shared: State<'_, Shared>,
    n: u32,
) -> Result<serde_json::Value, String> {
    let sh = shared.inner().clone();
    let n = n.clamp(1, 8);
    {
        let mut s = sh.settings.lock();
        s.max_loaded = n;
        s.save()?;
    }
    oplog::log("设置", &format!("同时驻留模型数改为 {n}"));
    if router::is_running(&sh) {
        let port = sh.settings.lock().router_port;
        let real = router::restart(sh.clone(), port).await?;
        let _ = app.emit("service", json!({ "running": true, "port": real }));
        return Ok(json!({ "running": true, "port": real, "max": n }));
    }
    Ok(json!({ "running": false, "port": null, "max": n }))
}

// ---------------- 局域网访问 ----------------

/// 本机在局域网里的 IPv4（找不到就退回 127.0.0.1）
#[tauri::command]
fn lan_ip() -> String {
    hostinfo::lan_ip()
}

#[derive(serde::Serialize)]
struct NetInfo {
    allow_lan: bool,
    lan_ip: String,
    port: u16,
}

#[tauri::command]
fn net_info(shared: State<'_, Shared>) -> NetInfo {
    let s = shared.settings.lock().clone();
    NetInfo {
        allow_lan: s.allow_lan,
        lan_ip: hostinfo::lan_ip(),
        port: shared.gateway.lock().as_ref().map(|g| g.port).unwrap_or(s.service_port),
    }
}

/// 打开/关闭局域网访问：改绑定地址后重启网关（router 仍只给本机）
#[tauri::command]
async fn set_allow_lan(
    app: AppHandle,
    shared: State<'_, Shared>,
    on: bool,
) -> Result<serde_json::Value, String> {
    let sh = shared.inner().clone();
    {
        let mut s = sh.settings.lock();
        s.allow_lan = on;
        s.save()?;
    }
    oplog::log("设置", &format!("局域网访问改为{}", yn(on)));
    // 停掉旧网关
    if let Some(mut h) = sh.gateway.lock().take() {
        if let Some(tx) = h.stop.take() {
            let _ = tx.send(());
        }
    }
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let base = sh.settings.lock().service_port;
    let mut last = String::new();
    for p in base..base.saturating_add(20) {
        match gateway::start(sh.clone(), p).await {
            Ok(h) => {
                let real = h.port;
                {
                    let mut s = sh.settings.lock();
                    s.service_port = real;
                    let _ = s.save();
                }
                *sh.gateway.lock() = Some(h);
                let _ = app.emit("gateway", json!({ "running": true, "port": real, "lan": on }));
                return Ok(json!({
                    "allow_lan": on,
                    "port": real,
                    "lan_ip": hostinfo::lan_ip(),
                }));
            }
            Err(e) => last = e,
        }
    }
    Err(format!("网关重启失败：{last}"))
}

// ---------------- 网关 ----------------

#[tauri::command]
async fn gateway_start(shared: State<'_, Shared>, port: u16) -> Result<u16, String> {
    if shared.gateway.lock().is_some() {
        return Err("网关已在运行".into());
    }
    let mut last_err = String::new();
    let mut handle = None;
    for p in port..port.saturating_add(20) {
        match gateway::start(shared.inner().clone(), p).await {
            Ok(h) => {
                handle = Some(h);
                break;
            }
            Err(e) => last_err = e,
        }
    }
    let handle = handle.ok_or(last_err)?;
    {
        let mut s = shared.settings.lock();
        s.service_port = handle.port;
        let _ = s.save();
    }
    let p = handle.port;
    *shared.gateway.lock() = Some(handle);
    oplog::log("网关", &format!("启动网关 · 端口 {p}"));
    Ok(p)
}

#[tauri::command]
fn gateway_stop(shared: State<'_, Shared>) -> Result<(), String> {
    let mut g = shared.gateway.lock();
    if let Some(mut h) = g.take() {
        if let Some(tx) = h.stop.take() {
            let _ = tx.send(());
        }
        drop(g);
        oplog::log("网关", "停止网关");
    }
    Ok(())
}

#[tauri::command]
fn gateway_state(shared: State<'_, Shared>) -> serde_json::Value {
    let g = shared.gateway.lock();
    match g.as_ref() {
        Some(h) => json!({ "running": true, "port": h.port }),
        None => json!({ "running": false, "port": shared.settings.lock().service_port }),
    }
}

// ---------------- 下载 ----------------

#[tauri::command]
async fn hf_search(shared: State<'_, Shared>, q: String) -> Result<Vec<download::HfRepo>, String> {
    download::search(&shared, &q).await
}

#[tauri::command]
async fn hf_files(shared: State<'_, Shared>, repo: String) -> Result<Vec<download::HfFile>, String> {
    download::files(&shared, &repo).await
}

/// 魔搭搜索（dolphin 接口）
#[tauri::command]
async fn ms_search(shared: State<'_, Shared>, q: String) -> Result<Vec<download::HfRepo>, String> {
    download::ms_search(&shared, &q).await
}

/// 魔搭仓库的文件清单（按 owner/repo 直接列文件）
#[tauri::command]
async fn ms_files(shared: State<'_, Shared>, repo: String) -> Result<Vec<download::HfFile>, String> {
    download::ms_files(&shared, &repo).await
}

#[tauri::command]
fn hf_download(
    app: AppHandle,
    shared: State<'_, Shared>,
    repo: String,
    file: String,
    source: Option<String>,
) -> Result<String, String> {
    oplog::log("下载", &format!("开始下载 {repo} / {file}"));
    let r = download::spawn_download(
        app,
        shared.inner().clone(),
        repo.clone(),
        file.clone(),
        source.unwrap_or_else(|| "hf".to_string()),
    );
    if let Err(e) = &r {
        oplog::log("下载", &format!("下载 {repo} / {file} 启动失败：{e}"));
    }
    r
}

#[tauri::command]
fn download_cancel(shared: State<'_, Shared>, key: String) -> Result<(), String> {
    if let Some(f) = shared.downloads.lock().get(&key) {
        f.store(true, std::sync::atomic::Ordering::Relaxed);
        oplog::log("下载", &format!("取消下载 {key}"));
    }
    Ok(())
}

#[tauri::command]
fn scan_models_now(shared: State<'_, Shared>) -> Vec<discovery::ModelFile> {
    let dirs = shared.settings.lock().gguf_dirs.clone();
    let list = discovery::scan_models(&dirs);
    oplog::log("模型", &format!("扫描模型目录 · 找到 {} 个模型文件", list.len()));
    list
}

#[tauri::command]
async fn ensure_ollama(shared: State<'_, Shared>) -> Result<String, String> {
    let (running, _, _) = ollama_probe(&shared).await;
    if running {
        return Ok("Ollama 已在运行".into());
    }
    let exe = discovery::ollama_exe().ok_or("未找到 ollama.exe，请先安装 Ollama")?;
    let log = std::fs::File::create(config::logs_dir().join("ollama.log")).map_err(|e| e.to_string())?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("serve")
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(log2))
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn().map_err(|e| format!("启动 Ollama 失败：{e}"))?;
    oplog::log("服务", "拉起本机 Ollama 服务");
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (ok, _, _) = ollama_probe(&shared).await;
        if ok {
            return Ok("Ollama 服务已启动".into());
        }
    }
    Err("Ollama 启动超时，请查看日志".into())
}

#[tauri::command]
async fn test_chat(shared: State<'_, Shared>, model: String, prompt: String) -> Result<String, String> {
    let port = shared
        .gateway
        .lock()
        .as_ref()
        .map(|g| g.port)
        .ok_or("网关未启动")?;
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }],
        "stream": false
    });
    let r = shared
        .http
        .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .json(&body)
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
    let pick = |k: &str| -> String {
        v.get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get(k))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let mut txt = pick("content");
    if txt.trim().is_empty() {
        let reasoning = pick("reasoning_content");
        if !reasoning.trim().is_empty() {
            txt = format!("（思维链）\n{reasoning}");
        }
    }
    if txt.is_empty() {
        return Err(format!("上游返回：{v}"));
    }
    Ok(txt)
}

// ---------------- 资源释放 / 显卡推荐 ----------------

/// 一键清理：卸载全部常驻模型 + 让 Ollama 立即释放显存，把资源让给要跑的大模型
#[tauri::command]
async fn release_resources(app: AppHandle, shared: State<'_, Shared>) -> Result<serde_json::Value, String> {
    let sh = shared.inner().clone();
    let before = sh.gpu.lock().clone();

    let mut unloaded: Vec<String> = Vec::new();
    if let Ok(raw) = router::raw_models(&sh).await {
        for m in raw {
            let id = m.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let loaded = m
                .get("status")
                .and_then(|s| s.get("value"))
                .and_then(|v| v.as_str())
                == Some("loaded");
            if loaded && !id.is_empty() {
                if router::unload(&sh, &id).await.is_ok() {
                    unloaded.push(id);
                }
            }
        }
    }

    // Ollama 里的模型默认 5 分钟常驻，这里直接让它卸载
    let base = sh.settings.lock().ollama_url.trim_end_matches('/').to_string();
    let mut ollama_stopped: Vec<String> = Vec::new();
    if let Ok(r) = sh
        .http
        .get(format!("{base}/api/ps"))
        .timeout(Duration::from_millis(1500))
        .send()
        .await
    {
        if let Ok(v) = r.json::<serde_json::Value>().await {
            if let Some(arr) = v.get("models").and_then(|m| m.as_array()) {
                for m in arr {
                    if let Some(name) = m.get("name").and_then(|x| x.as_str()) {
                        let _ = sh
                            .http
                            .post(format!("{base}/api/generate"))
                            .json(&json!({ "model": name, "keep_alive": 0 }))
                            .timeout(Duration::from_secs(4))
                            .send()
                            .await;
                        ollama_stopped.push(name.to_string());
                    }
                }
            }
        }
    }

    tokio::time::sleep(Duration::from_millis(1200)).await;
    if let Some(g) = monitor::query_gpu().await {
        *sh.gpu.lock() = g;
    }
    *sh.stats.lock() = HashMap::new();
    let after = sh.gpu.lock().clone();
    let freed = before.vram_used.saturating_sub(after.vram_used);
    oplog::log(
        "资源",
        &format!(
            "一键清理显存 · 卸载 {} 个模型 · 释放 {} MB",
            unloaded.len(),
            freed
        ),
    );
    let _ = app.emit("service", json!({ "running": router::is_running(&sh), "port": sh.service.lock().as_ref().map(|s| s.port) }));
    Ok(json!({
        "unloaded": unloaded,
        "ollama_stopped": ollama_stopped,
        "vram_before_mb": before.vram_used,
        "vram_after_mb": after.vram_used,
        "freed_mb": freed,
    }))
}

#[derive(Serialize)]
pub struct RecModel {
    pub name: String,
    pub repo: String,
    pub kind: String,
    pub params_b: f64,
    pub quant: String,
    pub vram_gb: f64,
    pub est_tps: u32,
    pub fit: String,
}

/// 按当前显卡显存给出"能跑得动"的常见模型清单
#[tauri::command]
async fn recommend_models(shared: State<'_, Shared>) -> Result<Vec<RecModel>, String> {
    let sh = shared.inner().clone();
    let mut vram = sh.gpu.lock().vram_total;
    if vram == 0 {
        if let Some(g) = monitor::query_gpu().await {
            vram = g.vram_total;
            *sh.gpu.lock() = g;
        }
    }
    // (名称, HF 仓库, 类型, 参数量 B, 推荐量化, 权重 GB)
    let table: Vec<(&str, &str, &str, f64, &str, f64)> = vec![
        ("MiniCPM5-1B", "openbmb/MiniCPM5-1B-GGUF", "文本", 1.0, "Q4_K_M", 0.8),
        ("Qwen3-4B-Instruct", "unsloth/Qwen3-4B-Instruct-2507-GGUF", "文本", 4.0, "Q4_K_M", 2.5),
        ("Qwen3-8B", "unsloth/Qwen3-8B-GGUF", "文本", 8.0, "Q4_K_M", 5.0),
        ("Qwen3.5-9B", "unsloth/Qwen3.5-9B-GGUF", "文本", 9.0, "Q4_K_M", 5.6),
        ("Gemma-4-12B-it", "unsloth/gemma-4-12b-it-GGUF", "文本", 12.0, "IQ4_XS", 6.6),
        ("Qwen3.8-27B", "unsloth/Qwen3.8-27B-GGUF", "文本", 27.0, "IQ3_XS", 11.5),
        ("Qwen3-VL-8B", "Qwen/Qwen3-VL-8B-Instruct-GGUF", "多模态·视觉", 8.0, "Q4_K_M", 5.5),
        ("Qwen3-VL-32B", "Qwen/Qwen3-VL-32B-Instruct-GGUF", "多模态·视觉", 32.0, "IQ3_XS", 13.0),
        ("FLUX.1-schnell", "city96/FLUX.1-schnell-gguf", "图像生成", 12.0, "Q4_0", 7.5),
        ("whisper-large-v3", "ggerganov/whisper.cpp", "语音", 1.5, "F16", 3.1),
    ];
    let mut out = Vec::new();
    for (name, repo, kind, params_b, quant, weights) in table {
        let vram_gb = weights * 1.08 + 1.3; // 权重 + 8k KV + 运行开销
        let need_mb = (vram_gb * 1024.0) as u64;
        let fit = if vram == 0 {
            "未知"
        } else if need_mb < vram * 85 / 100 {
            "全量上卡"
        } else if need_mb < vram {
            "刚好塞下"
        } else {
            "需部分卸载"
        };
        let mut tps = 300.0 / params_b;
        if fit == "需部分卸载" {
            tps *= 0.35;
        }
        out.push(RecModel {
            name: name.to_string(),
            repo: repo.to_string(),
            kind: kind.to_string(),
            params_b,
            quant: quant.to_string(),
            vram_gb: (vram_gb * 10.0).round() / 10.0,
            est_tps: (tps.min(220.0)).round() as u32,
            fit: fit.to_string(),
        });
    }
    let rank = |f: &str| match f {
        "全量上卡" => 0,
        "刚好塞下" => 1,
        "需部分卸载" => 2,
        _ => 3,
    };
    out.sort_by(|a, b| rank(&a.fit).cmp(&rank(&b.fit)).then(b.est_tps.cmp(&a.est_tps)));
    Ok(out)
}

// ---------------- 文件 / 命令 / 模型文件管理 ----------------

#[derive(Serialize)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub ext: String,
}

#[tauri::command]
fn fs_home() -> String {
    std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())
}

#[tauri::command]
fn fs_list(path: String) -> Result<Vec<FsEntry>, String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(format!("路径不存在：{path}"));
    }
    let rd = std::fs::read_dir(p).map_err(|e| e.to_string())?;
    let mut out: Vec<FsEntry> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let md = match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = md.is_dir();
        out.push(FsEntry {
            ext: e
                .path()
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
            name,
            path: e.path().to_string_lossy().to_string(),
            dir: is_dir,
            size: if is_dir { 0 } else { md.len() },
        });
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

#[tauri::command]
fn fs_read(path: String, max: Option<usize>) -> Result<String, String> {
    let md = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if md.len() > 8 * 1024 * 1024 {
        return Err("文件大于 8MB，已跳过读取".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes).to_string();
    let limit = max.unwrap_or(200_000);
    Ok(if text.chars().count() > limit {
        text.chars().take(limit).collect::<String>() + "\n…（已截断）"
    } else {
        text
    })
}

#[tauri::command]
fn fs_write(path: String, content: String) -> Result<u64, String> {
    if let Some(parent) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(content.as_bytes().len() as u64)
}

#[tauri::command]
fn fs_mkdir(path: String) -> Result<(), String> {
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn fs_open(path: String) -> Result<(), String> {
    let p = if std::path::Path::new(&path).is_dir() {
        path
    } else {
        std::path::Path::new(&path)
            .parent()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or(path)
    };
    std::process::Command::new("explorer")
        .arg(&p)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn path_exists(path: String) -> bool {
    std::path::Path::new(&path).exists()
}

#[tauri::command]
fn gguf_peek(path: String) -> Result<discovery::ModelFile, String> {
    discovery::peek_one(&path)
}

#[tauri::command]
async fn delete_model_file(shared: State<'_, Shared>, path: String) -> Result<u64, String> {
    let sh = shared.inner().clone();
    // 正在显存里跑的模型，gguf 被进程占用，直接删会报「拒绝访问」；先卸掉再删
    if router::is_running(&sh) {
        if let Ok(id) = router::find_id(&sh, &path).await {
            if router::status_of(&sh, &id).await.as_deref() == Some("loaded") {
                let _ = router::unload(&sh, &id).await;
                oplog::log("模型", &format!("删除文件前先卸载驻留的 {id}"));
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            }
        }
    }
    let md = std::fs::metadata(&path).map_err(|e| format!("读不到这个文件：{e}"))?;
    std::fs::remove_file(&path).map_err(|e| format!("删除失败（文件可能仍被占用）：{e}"))?;
    oplog::log("模型", &format!("删除模型文件 {path}（{} MB）", md.len() / 1048576));
    Ok(md.len())
}

#[tauri::command]
async fn shell_run(
    cwd: String,
    cmd: String,
    timeout_sec: Option<u64>,
) -> Result<serde_json::Value, String> {
    let dir = if cwd.trim().is_empty() {
        std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())
    } else {
        cwd
    };
    let mut command = tokio::process::Command::new("cmd");
    // 命令写进临时 .cmd 文件再执行，避免 cmd /C 对引号的二次解析
    let script = std::env::temp_dir().join(format!("locmodel-{}.cmd", std::process::id()));
    let body = format!("@echo off\r\nchcp 65001 >nul\r\n{}\r\n", cmd);
    std::fs::write(&script, body).map_err(|e| e.to_string())?;
    command
        .arg("/C")
        .arg(&script)
        .current_dir(&dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let started = std::time::Instant::now();
    let child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&script);
            return Err(e.to_string());
        }
    };
    let out = tokio::time::timeout(
        Duration::from_secs(timeout_sec.unwrap_or(90).clamp(1, 900)),
        child.wait_with_output(),
    )
    .await;
    let _ = std::fs::remove_file(&script);
    match out {
        Err(_) => Ok(json!({
            "code": -1,
            "stdout": "",
            "stderr": "命令超时被终止",
            "ms": started.elapsed().as_millis() as u64
        })),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(o)) => {
            let so = String::from_utf8_lossy(&o.stdout).to_string();
            let se = String::from_utf8_lossy(&o.stderr).to_string();
            let cut = |s: String| {
                if s.chars().count() > 40_000 {
                    s.chars().take(40_000).collect::<String>() + "\n…（已截断）"
                } else {
                    s
                }
            };
            Ok(json!({
                "code": o.status.code().unwrap_or(-1),
                "stdout": cut(so),
                "stderr": cut(se),
                "ms": started.elapsed().as_millis() as u64
            }))
        }
    }
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut buf: Vec<u8> = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0;
    for ch in s.bytes() {
        if ch == b'=' || ch == b'\n' || ch == b'\r' {
            continue;
        }
        let v = match ch {
            b'A'..=b'Z' => ch - 65,
            b'a'..=b'z' => ch - 97 + 26,
            b'0'..=b'9' => ch - 48 + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("非法的 base64 内容".into()),
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            buf.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(buf)
}

#[tauri::command]
fn save_b64(dir: String, name: String, data: String) -> Result<String, String> {
    let raw = data.split(',').last().unwrap_or(&data);
    let bytes = b64_decode(raw)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = std::path::Path::new(&dir).join(&name);
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
fn read_b64(path: String) -> Result<String, String> {
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let ext = std::path::Path::new(&path)
        .extension()
        .map(|x| x.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/jpeg",
    };
    Ok(format!("data:{mime};base64,{}", b64_encode(&bytes)))
}

// ---------------- 更新 ----------------

#[tauri::command]
async fn check_updates(shared: State<'_, Shared>) -> Result<updates::UpdateInfo, String> {
    Ok(updates::check(&shared).await)
}

#[tauri::command]
async fn update_llama(app: AppHandle, shared: State<'_, Shared>) -> Result<String, String> {
    oplog::log("更新", "开始更新 llama.cpp 运行库");
    let r = updates::update_llama(app, shared.inner().clone()).await;
    match &r {
        Ok(v) => oplog::log("更新", &format!("llama.cpp 更新完成：{v}")),
        Err(e) => oplog::log("更新", &format!("llama.cpp 更新失败：{e}")),
    }
    r
}

/// 下载 GitHub Release 里的客户端安装包，返回本地路径
#[tauri::command]
async fn download_app_update(
    app: AppHandle,
    shared: State<'_, Shared>,
    url: String,
) -> Result<String, String> {
    oplog::log("更新", "开始下载客户端更新包");
    let r = updates::download_app(&app, shared.inner(), &url).await;
    match &r {
        Ok(p) => oplog::log("更新", &format!("更新包已下载：{p}")),
        Err(e) => oplog::log("更新", &format!("下载更新包失败：{e}")),
    }
    r
}

/// 运行本机找到的 ModelDeck 安装包（静默安装），成功后退出当前进程
#[tauri::command]
fn install_app_update(app: AppHandle, path: String) -> Result<(), String> {
    updates::run_installer(&path)?;
    oplog::log("更新", &format!("安装软件更新 {path}，随后退出"));
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        app.exit(0);
    });
    Ok(())
}

#[tauri::command]
fn open_path(app: AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let settings = Settings::load();
            oplog::log(
                "应用",
                &format!(
                    "启动阿凯AI工具 v{} · 模型目录 {} · 日志 {}",
                    env!("CARGO_PKG_VERSION"),
                    if settings.models_dir.is_empty() { "（未设置）" } else { &settings.models_dir },
                    oplog::path().to_string_lossy()
                ),
            );
            let http = reqwest::Client::builder()
                .timeout(Duration::from_secs(600))
                .build()
                .unwrap_or_default();
            let shared = Shared {
                settings: Arc::new(Mutex::new(settings.clone())),
                service: Arc::new(Mutex::new(None)),
                stats: Arc::new(Mutex::new(HashMap::new())),
                last_used: Arc::new(Mutex::new(HashMap::new())),
                gpu: Arc::new(Mutex::new(monitor::GpuInfo::default())),
                memory: Arc::new(Mutex::new(monitor::MemInfo::default())),
                downloads: Arc::new(Mutex::new(HashMap::new())),
                gateway: Arc::new(Mutex::new(None)),
                cpu: Arc::new(Mutex::new({
                    let (name, cores, threads) = hostinfo::cpu_info();
                    hostinfo::CpuInfo { name, cores, threads, pct: 0.0 }
                })),
                disk: Arc::new(Mutex::new(hostinfo::DiskInfo::default())),
                http,
            };
            app.manage(shared.clone());
            monitor::spawn(app.handle().clone(), shared.clone());

            let sh = shared.clone();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(500)).await;

                // 1) 单端口网关
                let gport = sh.settings.lock().service_port;
                for p in gport..gport.saturating_add(20) {
                    if let Ok(h) = gateway::start(sh.clone(), p).await {
                        let real = h.port;
                        *sh.gateway.lock() = Some(h);
                        let _ = handle.emit("gateway", json!({ "running": true, "port": real }));
                        break;
                    }
                }

                // 2) 模型服务（router）
                if sh.settings.lock().auto_start_service {
                    let rport = sh.settings.lock().router_port;
                    match router::start(sh.clone(), rport).await {
                        Ok(real) => {
                            let _ = handle.emit("service", json!({ "running": true, "port": real }));
                            preload_models(&sh).await;
                        }
                        Err(e) => {
                            let _ = handle.emit("service", json!({ "running": false, "error": e }));
                        }
                    }
                }

                // 3) Ollama
                if sh.settings.lock().auto_start_ollama {
                    let probe_ok = sh
                        .http
                        .get(format!(
                            "{}/api/version",
                            sh.settings.lock().ollama_url.trim_end_matches('/')
                        ))
                        .timeout(Duration::from_millis(800))
                        .send()
                        .await
                        .map(|r| r.status().is_success())
                        .unwrap_or(false);
                    if !probe_ok {
                        if let Some(exe) = discovery::ollama_exe() {
                            let log = std::fs::File::create(config::logs_dir().join("ollama.log"));
                            let mut cmd = std::process::Command::new(exe);
                            cmd.arg("serve");
                            if let Ok(l) = log {
                                if let Ok(l2) = l.try_clone() {
                                    cmd.stdout(std::process::Stdio::from(l));
                                    cmd.stderr(std::process::Stdio::from(l2));
                                }
                            }
                            #[cfg(windows)]
                            {
                                use std::os::windows::process::CommandExt;
                                cmd.creation_flags(0x08000000);
                            }
                            let _ = cmd.spawn();
                        }
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            gen_api_key,
            env_report,
            service_start,
            service_stop,
            service_restart,
            service_state,
            service_log,
            list_models,
            load_model,
            unload_model,
            model_params,
            save_model_params,
            save_launch,
            procs_list,
            proc_kill,
            set_max_loaded,
            lan_ip,
            net_info,
            set_allow_lan,
            gateway_start,
            gateway_stop,
            gateway_state,
            hf_search,
            hf_files,
            ms_search,
            ms_files,
            hf_download,
            download_cancel,
            scan_models_now,
            ensure_ollama,
            release_resources,
            recommend_models,
            test_chat,
            check_updates,
            update_llama,
            download_app_update,
            install_app_update,
            open_path,
            fs_home,
            fs_list,
            fs_read,
            fs_write,
            fs_mkdir,
            fs_open,
            path_exists,
            gguf_peek,
            delete_model_file,
            shell_run,
            save_b64,
            read_b64,
            op_log,
            op_log_read,
            op_log_path,
            op_log_clear
        ])
        .build(tauri::generate_context!())
        .expect("error while building LocModel")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(sh) = app_handle.try_state::<Shared>() {
                    router::stop(&sh);
                }
                oplog::log("应用", "退出阿凯AI工具");
            }
        });
}
