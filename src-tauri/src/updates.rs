use crate::{config, router, Shared};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

const REPO: &str = "ggml-org/llama.cpp";

#[derive(Clone, Serialize, Default)]
pub struct UpdateInfo {
    pub llama_current: String,
    pub llama_build: u32,
    pub llama_latest: String,
    pub llama_build_latest: u32,
    pub llama_has_update: bool,
    pub llama_date: String,
    pub app_current: String,
    pub app_latest: String,
    pub app_has_update: bool,
    pub app_url: String,
    pub notes: String,
    pub error: String,
    pub checked_at: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn local_build_num(sh: &Shared) -> (String, u32) {
    let s = router::local_build(sh);
    let lower = s.to_lowercase();
    if let Some(idx) = lower.find("build ") {
        let rest = &lower[idx + 6..];
        let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = num.parse::<u32>() {
            return (s, n);
        }
    }
    (s, 0)
}

fn tag_build(tag: &str) -> u32 {
    tag.trim_start_matches('b').parse().unwrap_or(0)
}

/// "2025-12-13T12:34:56Z" -> epoch 秒
fn iso_to_epoch(s: &str) -> Option<i64> {
    if s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let mo: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let mi: i64 = s.get(14..16)?.parse().ok()?;
    let se: i64 = s.get(17..19)?.parse().ok()?;
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se)
}

/// 本地 llama-server.exe 的修改时间（下载/拷入时间），用于和 release 发布时间比较
fn local_exe_epoch(sh: &Shared) -> Option<u64> {
    let p = router::exe_path(sh).ok()?;
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?;
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// 带二进制的「构建版」release（标签形如 b13171）。
/// 里程碑版本 v1.x.x 往往只有一个 nightly-tag.txt，没有 Windows 包，所以更新必须走构建版。
async fn build_release(sh: &Shared) -> Result<Value, String> {
    let r = sh
        .http
        .get(format!(
            "https://api.github.com/repos/{REPO}/releases?per_page=20"
        ))
        .header("User-Agent", "ModelDeck")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("访问 GitHub 失败：{e}"))?;
    if !r.status().is_success() {
        return Err(format!("GitHub 返回 HTTP {}", r.status()));
    }
    let list = r.json::<Vec<Value>>().await.map_err(|e| e.to_string())?;
    for rel in list {
        let has_win = rel
            .get("assets")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter().any(|x| {
                    let n = x.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    n.starts_with("llama-b") && n.contains("bin-win")
                })
            })
            .unwrap_or(false);
        if has_win {
            return Ok(rel);
        }
    }
    Err("官方最近 20 个 release 里没找到带 Windows 二进制的构建".into())
}

async fn gh_release(sh: &Shared) -> Result<Value, String> {
    let r = sh
        .http
        .get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("User-Agent", "ModelDeck")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("访问 GitHub 失败：{e}"))?;
    if !r.status().is_success() {
        return Err(format!("GitHub 返回 HTTP {}", r.status()));
    }
    r.json::<Value>().await.map_err(|e| e.to_string())
}

