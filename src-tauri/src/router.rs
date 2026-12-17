use crate::{config, discovery, Shared};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub struct Service {
    pub port: u16,
    pub child: Child,
    pub exe: String,
    pub started_at: u64,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub display: String,
    pub status: String,
    pub kind: String,
    pub size_mb: u64,
    pub n_params: u64,
    pub ftype: String,
    pub quant: String,
    pub n_ctx_train: u64,
    pub ctx: u32,
    pub path: String,
    pub child_port: Option<u16>,
    pub vram_mb: u64,
    pub vram_est: bool,
    pub tps: f32,
    pub tokens_total: u64,
}

pub fn exe_path(sh: &Shared) -> Result<PathBuf, String> {
    let s = sh.settings.lock().clone();
    discovery::find_llama_server(&s.llama_server_path, &s.gguf_dirs)
        .ok_or_else(|| "未找到 llama-server.exe，请在设置里指定路径".to_string())
}

/// 生成 router 的 per-model preset：每个 gguf 一个独立 id（文件名去扩展名），
/// 这样同一目录里的多个量化能分别加载，id 也和界面里看到的一致。
pub fn write_presets(sh: &Shared) -> Option<PathBuf> {
    let s = sh.settings.lock().clone();
    let files = discovery::scan_models(&s.gguf_dirs);
    let mut out = String::new();
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    for m in &files {
        if m.name.is_empty() {
            continue;
        }
        let mut id = m.name.clone();
        let mut n = 2;
        while !used.insert(id.to_lowercase()) {
            id = format!("{}-{}", m.name, n);
            n += 1;
        }
        let o = s.overrides.get(&m.name).or_else(|| s.overrides.get(&id));
        out.push_str(&format!("[{id}]\n"));
        out.push_str(&format!("model = {}\n", m.path));
        if let Some(mp) = &m.mmproj {
            out.push_str(&format!("mmproj = {}\n", mp));
        }
        let ctx = o.map(|o| o.ctx).filter(|v| *v > 0).unwrap_or(s.default_ctx);
        out.push_str(&format!("ctx-size = {ctx}\n"));
        let ngl = o.map(|o| o.gpu_layers).filter(|v| *v != 0).unwrap_or(s.gpu_layers);
        out.push_str(&format!("n-gpu-layers = {ngl}\n"));
        out.push_str(&format!("threads = {}\n", s.default_threads));
        out.push_str(&format!("parallel = {}\n", s.default_parallel));
        if let Some(o) = o {
            if !o.alias.trim().is_empty() {
                out.push_str(&format!("alias = {}\n", o.alias.trim()));
            }
            if !o.extra.trim().is_empty() {
                out.push_str(&format!("{}\n", o.extra.trim()));
            }
        }
        out.push('\n');
    }
    if out.trim().is_empty() {
        return None;
    }
    let p = config::data_dir().join("presets.ini");
    let mut f = std::fs::File::create(&p).ok()?;
    f.write_all(out.as_bytes()).ok()?;
    Some(p)
}

pub fn is_running(sh: &Shared) -> bool {
    sh.service.lock().is_some()
}

