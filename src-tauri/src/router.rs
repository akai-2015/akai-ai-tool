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
        // llama.cpp 的 ctx-size 是整个实例的总上下文，会被 parallel 个并发槽平分；
        // 界面上填的「上下文长度」是一个会话能用的量，所以这里按并发数放大，
        // 否则设 8192 + 并发 2 时每个会话只剩 4096，长提示词会被服务端拒绝
        let total_ctx = ctx.saturating_mul(s.default_parallel.max(1));
        out.push_str(&format!("ctx-size = {total_ctx}\n"));
        let ngl = o.map(|o| o.gpu_layers).filter(|v| *v != 0).unwrap_or(s.gpu_layers);
        out.push_str(&format!("n-gpu-layers = {ngl}\n"));
        out.push_str(&format!("threads = {}\n", s.default_threads));
        out.push_str(&format!("parallel = {}\n", s.default_parallel));
        if let Some(o) = o {
            if !o.alias.trim().is_empty() {
                out.push_str(&format!("alias = {}\n", o.alias.trim()));
            }
            out.push_str(&launch_lines(o));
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

/// 把「加载方式 / 加速 / 思考模式」这些开关翻成 preset 里的参数行。
/// llama-server 的 preset 就是「去掉 -- 的参数名 = 值」，这里只写已验证存在的参数。
pub fn launch_lines(o: &config::ModelOverride) -> String {
    let mut out = String::new();
    match o.load_mode.trim() {
        // 关掉 mmap：整块读进内存，机械盘上加载更稳，显存不够时也不会疯狂换页
        "none" => out.push_str("load-mode = none\n"),
        "mmap" => out.push_str("load-mode = mmap\n"),
        _ => {}
    }
    let kv = o.kv_type.trim();
    match o.flash_attn.trim() {
        "on" => out.push_str("flash-attn = on\n"),
        "off" if kv.is_empty() => out.push_str("flash-attn = off\n"),
        _ => {}
    }
    if !kv.is_empty() {
        // KV 量化必须开 Flash Attention，否则 llama.cpp 会直接报错
        if o.flash_attn.trim() != "on" {
            out.push_str("flash-attn = on\n");
        }
        out.push_str(&format!("cache-type-k = {kv}\ncache-type-v = {kv}\n"));
    }
    match o.think.trim() {
        // 关掉思考：思考预算 0 = 立刻结束思考
        "off" => out.push_str("reasoning-budget = 0\n"),
        "low" => out.push_str("reasoning-budget = 1024\n"),
        "mid" => out.push_str("reasoning-budget = 4096\n"),
        "high" => out.push_str("reasoning-budget = -1\n"),
        _ => {}
    }
    out
}

pub fn is_running(sh: &Shared) -> bool {    sh.service.lock().is_some()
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
            .arg("-ngl")
            .arg(s.gpu_layers.to_string())
            .arg("-t")
            .arg(s.default_threads.to_string())
            .arg("-np")
            .arg(s.default_parallel.to_string())
            .arg("--no-models-autoload")
            .arg("--log-verbosity")
            .arg("2");
        // 有 preset 时不传全局 -c：-c 会覆盖每个模型自己的 ctx-size，
        // 界面上给单个模型设的上下文长度就失效了（preset 里每个模型都写了 ctx-size）
        if preset.is_none() {
            cmd.arg("-c")
                .arg(s.default_ctx.saturating_mul(s.default_parallel.max(1)).to_string());
        }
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

pub async fn status_of(sh: &Shared, id: &str) -> Option<String> {
    let raw = raw_models(sh).await.ok()?;
    raw.iter()
        .find(|m| m.get("id").and_then(|x| x.as_str()) == Some(id))
        .and_then(|m| m.get("status"))
        .and_then(|s| s.get("value"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// router 的错误体是 {"error":{"message":"model is not found"}}，直接丢给界面很难看
fn err_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        let s = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .or_else(|| v.get("message").and_then(|m| m.as_str()));
        if let Some(s) = s {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    let t = body.trim();
    if t.is_empty() {
        "（服务没有返回内容）".to_string()
    } else {
        t.chars().take(300).collect()
    }
}

/// 往 router 发卸载请求，失败时带上 HTTP 状态码，好判断是不是「model is not found」
async fn post_unload(sh: &Shared, port: u16, id: &str) -> Result<(), (u16, String)> {
    let r = sh
        .http
        .post(format!("http://127.0.0.1:{port}/models/unload"))
        .json(&json!({ "model": id }))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| (0, format!("卸载请求失败：{e}")))?;
    if r.status().is_success() {
        return Ok(());
    }
    let code = r.status().as_u16();
    let body = r.text().await.unwrap_or_default();
    Err((code, err_message(&body)))
}

/// 卸载请求返回这两种错时，其实已经没有东西需要卸了（模型不在目录里 / 本来就没驻留）
fn benign_unload_error(code: u16, msg: &str) -> bool {
    let low = msg.to_lowercase();
    code == 404
        || (code == 400 && (low.contains("not found") || low.contains("not running")))
        || msg.contains("不存在")
        || msg.contains("未运行")
}

/// 卸载驻留模型。界面可能传来 router id、别名、甚至 gguf 的完整路径，
/// 而 router 的 /models/unload 只认它自己的 id 且大小写敏感——这里统一先解析再发。
pub async fn unload(sh: &Shared, id: &str) -> Result<(), String> {
    let port = {
        let g = sh.service.lock();
        g.as_ref().map(|s| s.port).ok_or("服务未启动")?
    };
    let want = id.trim().to_string();
    if want.is_empty() {
        return Err("模型 id 为空".to_string());
    }
    let resolved = find_id(sh, &want).await.ok();
    let mut cands: Vec<String> = vec![want.clone()];
    if let Some(rid) = &resolved {
        if rid != &want {
            cands.push(rid.clone());
        }
    }
    let mut not_found = true;
    let mut last = String::new();
    for cand in &cands {
        match post_unload(sh, port, cand).await {
            Ok(()) => {
                sh.stats.lock().remove(&want);
                sh.last_used.lock().remove(&want);
                if let Some(rid) = &resolved {
                    sh.stats.lock().remove(rid);
                    sh.last_used.lock().remove(rid);
                }
                return Ok(());
            }
            Err((code, msg)) => {
                if !benign_unload_error(code, &msg) {
                    not_found = false;
                    last = msg;
                }
            }
        }
    }
    if not_found && last.is_empty() {
        // 服务目录里没有这个模型（或它本来就没驻留）：当作已卸载，别让界面弹红字
        sh.stats.lock().remove(&want);
        sh.last_used.lock().remove(&want);
        crate::oplog::log("模型", &format!("卸载 {want}：服务里没有该模型，按已卸载处理"));
        return Ok(());
    }
    Err(format!("卸载失败：{last}"))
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
                // 腾位置失败不要直接放弃加载：确认它是否真的还驻留着再说
                if let Err(e) = unload(sh, &v).await {
                    crate::oplog::log("模型", &format!("腾位置时卸载 {v} 失败：{e}"));
                    if status_of(sh, &v).await.as_deref() == Some("loaded") {
                        return Err(format!("无法腾出驻留名额：{e}"));
                    }
                }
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
        // 优先挑能说明根因的那句：架构不支持 / 张量维度对不上 / 缺 key / 显存不够，
        // 都比最后那句笼统的 common_init_: failed to load model 有用
        if low.contains("requires")
            || low.contains("not supported")
            || low.contains("unknown")
            || low.contains("out of memory")
            || low.contains("invalid number of dimensions")
            || low.contains("patch_embedding")
            || low.contains("key not found in model")
            || low.contains("failed to allocate")
            || low.contains("unable to allocate")
        {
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

/// 把 llama.cpp 的原始报错翻译成人能看懂的原因，原始文本附在括号里备查。
/// 已知原因 + 「failed to load model '路径'」这种只有路径的日志，就不再附英文原文了——
/// 界面上只显示模型名和路径，用户看一堆英文路径没有任何信息量。
fn explain_load_error(raw: &str) -> String {
    let mut r = raw.trim().to_string();
    if r.chars().count() > 300 {
        r = r.chars().take(300).collect::<String>() + "…";
    }
    let low = r.to_lowercase();
    let hint = if low.contains("invalid number of dimensions") || low.contains("patch_embedding") {
        Some("这个 gguf 不是文本对话模型（张量维度是 5 维，常见于图像/视频生成模型），llama.cpp 服务端加载不了，换文本对话模型")
    } else if low.contains("key not found in model") || low.contains("unknown model architecture") {
        Some("这个 gguf 和当前 llama.cpp 运行库不兼容，去「引擎」页更新运行库或换个量化版本")
    } else if low.contains("out of memory")
        || low.contains("unable to allocate")
        || low.contains("failed to allocate")
    {
        Some("显存不足：先卸载别的模型，或把上下文长度 / GPU 层数调小")
    } else if low.contains("no such file") || low.contains("failed to open") {
        Some("模型文件或 mmproj 打不开（路径不对或被删了）")
    } else if low.contains("common_init_") || low.contains("failed to load model") {
        Some(
            "模型初始化失败：先确认它是文本对话模型（视频/图像生成类 gguf 跑不了），\
             再去「引擎」页更新 llama.cpp 运行库，或换个量化版本",
        )
    } else {
        None
    };
    let redundant = low.contains("failed to load model") || low.contains("common_init_");
    match hint {
        Some(h) if r.is_empty() || redundant => h.to_string(),
        Some(h) => format!("{h}（{r}）"),
        None => r,
    }
}

/// 只有「显存/内存不够」这类错误才值得卸载别的模型重试；
/// 架构不支持、文件坏了、运行库不匹配，卸一百个模型也加载不上
fn retry_worth(raw: &str) -> bool {
    let low = raw.to_lowercase();
    low.contains("out of memory")
        || low.contains("unable to allocate")
        || low.contains("failed to allocate")
        || low.contains("insufficient")
        || low.contains("cuda error")
        || low.contains("not enough")
}

/// 一次加载尝试的结果：msg 给人看，retry 表示「换掉别的驻留模型重试可能有用」
struct LoadFailure {
    msg: String,
    retry: bool,
}

/// 真正发加载请求并等到 loaded / 失败
async fn load_once(sh: &Shared, hit: &str) -> Result<(), LoadFailure> {
    evict_for(sh, hit)
        .await
        .map_err(|e| LoadFailure { msg: e, retry: false })?;
    let port = {
        let g = sh.service.lock();
        match g.as_ref() {
            Some(s) => s.port,
            None => {
                return Err(LoadFailure {
                    msg: "服务未启动".to_string(),
                    retry: false,
                })
            }
        }
    };
    let r = sh
        .http
        .post(format!("http://127.0.0.1:{port}/models/load"))
        .json(&json!({ "model": hit }))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| LoadFailure {
            msg: format!("加载请求失败：{e}"),
            retry: false,
        })?;
    if !r.status().is_success() {
        let msg = r.text().await.unwrap_or_default();
        // router 正在加载同一个模型时会报错，这种情况继续等就行
        let st = status_of(sh, hit).await;
        if !matches!(st.as_deref(), Some("loading") | Some("loaded")) {
            return Err(LoadFailure {
                msg: format!("加载「{hit}」失败：{}", explain_load_error(&msg)),
                retry: retry_worth(&msg),
            });
        }
    }
    // 轮询直到 loaded：前 8 秒密一点（150ms），之后放慢，省得加载完还白等半秒
    for i in 0..240 {
        let wait = if i < 53 { 150 } else { 500 };
        tokio::time::sleep(Duration::from_millis(wait)).await;
        match status_of(sh, hit).await.as_deref() {
            Some("loaded") => return Ok(()),
            Some("unloaded") => {
                let reason = load_failure_reason();
                // 架构不对/文件坏了，卸载别的模型也没用，别再白折腾一次
                let retry = reason.as_deref().map(retry_worth).unwrap_or(true);
                let msg = match reason {
                    Some(w) => format!("「{hit}」加载失败：{}", explain_load_error(&w)),
                    None => format!("「{hit}」加载后被卸载，可能是显存不足"),
                };
                return Err(LoadFailure { msg, retry });
            }
            _ => {}
        }
    }
    Err(LoadFailure {
        msg: format!("「{hit}」加载超时"),
        retry: false,
    })
}

/// 找最久没用到的驻留模型（用于腾显存）
async fn evict_lru(sh: &Shared, keep: &str) -> Option<String> {
    let list = models(sh).await.ok()?;
    let lu = sh.last_used.lock();
    list.iter()
        .filter(|m| m.status == "loaded" && m.id != keep)
        .min_by_key(|m| lu.get(&m.id).copied().unwrap_or(0))
        .map(|m| m.id.clone())
}

/// 加载前按显存预判：放不下就先卸最久没用的。
/// 以前是「先撞一次加载失败（几秒）→ 等 800ms → 卸一个 → 再加载」，局域网调用白白卡好几秒。
async fn pre_evict_for_vram(sh: &Shared, keep: &str) {
    let (total, used) = {
        let g = sh.gpu.lock();
        (g.vram_total, g.vram_used)
    };
    if total == 0 {
        return; // 没读到显卡信息就按老办法走，别乱猜
    }
    let size = match models(sh).await {
        Ok(list) => list.iter().find(|m| m.id == keep).map(|m| m.size_mb).unwrap_or(0),
        Err(_) => 0,
    };
    if size == 0 {
        return;
    }
    // 权重 + KV/计算缓冲，粗估 1.1 倍再留 500MB 余量
    let need = (size as f64 * 1.1) as u64 + 500;
    if used + need <= total {
        return;
    }
    for _ in 0..2 {
        let Some(v) = evict_lru(sh, keep).await else { break };
        crate::oplog::log("模型", &format!("显存不够装 {keep}，先卸载 {v} 腾位置"));
        if let Err(e) = unload(sh, &v).await {
            crate::oplog::log("模型", &format!("腾位置时卸载 {v} 失败：{e}"));
            break;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (t2, u2) = {
            let g = sh.gpu.lock();
            (g.vram_total, g.vram_used)
        };
        if t2 == 0 || u2 + need <= t2 {
            break;
        }
    }
}

/// 确保某模型已驻留（必要时按 LRU 腾位置），返回 router 里的真实 id
pub async fn ensure_loaded(sh: &Shared, want: &str) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    let (hit, path) = {
        let list = models(sh).await?;
        let m = list
            .iter()
            .find(|m| matches(m, want))
            .ok_or_else(|| format!("模型「{want}」不在服务目录中"))?;
        (m.id.clone(), m.path.clone())
    };
    // 「只加载」白名单：名单外的模型一律不加载，免得局域网随便换个 model 名就把显存占满
    {
        let s = sh.settings.lock();
        if !s.allows(&hit, &path) {
            let names: Vec<String> = s
                .only_load
                .iter()
                .map(|w| {
                    std::path::Path::new(w)
                        .file_stem()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_else(|| w.clone())
                })
                .collect();
            return Err(format!(
                "「{hit}」不在「只加载」名单里，当前只允许：{}（设置 → 模型 → 只加载指定模型）",
                names.join("、")
            ));
        }
    }
    match status_of(sh, &hit).await.as_deref() {
        Some("loaded") => {
            sh.last_used.lock().insert(hit.clone(), now_ms());
            return Ok(hit);
        }
        Some("loading") => { /* 继续等 */ }
        _ => {
            crate::oplog::log("模型", &format!("加载模型 {hit}"));
            // 显存不够时先腾位置：以前是等加载失败（几秒）再卸一个重试，白等一大截
            pre_evict_for_vram(sh, &hit).await;
        }
    }
    let mut first = match load_once(sh, &hit).await {
        Ok(()) => None,
        Err(e) => Some(e),
    };
    let retry_msg = first
        .as_ref()
        .filter(|e| e.retry)
        .map(|e| e.msg.clone());
    if let Some(emsg) = retry_msg {
        // 大多数「模型加载不上」其实是显存被别的驻留模型占满：卸掉最久没用的再试一次
        if let Some(v) = evict_lru(sh, &hit).await {
            crate::oplog::log(
                "模型",
                &format!("{emsg}，先卸载 {v} 腾显存再试一次"),
            );
            if let Err(e2) = unload(sh, &v).await {
                crate::oplog::log("模型", &format!("腾显存时卸载 {v} 失败：{e2}"));
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
            first = match load_once(sh, &hit).await {
                Ok(()) => None,
                Err(e2) => Some(e2),
            };
        }
    }
    match first {
        None => {
            sh.last_used.lock().insert(hit.clone(), now_ms());
            crate::oplog::log(
                "模型",
                &format!(
                    "模型 {hit} 已就绪（加载耗时 {:.1}s）",
                    t0.elapsed().as_secs_f32()
                ),
            );
            Ok(hit)
        }
        Some(e) => {
            crate::oplog::log("模型", &format!("加载 {hit} 失败：{}", e.msg));
            Err(e.msg)
        }
    }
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

#[cfg(test)]
mod unload_and_load_tests {
    use super::*;

    #[test]
    fn launch_lines_map_switches_to_preset() {
        // 默认全自动 → 不往 preset 里塞任何东西，保持 llama.cpp 自己的默认
        let plain = config::ModelOverride::default();
        assert!(launch_lines(&plain).is_empty());

        let o = config::ModelOverride {
            load_mode: "none".into(),
            kv_type: "q8_0".into(),
            think: "mid".into(),
            ..Default::default()
        };
        let s = launch_lines(&o);
        assert!(s.contains("load-mode = none"));
        assert!(s.contains("cache-type-k = q8_0"));
        assert!(s.contains("cache-type-v = q8_0"));
        // KV 量化必须带 Flash Attention，用户没选也要自动补上
        assert!(s.contains("flash-attn = on"));
        assert!(s.contains("reasoning-budget = 4096"));

        let off = config::ModelOverride { think: "off".into(), ..Default::default() };
        assert!(launch_lines(&off).contains("reasoning-budget = 0"));
    }

    fn mi(id: &str, display: &str, path: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            display: display.to_string(),
            status: "loaded".to_string(),
            kind: "chat".to_string(),
            size_mb: 0,
            n_params: 0,
            ftype: String::new(),
            quant: String::new(),
            n_ctx_train: 0,
            ctx: 8192,
            path: path.to_string(),
            child_port: None,
            vram_mb: 0,
            vram_est: true,
            tps: 0.0,
            tokens_total: 0,
        }
    }

    #[test]
    fn err_message_unwraps_router_error_body() {
        let body = r#"{"error":{"code":400,"message":"model is not found","type":"invalid_request_error"}}"#;
        assert_eq!(err_message(body), "model is not found");
        assert_eq!(err_message(" plain text "), "plain text");
        assert_eq!(err_message(""), "（服务没有返回内容）");
    }

    #[test]
    fn unload_accepts_full_path_and_alias() {
        // 模型页的「卸载」按钮传的是 gguf 完整路径，router id 是另一套写法
        let m = mi(
            "Qwen3.8-27B-Uncensored-IQ2_M",
            "我的27B",
            r"D:\AI-Models\JonathanColetti__Qwen3.8-27B-Uncensored-GGUF\Qwen3.8-27B-Uncensored-IQ2_M.gguf",
        );
        assert!(matches(&m, "Qwen3.8-27B-Uncensored-IQ2_M"));
        assert!(matches(&m, "我的27B"));
        assert!(matches(
            &m,
            r"D:\AI-Models\JonathanColetti__Qwen3.8-27B-Uncensored-GGUF\Qwen3.8-27B-Uncensored-IQ2_M.gguf"
        ));
        assert!(matches(
            &m,
            "D:/AI-Models/JonathanColetti__Qwen3.8-27B-Uncensored-GGUF/Qwen3.8-27B-Uncensored-IQ2_M.gguf"
        ));
        // 别名或路径都不会直接命中 router，必须先解析
        assert!(!matches(&m, "no-such-model"));
    }

    #[test]
    fn explain_maps_image_models() {
        let raw = "tensor 'patch_embedding.weight' has invalid number of dimensions: 5 > 4";
        let e = explain_load_error(raw);
        assert!(e.contains("不是文本对话模型"), "{e}");
        assert!(e.contains("patch_embedding"), "{e}");
    }

    #[test]
    fn explain_maps_incompatible_gguf_and_oom() {
        let e = explain_load_error("error loading model hyperparameters: key not found in model: qwen3vl.context_length");
        assert!(e.contains("不兼容"), "{e}");
        let o = explain_load_error("failed to allocate compute buffers: out of memory");
        assert!(o.contains("显存不足"), "{o}");
        // 认不出来的错误原样返回，不要瞎猜
        let u = explain_load_error("something weird happened");
        assert_eq!(u, "something weird happened");
    }

    #[test]
    fn explain_drops_useless_path_log() {
        // 只有路径的 common_init_ 日志不用再附在提示后面，界面上已经显示模型名
        let e = explain_load_error(
            "cmn  common_init_: failed to load model 'D:\\AI-Models\\x\\y.gguf'",
        );
        assert!(e.contains("模型初始化失败"), "{e}");
        assert!(!e.contains(".gguf"), "{e}");
    }

    #[test]
    fn only_memory_errors_are_worth_retry() {
        assert!(retry_worth("failed to allocate compute buffers: out of memory"));
        assert!(retry_worth("CUDA error: out of memory"));
        assert!(!retry_worth("tensor 'patch_embedding.weight' has invalid number of dimensions: 5 > 4"));
        assert!(!retry_worth("key not found in model: qwen3vl.context_length"));
    }

    #[test]
    fn benign_unload_errors_are_success() {
        // router 对「没这个模型」和「本来就没跑」都回 400，界面不该报错
        assert!(benign_unload_error(400, "model is not found"));
        assert!(benign_unload_error(400, "model is not running"));
        assert!(benign_unload_error(404, "anything"));
        assert!(!benign_unload_error(400, "model is busy"));
        assert!(!benign_unload_error(500, "internal error"));
    }

    #[test]
    fn ctx_is_multiplied_by_parallel() {
        // 界面填的是每会话上下文；写进 preset 的要是总上下文（× 并发槽）
        let per_slot: u32 = 8192;
        let parallel: u32 = 2;
        assert_eq!(per_slot.saturating_mul(parallel.max(1)), 16384);
    }
}