pub async fn check(sh: &Shared) -> UpdateInfo {
    let mut info = UpdateInfo {
        app_current: env!("CARGO_PKG_VERSION").to_string(),
        checked_at: now(),
        ..Default::default()
    };
    let (cur, cur_build) = local_build_num(sh);
    info.llama_current = cur;
    info.llama_build = cur_build;

    // llama.cpp：里程碑版本只作展示，真正的二进制在「构建版」release 里
    let milestone = gh_release(sh).await.ok();
    let milestone_tag = milestone
        .as_ref()
        .and_then(|v| v.get("tag_name"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    match build_release(sh).await {
        Ok(v) => {
            let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let bnum = tag_build(&tag);
            info.llama_build_latest = bnum;
            info.llama_latest = if milestone_tag.is_empty() {
                format!("{tag}（构建 {bnum}）")
            } else {
                format!("{milestone_tag}（构建 {tag}）")
            };
            let published = v
                .get("published_at")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(ep) = iso_to_epoch(&published) {
                info.llama_date = published.get(0..10).unwrap_or("").to_string();
                let mut has = bnum > 0 && cur_build > 0 && bnum > cur_build;
                if !has && cur_build == 0 {
                    // 本地读不到 build 号时退化为比时间：官方构建比本地 exe 新一天以上
                    if let Some(local) = local_exe_epoch(sh) {
                        has = ep as u64 > local + 86_400;
                    }
                }
                info.llama_has_update = has;
            } else {
                info.llama_has_update = bnum > 0 && cur_build > 0 && bnum > cur_build;
            }
        }
        Err(e) => info.error = e,
    }

    // 软件自身更新：优先 GitHub Releases，再看自定义 JSON 源，最后兜底本机安装包
    let repo = sh.settings.lock().update_repo.trim().to_string();
    let mut repo_failed = false;
    if !repo.is_empty() {
        ulog(&format!("检查客户端更新：{repo}"));
        match github_latest(sh, &repo).await {
            Ok((ver, url, notes)) => {
                info.app_latest = ver;
                info.app_url = url;
                info.notes = notes;
                info.app_has_update = ver_gt(&info.app_latest, &info.app_current);
                ulog(&format!(
                    "GitHub latest = {}，安装包 = {}",
                    info.app_latest,
                    if info.app_url.is_empty() { "（无）" } else { info.app_url.as_str() }
                ));
                if info.app_has_update && info.app_url.is_empty() {
                    info.error = format!("{repo} 的 Release 没有可用的安装包附件（要 .exe 或 .msi）");
                }
            }
            Err(e) => {
                // 仓库填了但拉不到：直接报错，别退化成“扫本机安装包”，否则会拿别的产品的包当更新
                ulog(&format!("GitHub 检查失败：{e}"));
                repo_failed = true;
                if info.error.is_empty() {
                    info.error = e;
                }
            }
        }
    }
    let feed = sh.settings.lock().update_feed.trim().to_string();
    if !feed.is_empty() && info.app_latest.is_empty() {
        if let Ok(r) = sh
            .http
            .get(&feed)
            .header("User-Agent", "ModelDeck")
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            if let Ok(v) = r.json::<Value>().await {
                info.app_latest = v.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
                info.app_url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
                info.notes = v.get("notes").and_then(|x| x.as_str()).unwrap_or("").to_string();
                info.app_has_update = ver_gt(&info.app_latest, &info.app_current);
            }
        }
    }
    if !info.app_has_update && !repo_failed {
        if let Some((ver, path)) = scan_local_installer(sh) {
            if ver_gt(&ver, &info.app_current) {
                info.app_latest = ver.clone();
                info.app_url = path.clone();
                info.notes = format!("本机安装包：{path}");
                info.app_has_update = true;
            } else if info.app_latest.is_empty() {
                info.app_latest = format!("{ver}（本机安装包，不高于当前）");
            }
        }
    }
    info
}

/// 读 GitHub Releases 的 latest：返回 (版本号, 安装包地址, 更新说明)
async fn github_latest(sh: &Shared, repo: &str) -> Result<(String, String, String), String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let r = sh
        .http
        .get(&url)
        .header("User-Agent", "akai-ai-tool")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("连不上 GitHub：{e}"))?;
    if !r.status().is_success() {
        return Err(format!(
            "GitHub 返回 HTTP {}（仓库要公开、名称要写成 owner/repo）",
            r.status()
        ));
    }
    let v: Value = r.json().await.map_err(|e| format!("GitHub 返回的不是 JSON：{e}"))?;
    parse_release(&v)
}

/// 从 releases/latest 的 JSON 里取 (版本号, 安装包地址, 更新说明)
fn parse_release(v: &Value) -> Result<(String, String, String), String> {
    let ver = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    if ver.is_empty() {
        return Err("Release 里没有 tag 版本号".into());
    }
    let notes = v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let assets: Vec<(String, String)> = v
        .get("assets")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let n = a.get("name")?.as_str()?.to_string();
                    let u = a.get("browser_download_url")?.as_str()?.to_string();
                    Some((n, u))
                })
                .collect()
        })
        .unwrap_or_default();
    let pick = assets
        .iter()
        .find(|(n, _)| {
            let l = n.to_lowercase();
            l.ends_with(".exe") && l.contains("setup") && (l.contains("x64") || l.contains("amd64"))
        })
        .or_else(|| {
            assets.iter().find(|(n, _)| {
                let l = n.to_lowercase();
                l.ends_with(".exe") && l.contains("setup")
            })
        })
        .or_else(|| assets.iter().find(|(n, _)| n.to_lowercase().ends_with(".msi")))
        .or_else(|| {
            // 只有一个 exe 附件时直接用它（不少仓库就叫 OnlyIT.exe 这种）
            let exes: Vec<&(String, String)> =
                assets.iter().filter(|(n, _)| n.to_lowercase().ends_with(".exe")).collect();
            if exes.len() == 1 {
                Some(exes[0])
            } else {
                None
            }
        });
    let pkg = pick.map(|(_, u)| u.clone()).unwrap_or_default();
    Ok((ver, pkg, notes))
}