pub fn stop(sh: &Shared) {
    if let Some(mut svc) = sh.service.lock().take() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = Command::new("taskkill")
                .args(["/PID", &svc.child.id().to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
        let _ = svc.child.kill();
        let _ = svc.child.wait();
    }
}

/// 清掉上次强制退出残留的 router 进程树（命令行里带我们自己的 ModelDeck 运行目录）
pub fn kill_stale(keep_pid: Option<u32>) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Get-CimInstance Win32_Process -Filter \"Name='llama-server.exe'\" | \
            Where-Object {{ $_.CommandLine -like '*\\ModelDeck\\llama\\*' -and $_.ProcessId -ne {} }} | \
            ForEach-Object {{ taskkill /PID $_.ProcessId /T /F | Out-Null }}",
            keep_pid.unwrap_or(0)
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .status();
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// 启动 router 服务：一个进程、一个端口、目录下所有模型按需加载
pub async fn start(sh: Shared, port_hint: u16) -> Result<u16, String> {
    // 前端和后端启动时都会调这里，串行化避免两个 start 互相 kill 掉对方的进程
    let _guard = start_lock().lock().await;
    // 已经在跑而且健康，直接复用，不要重启
    let existing = {
        let g = sh.service.lock();
        g.as_ref().map(|s| s.port)
    };
    if let Some(p) = existing {
        if wait_health(&sh, p, 2).await {
            return Ok(p);
        }
    }
    start_locked(sh, port_hint).await
}

/// 强制重启（改驻留上限、改模型参数时用）
pub async fn restart(sh: Shared, port_hint: u16) -> Result<u16, String> {
    let _guard = start_lock().lock().await;
    start_locked(sh, port_hint).await
}

fn start_lock() -> &'static tokio::sync::Mutex<()> {
    static L: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

async fn start_locked(sh: Shared, port_hint: u16) -> Result<u16, String> {
    stop(&sh);
    kill_stale(None);
    let exe = exe_path(&sh)?;
    let s = sh.settings.lock().clone();
    let preset = write_presets(&sh);

    let log_path = config::logs_dir().join("service.log");
    let log = std::fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;

    let mut last_err = String::new();
    for port in port_hint..port_hint.saturating_add(10) {
        let mut cmd = Command::new(&exe);
        // 有 preset（每个 gguf 一个 id）时就不要再扫目录，否则同一个模型会出现两份
        if preset.is_none() {
            cmd.arg("--models-dir").arg(&s.models_dir);
        }
        cmd.arg("--models-max")
            .arg(s.max_loaded.to_string())
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("-c")
            .arg(s.default_ctx.to_string())
            .arg("-ngl")
            .arg(s.gpu_layers.to_string())
            .arg("-t")
            .arg(s.default_threads.to_string())
            .arg("-np")
            .arg(s.default_parallel.to_string())
            .arg("--no-models-autoload")
            .arg("--log-verbosity")
            .arg("2");
        if let Some(p) = &preset {
            cmd.arg("--models-preset").arg(p);
        }
        cmd.current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
            .stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(log2.try_clone().map_err(|e| e.to_string())?))
            .stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                last_err = format!("启动 llama-server 失败：{e}");
                continue;
            }
        };
        let svc = Service {
            port,
            child,
            exe: exe.to_string_lossy().to_string(),
            started_at: now_ms(),
        };
        *sh.service.lock() = Some(svc);
        // 等端口就绪
        let ok = wait_health(&sh, port, 40).await;
        if ok {
            sh.last_used.lock().clear();
            return Ok(port);
        }
        let tail = tail_service_log(20);
        stop(&sh);
        last_err = format!("服务在端口 {port} 未能就绪。日志尾部：\n{tail}");
    }
    Err(last_err)
}

