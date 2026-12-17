use crate::{discovery, Shared};
use serde::Serialize;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Clone, Serialize)]
pub struct HfRepo {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    pub updated: String,
}

#[derive(Clone, Serialize)]
pub struct HfFile {
    pub path: String,
    pub size: u64,
    pub quant: String,
    pub gb: f64,
    pub verdict: String,
    pub vram_need: u64,
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub async fn search(shared: &Shared, q: &str) -> Result<Vec<HfRepo>, String> {
    let ep = shared.settings.lock().hf_endpoint.trim_end_matches('/').to_string();
    let url = format!(
        "{ep}/api/models?search={}&limit=25&sort=downloads&direction=-1&filter=gguf&expand[]=downloads&expand[]=likes&expand[]=lastModified",
        enc(q)
    );
    let v: serde_json::Value = shared
        .http
        .get(url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("连接 {ep} 失败：{e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(arr) = v.as_array() {
        for m in arr {
            out.push(HfRepo {
                id: m.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                downloads: m.get("downloads").and_then(|x| x.as_u64()).unwrap_or(0),
                likes: m.get("likes").and_then(|x| x.as_u64()).unwrap_or(0),
                updated: m
                    .get("lastModified")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect(),
            });
        }
    }
    Ok(out)
}

pub async fn files(shared: &Shared, repo: &str) -> Result<Vec<HfFile>, String> {
    let ep = shared.settings.lock().hf_endpoint.trim_end_matches('/').to_string();
    let url = format!("{ep}/api/models/{repo}/tree/main?recursive=true");
    let v: serde_json::Value = shared
        .http
        .get(url)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("读取文件列表失败：{e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let total_vram = shared.gpu.lock().vram_total;
    let mut out = Vec::new();
    if let Some(arr) = v.as_array() {
        for f in arr {
            let path = f.get("path").and_then(|x| x.as_str()).unwrap_or("");
            if !path.to_lowercase().ends_with(".gguf") {
                continue;
            }
            let size = f.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            let gb = size as f64 / 1024.0 / 1024.0 / 1024.0;
            let vram_need = discovery::estimate_vram_mb(size / 1024 / 1024, 8192);
            let verdict = if total_vram == 0 {
                "未知".to_string()
            } else if vram_need < total_vram * 9 / 10 {
                "可全量上卡".to_string()
            } else if vram_need < total_vram {
                "勉强可跑".to_string()
            } else {
                "需卸载到内存".to_string()
            };
            out.push(HfFile {
                path: path.to_string(),
                size,
                quant: discovery::quant_from_name(path),
                gb: (gb * 100.0).round() / 100.0,
                verdict,
                vram_need,
            });
        }
    }
    out.sort_by(|a, b| a.size.cmp(&b.size));
    Ok(out)
}

/// 魔搭（ModelScope）：直接按 owner/repo 拉文件清单
/// 魔搭（ModelScope）搜索 GGUF 仓库
/// 魔搭的时间字段是 unix 秒（LastUpdatedTime / CreatedTime），也可能是 ISO 串，统一成 YYYY-MM-DD
fn ms_time(m: &serde_json::Value) -> String {
    for k in ["LastUpdatedTime", "UpdatedAt", "GmtModified", "CreatedTime"] {
        let Some(v) = m.get(k) else { continue };
        if let Some(n) = v.as_i64() {
            if n > 1_000_000_000 {
                return epoch_to_date(n);
            }
        }
        if let Some(s) = v.as_str() {
            if s.len() >= 10 && s.as_bytes()[4] == b'-' {
                return s.chars().take(10).collect();
            }
            if let Ok(n) = s.parse::<i64>() {
                if n > 1_000_000_000 {
                    return epoch_to_date(n);
                }
            }
        }
    }
    String::new()
}

/// unix 秒 → YYYY-MM-DD（UTC，够用）
fn epoch_to_date(sec: i64) -> String {
    let days = sec / 86_400;
    let (mut y, mut d) = (1970i64, days);
    loop {
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let yd = if leap { 366 } else { 365 };
        if d < yd {
            break;
        }
        d -= yd;
        y += 1;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let mdays = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut mo = 0usize;
    while mo < 12 && d >= mdays[mo] as i64 {
        d -= mdays[mo] as i64;
        mo += 1;
    }
    format!("{:04}-{:02}-{:02}", y, mo + 1, d + 1)
}

pub async fn ms_search(shared: &Shared, q: &str) -> Result<Vec<HfRepo>, String> {    let body = serde_json::json!({
        "PageSize": 24,
        "PageNumber": 1,
        "SortBy": "Default",
        "Target": "",
        "SingleCriterion": [],
        "Criterion": [],
        "Name": q
    });
    let v: serde_json::Value = shared
        .http
        .put("https://modelscope.cn/api/v1/dolphin/models")
        .header("User-Agent", "LocModel")
        .json(&body)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("连接魔搭失败：{e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let mut out: Vec<HfRepo> = Vec::new();
    if let Some(arr) = v
        .get("Data")
        .and_then(|d| d.get("Model"))
        .and_then(|m| m.get("Models"))
        .and_then(|x| x.as_array())
    {
        for m in arr {
            let owner = m.get("Path").and_then(|x| x.as_str()).unwrap_or("");
            let name = m.get("Name").and_then(|x| x.as_str()).unwrap_or("");
            if owner.is_empty() || name.is_empty() {
                continue;
            }
            let libs = m
                .get("Libraries")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            if !libs.is_empty() && !libs.to_lowercase().contains("gguf") {
                continue;
            }
            out.push(HfRepo {
                id: format!("{owner}/{name}"),
                downloads: m
                    .get("Downloads")
                    .and_then(|x| x.as_u64())
                    .or_else(|| m.get("Downloads").and_then(|x| x.as_str()).and_then(|s| s.parse().ok()))
                    .unwrap_or(0),
                likes: m
                    .get("Stars")
                    .and_then(|x| x.as_u64())
                    .or_else(|| m.get("Stars").and_then(|x| x.as_str()).and_then(|s| s.parse().ok()))
                    .unwrap_or(0),
                updated: ms_time(&m),
            });
        }
    }
    Ok(out)
}

pub async fn ms_files(shared: &Shared, repo: &str) -> Result<Vec<HfFile>, String> {
    let repo = repo.trim().trim_matches('/');
    if !repo.contains('/') {
        return Err("魔搭仓库要写成 owner/repo，例如 Qwen/Qwen2.5-7B-Instruct-GGUF".into());
    }
    let url = format!("https://modelscope.cn/api/v1/models/{repo}/repo/files?Revision=master&Recursive=true");
    let v: serde_json::Value = shared
        .http
        .get(url)
        .header("User-Agent", "ModelDeck")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("连接魔搭失败：{e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let total_vram = shared.gpu.lock().vram_total;
    let mut out = Vec::new();
    if let Some(arr) = v.get("Data").and_then(|d| d.get("Files")).and_then(|f| f.as_array()) {
        for f in arr {
            let path = f.get("Path").and_then(|x| x.as_str()).unwrap_or("");
            let typ = f.get("Type").and_then(|x| x.as_str()).unwrap_or("");
            if typ != "blob" || !path.to_lowercase().ends_with(".gguf") {
                continue;
            }
            let size = f.get("Size").and_then(|x| x.as_u64()).unwrap_or(0);
            let gb = size as f64 / 1024.0 / 1024.0 / 1024.0;
            let vram_need = discovery::estimate_vram_mb(size / 1024 / 1024, 8192);
            let verdict = if total_vram == 0 {
                "未知".to_string()
            } else if vram_need < total_vram * 9 / 10 {
                "可全量上卡".to_string()
            } else if vram_need < total_vram {
                "勉强可跑".to_string()
            } else {
                "需卸载到内存".to_string()
            };
            out.push(HfFile {
                path: path.to_string(),
                size,
                quant: discovery::quant_from_name(path),
                gb: (gb * 100.0).round() / 100.0,
                verdict,
                vram_need,
            });
        }
    }
    out.sort_by(|a, b| a.size.cmp(&b.size));
    Ok(out)
}

fn dest_for(shared: &Shared, repo: &str, file: &str) -> PathBuf {
    let base = PathBuf::from(shared.settings.lock().model_dir.clone());
    let dir = base.join(repo.replace('/', "__"));
    let _ = std::fs::create_dir_all(&dir);
    dir.join(PathBuf::from(file).file_name().unwrap_or_default())
}

pub fn spawn_download(
    app: AppHandle,
    shared: Shared,
    repo: String,
    file: String,
    source: String,
) -> Result<String, String> {
    let key = format!("{repo}::{file}");
    {
        let mut d = shared.downloads.lock();
        if let Some(flag) = d.get(&key) {
            if !flag.load(Ordering::Relaxed) {
                return Err("该文件正在下载中".into());
            }
        }
        d.insert(key.clone(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
    }
    let cancel = shared.downloads.lock().get(&key).cloned().unwrap();

    let ep = shared.settings.lock().hf_endpoint.trim_end_matches('/').to_string();
    let dest = dest_for(&shared, &repo, &file);
    let cli = shared.http.clone();
    let key2 = key.clone();
    let app2 = app.clone();
    let is_ms = source == "ms";

    tauri::async_runtime::spawn(async move {
        let part = dest.with_extension("part");
        let emit = |st: &str, done: u64, total: u64, speed: f64, msg: &str| {
            // 只记终态，进度中间态不刷日志
            match st {
                "完成" => crate::oplog::log(
                    "下载",
                    &format!("下载完成 {repo} / {file}（{} MB）", done / 1048576),
                ),
                "失败" => {
                    crate::oplog::log("下载", &format!("下载失败 {repo} / {file}：{msg}"))
                }
                "已暂停" => crate::oplog::log(
                    "下载",
                    &format!("下载暂停 {repo} / {file}（已下 {} MB）", done / 1048576),
                ),
                _ => {}
            }
            let pct = if total > 0 { (done as f64 / total as f64 * 100.0) as u32 } else { 0 };
            let _ = app2.emit(
                "download",
                json!({ "key": key2, "status": st, "done": done, "total": total,
                        "pct": pct, "speed": speed, "path": dest.to_string_lossy(), "msg": msg }),
            );
        };

        // 断点续传：已有 .part 就带上 Range 接着下
        let mut have: u64 = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let url = if is_ms {
            format!(
                "https://modelscope.cn/api/v1/models/{repo}/repo?Revision=master&FilePath={}",
                enc(&file)
            )
        } else {
            format!("{ep}/{repo}/resolve/main/{}?download=true", file)
        };
        emit(if have > 0 { "续传中" } else { "连接中" }, have, 0, 0.0, "");

        let mut req = cli.get(&url).header("User-Agent", "ModelDeck");
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let resp = match req.send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                emit("失败", 0, 0, 0.0, &format!("HTTP {}", r.status()));
                return;
            }
            Err(e) => {
                emit("失败", 0, 0, 0.0, &format!("{e}"));
                return;
            }
        };
        let resumed = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        if !resumed {
            have = 0;
        }
        let len = resp.content_length().unwrap_or(0);
        let total = if resumed { have + len } else { len };
        let mut f = if resumed {
            std::fs::OpenOptions::new().append(true).open(&part)
        } else {
            std::fs::File::create(&part)
        };
        let mut f = match f {
            Ok(f) => f,
            Err(e) => {
                emit("失败", 0, 0, 0.0, &format!("写入失败：{e}"));
                return;
            }
        };
        let mut done: u64 = have;
        let mut last = Instant::now();
        let mut last_bytes: u64 = done;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                // 保留 .part，下次点下载自动续传
                emit("已暂停", done, total, 0.0, "已保留断点，再次点击可继续");
                return;
            }
            match chunk {
                Ok(b) => {
                    if f.write_all(&b).is_err() {
                        emit("失败", done, total, 0.0, "磁盘写入失败");
                        return;
                    }
                    done += b.len() as u64;
                    if last.elapsed() > Duration::from_millis(500) {
                        let speed = (done.saturating_sub(last_bytes)) as f64 / last.elapsed().as_secs_f64();
                        emit("下载中", done, total, speed, "");
                        last = Instant::now();
                        last_bytes = done;
                    }
                }
                Err(e) => {
                    // 网络断了也保留断点
                    emit("失败", done, total, 0.0, &format!("{e}（已保留断点）"));
                    return;
                }
            }
        }
        drop(f);
        if let Err(e) = std::fs::rename(&part, &dest) {
            emit("失败", done, total, 0.0, &format!("重命名失败：{e}"));
            return;
        }
        emit("完成", done, total, 0.0, "");
    });

    Ok(key)
}

use futures_util::StreamExt;