/// 版本号比较：1.2.10 > 1.2.9
fn ver_gt(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim()
            .trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|x| !x.is_empty())
            .map(|x| x.parse::<u32>().unwrap_or(0))
            .collect()
    };
    let (va, vb) = (parse(a), parse(b));
    if va.is_empty() {
        return false;
    }
    for i in 0..va.len().max(vb.len()) {
        let x = *va.get(i).unwrap_or(&0);
        let y = *vb.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// 安装包文件名前缀（productName 不同，Tauri 生成的包名也不同）
/// 注意：不要放 locmodel —— D 盘那个 LocModel 3.x 是另一个程序，会把它的包当成我们的更新
fn installer_prefix_ok(lower: &str) -> bool {
    lower.starts_with("modeldeck_") || lower.starts_with("阿凯") || lower.starts_with("akai")
}

/// 在常见目录里找 <产品名>_<ver>_x64-setup.exe，返回版本与路径
pub fn scan_local_installer(sh: &Shared) -> Option<(String, String)> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.to_path_buf());
        }
    }
    if let Ok(up) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(&up).join("Downloads"));
    }
    dirs.push(config::data_dir().join("updates"));
    let dl = sh.settings.lock().model_dir.clone();
    if !dl.trim().is_empty() {
        dirs.push(PathBuf::from(&dl).join("updates"));
    }
    let mut best: Option<(String, String)> = None;
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if !installer_prefix_ok(&lower) || !lower.ends_with("setup.exe") {
                continue;
            }
            // 版本号排除最后一个 '_' 前的产品名后，取仍保留下划线的一段，如 1.0.0_x64
            let tail = match name.find('_') {
                Some(i) => &name[i + 1..],
                None => continue,
            };
            let ver = tail
                .split('_')
                .next()
                .unwrap_or("")
                .trim_end_matches("-setup")
                .to_string();
            if ver.is_empty() {
                continue;
            }
            let path = e.path().to_string_lossy().to_string();
            if best.as_ref().map(|(v, _)| ver_gt(&ver, v)).unwrap_or(true) {
                best = Some((ver, path));
            }
        }
    }
    best
}

/// 静默拉起本机安装包，然后退出当前程序
pub fn run_installer(path: &str) -> Result<(), String> {
    if !std::path::Path::new(path).is_file() {
        return Err(format!("安装包不存在：{path}"));
    }
    let lower = path.to_lowercase();
    let name_ok = lower.ends_with(".exe");
    let ours = lower.contains("modeldeck")
        || lower.contains("阿凯")
        || lower.contains("akai")
        || std::path::Path::new(path).starts_with(config::data_dir().join("updates"));
    if !name_ok || !ours {
        return Err("只允许运行本工具自己的安装包".into());
    }
    std::process::Command::new(path)
        .arg("/S")
        .spawn()
        .map_err(|e| format!("启动安装包失败：{e}"))?;
    Ok(())
}

/// 更新过程的流水账，失败时可以直接看 logs\update.log
pub fn ulog(msg: &str) {
    let p = config::logs_dir().join("update.log");
    let ts = {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        now
    };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

/// 先直连，再走镜像（国内直连 release-assets 常被卡住）
async fn download(app: &AppHandle, cli: &reqwest::Client, url: &str, dest: &PathBuf) -> Result<(), String> {
    let mut tries: Vec<String> = vec![url.to_string()];
    tries.push(format!("https://gh-proxy.com/{url}"));
    tries.push(format!("https://ghfast.top/{url}"));
    let mut last = String::new();
    for (i, u) in tries.iter().enumerate() {
        ulog(&format!("下载尝试 #{} {u}", i + 1));
        match download_one(app, cli, u, dest).await {
            Ok(()) => {
                ulog("下载完成");
                return Ok(());
            }
            Err(e) => {
                ulog(&format!("失败：{e}"));
                last = e;
                let _ = std::fs::remove_file(dest);
            }
        }
    }
    Err(format!("下载失败（直连与镜像都试过了）：{last}"))
}

async fn download_one(app: &AppHandle, cli: &reqwest::Client, url: &str, dest: &PathBuf) -> Result<(), String> {
    let r = cli
        .get(url)
        .header("User-Agent", "ModelDeck")
        .timeout(Duration::from_secs(3600))
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status()));
    }
    let total = r.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut done: u64 = 0;
    let mut last = 0u64;
    let mut s = r.bytes_stream();
    while let Some(chunk) = s.next().await {
        let c = chunk.map_err(|e| format!("传输中断：{e}"))?;
        file.write_all(&c).map_err(|e| e.to_string())?;
        done += c.len() as u64;
        if done - last > 4 * 1024 * 1024 {
            last = done;
            let _ = app.emit(
                "update",
                json!({ "pct": if total > 0 { done * 100 / total } else { 0 }, "done": done, "total": total }),
            );
        }
    }
    if total > 0 && done < total {
        return Err(format!("下载不完整：{done}/{total} 字节"));
    }
    Ok(())
}