async fn wait_health(sh: &Shared, port: u16, tries: u32) -> bool {
    for _ in 0..tries {
        if let Ok(r) = sh
            .http
            .get(format!("http://127.0.0.1:{port}/health"))
            .timeout(Duration::from_millis(900))
            .send()
            .await
        {
            if r.status().is_success() {
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    false
}

pub fn tail_service_log(lines: usize) -> String {
    let p = config::logs_dir().join("service.log");
    let t = std::fs::read_to_string(p).unwrap_or_default();
    let v: Vec<&str> = t.lines().collect();
    let start = v.len().saturating_sub(lines);
    v[start..].join("\n")
}

pub async fn raw_models(sh: &Shared) -> Result<Vec<Value>, String> {
    let port = {
        let g = sh.service.lock();
        match g.as_ref() {
            Some(s) => s.port,
            None => return Err("服务未启动".into()),
        }
    };
    let r = sh
        .http
        .get(format!("http://127.0.0.1:{port}/v1/models"))
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("读取模型列表失败：{e}"))?;
    let v: Value = r.json().await.map_err(|e| e.to_string())?;
    Ok(v
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default())
}

fn child_port_of(m: &Value) -> Option<u16> {
    let args = m.get("status")?.get("args")?.as_array()?;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.as_str() == Some("--port") {
            if let Some(p) = it.next().and_then(|x| x.as_str()) {
                return p.parse().ok();
            }
        }
    }
    None
}

fn model_path_of(m: &Value) -> String {
    m.get("meta")
        .and_then(|x| x.get("path"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// 目录里只有一个 gguf 主模型时，目录中的 mmproj 才算它的；
/// 多模型共目录时按目录判会误绑（纯文本模型也变多模态），交给扫描结果决定。
fn lone_dir_mmproj(path: &str) -> bool {
    let p = std::path::Path::new(path);
    let dir = if p.is_dir() {
        p
    } else {
        match p.parent() {
            Some(d) => d,
            None => return false,
        }
    };
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut mains = 0usize;
    let mut has_mm = false;
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n.starts_with("mmproj") {
            has_mm = true;
        } else if n.ends_with(".gguf") {
            mains += 1;
        }
    }
    has_mm && mains <= 1
}

pub async fn models(sh: &Shared) -> Result<Vec<ModelInfo>, String> {
    let raw = raw_models(sh).await?;
    let s = sh.settings.lock().clone();
    let stats = sh.stats.lock().clone();
    // router 只在模型加载后才给出 meta.size，未加载时用本地文件大小兜底
    let mut size_map: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut quant_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    // 扫描结果里顺带记下「同目录有没有 mmproj」和真实文件路径，
    // 这样 presets 里没写 mmproj 的模型也能和「已安装」页用同一个用途，不会一边多模态一边文本
    let mut mm_map: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut path_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    {
        let dirs: Vec<String> = if s.models_dir.trim().is_empty() {
            Vec::new()
        } else {
            vec![s.models_dir.clone()]
        };
        for f in discovery::scan_models(&dirs) {
            let p = std::path::Path::new(&f.path);
            let mut keys: Vec<String> = Vec::new();
            if let Some(parent) = p.parent().and_then(|x| x.file_name()).and_then(|x| x.to_str()) {
                keys.push(parent.to_string());
            }
            if let Some(stem) = p.file_stem().and_then(|x| x.to_str()) {
                keys.push(stem.to_string());
            }
            for k in keys {
                *size_map.entry(k.clone()).or_insert(0) += f.size_mb;
                mm_map.entry(k.clone()).or_insert(f.mmproj.is_some());
                path_map.entry(k.clone()).or_insert_with(|| f.path.clone());
                if !f.quant.is_empty() && f.quant != "未知" {
                    quant_map.entry(k).or_insert_with(|| f.quant.clone());
                }
            }
        }
    }
    let mut out = Vec::new();
    for m in raw {
        let id = m.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        let status = m
            .get("status")
            .and_then(|x| x.get("value"))
            .and_then(|x| x.as_str())
            .unwrap_or("unloaded")
            .to_string();
        let meta = m.get("meta").cloned().unwrap_or(Value::Null);
        let size_b = meta.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
        let mut size_mb = size_b / 1024 / 1024;
        if size_mb == 0 {
            size_mb = *size_map.get(&id).unwrap_or(&0);
        }
        let quant_file = m
            .get("status")
            .and_then(|x| x.get("args"))
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .filter(|x| x.to_lowercase().ends_with(".gguf"))
                    .last()
                    .unwrap_or("")
                    .to_string()
            })
            .unwrap_or_default();
        let quant = {
            let q = if quant_file.is_empty() {
                discovery::quant_from_name(&id)
            } else {
                discovery::quant_from_name(&quant_file)
            };
            if q.is_empty() || q == "未知" {
                quant_map.get(&id).cloned().unwrap_or(q)
            } else {
                q
            }
        };
        let alias = s.alias_for(&id);
        let ctx = s.ctx_for(&id);
        let est = discovery::estimate_vram_mb(size_mb, ctx);
        let st = stats.get(&id).cloned().unwrap_or_default();
        let mut mpath = model_path_of(&m);
        if mpath.is_empty() || !std::path::Path::new(&mpath).exists() {
            if let Some(p) = path_map.get(&id) {
                mpath = p.clone();
            }
        }
        if mpath.is_empty() && !s.models_dir.trim().is_empty() {
            mpath = std::path::Path::new(&s.models_dir)
                .join(&id)
                .to_string_lossy()
                .to_string();
        }
        let has_mm = mm_map
            .get(&id)
            .copied()
            .unwrap_or_else(|| lone_dir_mmproj(&mpath));
        let kind = discovery::kind_of(&id, &mpath, has_mm);
        out.push(ModelInfo {
            display: if alias.is_empty() { id.clone() } else { alias },
            id: id.clone(),
            status: status.clone(),
            kind,
            size_mb,
            n_params: meta.get("n_params").and_then(|x| x.as_u64()).unwrap_or(0),
            ftype: meta.get("ftype").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            n_ctx_train: meta.get("n_ctx_train").and_then(|x| x.as_u64()).unwrap_or(0),
            path: mpath,
            child_port: if status == "loaded" { child_port_of(&m) } else { None },
            vram_mb: est,
            vram_est: true,
            ctx,
            quant,
            tps: st.tps,
            tokens_total: st.tokens_total,
        });
    }
    out.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "loaded" => 0,
            "loading" => 1,
            _ => 2,
        };
        rank(&a.status).cmp(&rank(&b.status)).then(b.size_mb.cmp(&a.size_mb))
    });
    Ok(out)
}

async fn status_of(sh: &Shared, id: &str) -> Option<String> {
    let raw = raw_models(sh).await.ok()?;
    raw.iter()
        .find(|m| m.get("id").and_then(|x| x.as_str()) == Some(id))
        .and_then(|m| m.get("status"))
        .and_then(|s| s.get("value"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

pub async fn unload(sh: &Shared, id: &str) -> Result<(), String> {
    let port = {
        let g = sh.service.lock();
        g.as_ref().map(|s| s.port).ok_or("服务未启动")?
    };
    let r = sh
        .http
        .post(format!("http://127.0.0.1:{port}/models/unload"))
        .json(&json!({ "model": id }))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("卸载失败：{}", r.text().await.unwrap_or_default()));
    }
    sh.stats.lock().remove(id);
    sh.last_used.lock().remove(id);
    Ok(())
}

async fn evict_for(sh: &Shared, keep: &str) -> Result<(), String> {
    let s = sh.settings.lock().clone();
    let max = s.max_loaded.max(1) as usize;
    for _ in 0..8 {
        let list = models(sh).await?;
        let loaded: Vec<&ModelInfo> = list.iter().filter(|m| m.status == "loaded").collect();
        if loaded.len() < max || loaded.iter().any(|m| m.id == keep) {
            return Ok(());
        }
        let victim = {
            let lu = sh.last_used.lock();
            loaded
                .iter()
                .filter(|m| m.id != keep)
                .min_by_key(|m| lu.get(&m.id).copied().unwrap_or(0))
                .map(|m| m.id.clone())
        };
        match victim {
            Some(v) => {
                unload(sh, &v).await?;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            None => return Ok(()),
        }
    }
    Ok(())
}

fn norm(s: &str) -> String {
    s.replace('/', "\\").to_lowercase()
}

/// UI 可能传 router id、别名，也可能传 gguf 的完整路径：都算命中
pub fn matches(m: &ModelInfo, want: &str) -> bool {
    let w = want.trim();
    if w.is_empty() {
        return false;
    }
    if m.id == w || m.display == w {
        return true;
    }
    let wn = norm(w);
    if !m.path.is_empty() && norm(&m.path) == wn {
        return true;
    }
    let base = wn
        .rsplit('\\')
        .next()
        .unwrap_or(&wn)
        .trim_end_matches(".gguf")
        .to_string();
    let id = m.id.to_lowercase();
    id == base
        || id.ends_with(&format!("\\{base}"))
        || id == base.replace('\\', "__")
        || norm(&m.path).ends_with(&format!("\\{base}.gguf"))
}

/// 把任意写法（id / 别名 / 文件路径）解析成 router 里的真实 id
pub async fn find_id(sh: &Shared, want: &str) -> Result<String, String> {
    let list = models(sh).await?;
    list.iter()
        .find(|m| matches(m, want))
        .map(|m| m.id.clone())
        .ok_or_else(|| format!("模型「{want}」不在服务目录中"))
}

/// 加载失败时从 llama-server 日志里捞出真实原因。
/// 之前这里只会猜「可能是显存不足」，实际经常是模型本身的问题（架构不支持、缺参数、
/// 把投机解码的草稿模型当普通模型加载等），猜错会把人带到沟里去。
fn load_failure_reason() -> Option<String> {
    let log = tail_service_log(150);
    let mut best: Option<String> = None;
    let mut fallback: Option<String> = None;
    for line in log.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        // 形如 "[59038] 0.04.635.500 E cmn  common_init_: failed to create context ..."
        let low = l.to_lowercase();
        let is_err = low.contains(" e ") || low.contains("error loading model") || low.contains("out of memory");
        if !is_err {
            continue;
        }
        let msg = match l.find(" E ") {
            Some(pos) => l[pos + 3..].trim(),
            None => l,
        };
        if msg.is_empty() || msg.starts_with("srv    load_model") || msg.contains("exiting due to model loading error") {
            continue;
        }
        // 优先挑能说明根因的那句
        if low.contains("requires") || low.contains("not supported") || low.contains("unknown") || low.contains("out of memory") {
            best = Some(msg.to_string());
        }
        fallback = Some(msg.to_string());
    }
    best.or(fallback).map(|s| {
        let mut t = s.to_string();
        if t.len() > 220 {
            t.truncate(220);
            t.push('…');
        }
        t
    })
}

/// 确保某模型已驻留（必要时按 LRU 腾位置），返回 router 里的真实 id
pub async fn ensure_loaded(sh: &Shared, want: &str) -> Result<String, String> {
    let hit = find_id(sh, want).await?;
    let mut started = false;
    match status_of(sh, &hit).await.as_deref() {
        Some("loaded") => {
            sh.last_used.lock().insert(hit.clone(), now_ms());
            return Ok(hit);
        }
        Some("loading") => { /* 继续等 */ }
        _ => {
            started = true;
            crate::oplog::log("模型", &format!("加载模型 {hit}"));
            evict_for(sh, &hit).await?;
            let port = {
                let g = sh.service.lock();
                g.as_ref().map(|s| s.port).ok_or("服务未启动")?
            };
            let r = sh
                .http
                .post(format!("http://127.0.0.1:{port}/models/load"))
                .json(&json!({ "model": hit }))
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|e| format!("加载请求失败：{e}"))?;
            if !r.status().is_success() {
                let msg = r.text().await.unwrap_or_default();
                // router 正在加载同一个模型时会报错，这种情况继续等就行
                let st = status_of(sh, &hit).await;
                if !matches!(st.as_deref(), Some("loading") | Some("loaded")) {
                    return Err(format!("加载「{hit}」失败：{msg}"));
                }
            }
        }
    }
    // 轮询直到 loaded
    for _ in 0..240 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        match status_of(sh, &hit).await.as_deref() {
            Some("loaded") => {
                sh.last_used.lock().insert(hit.clone(), now_ms());
                if started {
                    crate::oplog::log("模型", &format!("模型 {hit} 已就绪"));
                }
                return Ok(hit);
            }
            Some("unloaded") => {
                let why = load_failure_reason();
                match why {
                    Some(w) => {
                        crate::oplog::log("模型", &format!("加载 {hit} 失败：{w}"));
                        return Err(format!("「{hit}」加载失败：{w}"));
                    }
                    None => {
                        crate::oplog::log("模型", &format!("加载 {hit} 失败：加载后被卸载"));
                        return Err(format!("「{hit}」加载后又被卸载，可能是显存不足"));
                    }
                }
            }
            _ => {}
        }
    }
    crate::oplog::log("模型", &format!("加载 {hit} 超时（120 秒）"));
    Err(format!("「{hit}」加载超时"))
}

/// 本机 llama-server 版本/build
pub fn local_build(sh: &Shared) -> String {
    let Ok(exe) = exe_path(sh) else {
        return String::new();
    };
    let out = Command::new(exe)
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x08000000)
        .output();
    match out {
        Ok(o) => {
            let t = format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            for line in t.lines() {
                if line.contains("build") {
                    return line.trim().to_string();
                }
            }
            t.lines().next().unwrap_or("").to_string()
        }
        Err(_) => String::new(),
    }
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;