/// 把 GitHub Release 里的安装包下到 updates 目录，返回本地路径
pub async fn download_app(app: &AppHandle, sh: &Shared, url: &str) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("没有安装包地址：先在设置里填升级源仓库并检查更新".into());
    }
    let raw = url.split('?').next().unwrap_or(url);
    let name = raw.rsplit('/').next().unwrap_or("").replace("%20", " ");
    let name: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    let name = if name.trim().is_empty() { "setup.exe".to_string() } else { name };
    let dir = config::data_dir().join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    let dest = dir.join(&name);
    ulog(&format!("下载客户端更新：{url} -> {}", dest.display()));
    download(app, &sh.http, url, &dest).await?;
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    if size < 1024 * 1024 {
        let _ = std::fs::remove_file(&dest);
        return Err(format!("下载到的文件只有 {size} 字节，不像安装包，已删除"));
    }
    ulog(&format!("客户端更新包已就绪：{}（{size} 字节）", dest.display()));
    Ok(dest.to_string_lossy().to_string())
}

fn extract(zip: &PathBuf, dest: &PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new("tar");
    c.arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(dest)
        .stdin(std::process::Stdio::null());
    // Windows: 隐藏控制台窗口，避免解压时闪黑框
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let out = c
        .output()
        .map_err(|e| format!("解压失败：{e}"))?;
    if !out.status.success() {
        return Err(format!(
            "解压失败：{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

/// 从构建版资产里挑主包：优先 CUDA 13.x x64，其次 CUDA 12.x x64，再退 Vulkan / CPU
fn pick_win_pkg(assets: &[Value]) -> Option<(String, String)> {
    let mut cands: Vec<(String, String)> = Vec::new();
    for a in assets {
        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        // 只要 llama-bXXXXX-bin-win-*，排除 cudart-* 和 arm64
        if name.starts_with("llama-b") && name.contains("bin-win-") && !name.contains("arm64") {
            cands.push((name.to_string(), url.to_string()));
        }
    }
    let rank = |n: &str| -> u8 {
        if n.contains("bin-win-cuda-13") {
            0
        } else if n.contains("bin-win-cuda-12") {
            1
        } else if n.contains("bin-win-cuda") {
            2
        } else if n.contains("bin-win-vulkan") {
            3
        } else if n.contains("bin-win-cpu") {
            4
        } else {
            9
        }
    };
    cands.sort_by_key(|(n, _)| rank(n));
    cands.into_iter().next()
}

/// 匹配主包 CUDA 大版本对应的运行时包（cudart）
fn pick_cudart(assets: &[Value], main_name: &str) -> Option<(String, String)> {
    let want13 = main_name.contains("cuda-13");
    for a in assets {
        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if !name.starts_with("cudart-llama-bin-win-cuda") || name.contains("arm64") {
            continue;
        }
        let is13 = name.contains("cuda-13");
        if is13 == want13 {
            let url = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            return Some((name.to_string(), url));
        }
    }
    None
}

/// 下载并切换到最新 llama.cpp 构建，然后重启服务
pub async fn update_llama(app: AppHandle, sh: Shared) -> Result<String, String> {
    ulog("=== 开始更新 llama.cpp ===");
    let rel = build_release(&sh).await?;
    let tag = rel
        .get("tag_name")
        .and_then(|x| x.as_str())
        .ok_or("release 缺少 tag")?
        .to_string();
    ulog(&format!("目标构建 {tag}"));
    let assets = rel
        .get("assets")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();

    let (llama_name, llama_url) =
        pick_win_pkg(&assets).ok_or("该构建没有 Windows x64 二进制包")?;
    let cudart = pick_cudart(&assets, &llama_name);
    ulog(&format!("主包 {llama_name}"));
    ulog(&format!(
        "CUDA 运行时 {}",
        cudart.as_ref().map(|(n, _)| n.as_str()).unwrap_or("(无)")
    ));

    let base = config::data_dir().join("llama").join(&tag);
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let tmp = config::data_dir().join("updates");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    let zip1 = tmp.join(&llama_name);
    download(&app, &sh.http, &llama_url, &zip1).await?;
    ulog("解压主包");
    extract(&zip1, &base)?;
    if let Some((cn, cu)) = cudart {
        let zip2 = tmp.join(&cn);
        download(&app, &sh.http, &cu, &zip2).await?;
        ulog("解压 CUDA 运行时");
        extract(&zip2, &base)?;
    }
    let exe = base.join("llama-server.exe");
    if !exe.is_file() {
        return Err("解压后没找到 llama-server.exe".into());
    }
    let old_path = sh.settings.lock().llama_server_path.clone();
    {
        let mut s = sh.settings.lock();
        s.llama_server_path = exe.to_string_lossy().to_string();
        s.save()?;
    }
    ulog(&format!("切换到 {}", exe.display()));
    let port = sh.settings.lock().router_port;
    match router::start(sh.clone(), port).await {
        Ok(_) => {
            ulog("新版本已就绪");
            let _ = app.emit("update", json!({ "pct": 100, "done": 1, "total": 1 }));
            Ok(format!("已更新到 {tag} 并重启服务"))
        }
        Err(e) => {
            // 新版本起不来就回滚到原来的 llama.cpp，别把可用服务弄坏
            ulog(&format!("新版本启动失败，回滚：{e}"));
            {
                let mut s = sh.settings.lock();
                s.llama_server_path = old_path;
                let _ = s.save();
            }
            let _ = router::start(sh.clone(), port).await;
            Err(format!("新版本启动失败，已回滚到原版本。原因：{e}"))
        }
    }
}

#[cfg(test)]
mod client_update_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tauri_nsis_asset_is_picked() {
        let v = json!({
            "tag_name": "v1.1.0",
            "body": "修了几个问题",
            "assets": [
                {"name": "阿凯AI工具_1.1.0_x64-setup.exe", "browser_download_url": "https://example.com/a.exe"},
                {"name": "source.zip", "browser_download_url": "https://example.com/b.zip"}
            ]
        });
        let (ver, url, notes) = parse_release(&v).unwrap();
        assert_eq!(ver, "1.1.0");
        assert_eq!(url, "https://example.com/a.exe");
        assert_eq!(notes, "修了几个问题");
    }

    #[test]
    fn single_exe_asset_is_picked() {
        let v = json!({
            "tag_name": "1.8.0",
            "assets": [
                {"name": "notes.md", "browser_download_url": "https://example.com/n.md"},
                {"name": "OnlyIT.exe", "browser_download_url": "https://example.com/o.exe"},
                {"name": "source.zip", "browser_download_url": "https://example.com/s.zip"}
            ]
        });
        let (ver, url, _) = parse_release(&v).unwrap();
        assert_eq!(ver, "1.8.0");
        assert_eq!(url, "https://example.com/o.exe");
    }

    #[test]
    fn msi_fallback_and_missing_tag() {
        let v = json!({
            "tag_name": "v2.0.0",
            "assets": [{"name": "app_x64.msi", "browser_download_url": "https://example.com/a.msi"}]
        });
        assert_eq!(parse_release(&v).unwrap().1, "https://example.com/a.msi");
        let bad = json!({"tag_name": "", "assets": []});
        assert!(parse_release(&bad).is_err());
    }

    #[test]
    fn version_compare() {
        assert!(ver_gt("1.10.0", "1.9.9"));
        assert!(!ver_gt("1.0.0", "1.0.0"));
        assert!(ver_gt("v1.2.0", "1.1.9"));
    }

    #[test]
    fn installer_names_accepted() {
        assert!(installer_prefix_ok("阿凯ai工具_1.0.0_x64-setup.exe"));
        assert!(installer_prefix_ok("modeldeck_0.2.0_x64-setup.exe"));
        assert!(!installer_prefix_ok("other_app_1.0.0_setup.exe"));
    }
}
