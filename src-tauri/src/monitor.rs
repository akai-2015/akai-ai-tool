use crate::{router, Shared};
use serde::Serialize;
use serde_json::json;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Clone, Serialize, Default)]
pub struct GpuInfo {
    pub name: String,
    pub vram_total: u64,
    pub vram_used: u64,
    pub util: u32,
    pub temp: u32,
    pub power: f32,
    pub power_limit: f32,
    pub available: bool,
}

#[derive(Clone, Serialize, Default)]
pub struct MemInfo {
    pub total_mb: u64,
    pub used_mb: u64,
    pub avail_mb: u64,
    pub pct: f32,
}

#[cfg(windows)]
pub fn memory() -> MemInfo {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut st: MEMORYSTATUSEX = std::mem::zeroed();
        st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut st) != 0 {
            let total = st.ullTotalPhys / 1024 / 1024;
            let avail = st.ullAvailPhys / 1024 / 1024;
            return MemInfo {
                total_mb: total,
                used_mb: total.saturating_sub(avail),
                avail_mb: avail,
                pct: st.dwMemoryLoad as f32,
            };
        }
    }
    MemInfo::default()
}

#[cfg(not(windows))]
pub fn memory() -> MemInfo {
    MemInfo::default()
}

async fn nvidia(args: &[&str]) -> Option<String> {
    let mut c = tokio::process::Command::new("nvidia-smi");
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    // Windows: GUI 进程 spawn 控制台程序会弹出黑窗（nvidia-smi 每 1~2 秒调用一次），必须隐藏
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let out = c.output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

pub async fn query_gpu() -> Option<GpuInfo> {
    let t = nvidia(&[
        "--query-gpu=name,memory.total,memory.used,utilization.gpu,temperature.gpu,power.draw,power.limit",
        "--format=csv,noheader,nounits",
    ])
    .await?;
    let line = t.lines().next()?.trim();
    let p: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if p.len() < 5 {
        return None;
    }
    Some(GpuInfo {
        name: p[0].to_string(),
        vram_total: p[1].parse().unwrap_or(0),
        vram_used: p[2].parse().unwrap_or(0),
        util: p[3].parse().unwrap_or(0),
        temp: p[4].parse().unwrap_or(0),
        power: p.get(5).and_then(|x| x.parse().ok()).unwrap_or(0.0),
        power_limit: p.get(6).and_then(|x| x.parse().ok()).unwrap_or(0.0),
        available: true,
    })
}

async fn slots_decoded(cli: &reqwest::Client, port: u16) -> Option<(u64, bool)> {
    let r = cli
        .get(format!("http://127.0.0.1:{port}/slots"))
        .timeout(Duration::from_millis(1200))
        .send()
        .await
        .ok()?;
    let v: serde_json::Value = r.json().await.ok()?;
    let arr = v.as_array()?;
    let mut sum = 0u64;
    let mut processing = false;
    for s in arr {
        if s.get("is_processing").and_then(|x| x.as_bool()).unwrap_or(false) {
            processing = true;
        }
        if let Some(nt) = s
            .get("next_token")
            .and_then(|n| n.as_array())
            .and_then(|a| a.first())
        {
            if let Some(d) = nt.get("n_decoded").and_then(|x| x.as_u64()) {
                sum += d;
            }
        }
    }
    Some((sum, processing))
}

fn child_port(m: &serde_json::Value) -> Option<u16> {
    let arr = m.get("status")?.get("args")?.as_array()?;
    let mut it = arr.iter();
    while let Some(a) = it.next() {
        if a.as_str() == Some("--port") {
            return it.next().and_then(|x| x.as_str()).and_then(|p| p.parse().ok());
        }
    }
    None
}

pub fn spawn(app: AppHandle, shared: Shared) {
    tauri::async_runtime::spawn(async move {
        let cli = shared.http.clone();
        loop {
            if let Some(g) = query_gpu().await {
                *shared.gpu.lock() = g;
            }
            let mem = memory();
            *shared.memory.lock() = mem.clone();

            {
                let pct = crate::hostinfo::cpu_load();
                let mut c = shared.cpu.lock();
                c.pct = pct;
            }
            {
                let dir = shared.settings.lock().models_dir.clone();
                if !dir.trim().is_empty() {
                    let d = crate::hostinfo::disk_for_path(&dir);
                    *shared.disk.lock() = d;
                }
            }

            let mut payload: Vec<serde_json::Value> = Vec::new();
            if router::is_running(&shared) {
                let raw = router::raw_models(&shared).await.unwrap_or_default();
                let mut seen: Vec<String> = Vec::new();
                for m in raw {
                    let id = m
                        .get("id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let status = m
                        .get("status")
                        .and_then(|x| x.get("value"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("unloaded")
                        .to_string();
                    seen.push(id.clone());
                    if status == "loaded" {
                        if let Some(p) = child_port(&m) {
                            if let Some((t, processing)) = slots_decoded(&cli, p).await {
                                let now = router::now_ms();
                                let mut stats = shared.stats.lock();
                                let st = stats.entry(id.clone()).or_default();
                                if st.last_tick > 0 && now > st.last_tick {
                                    let dt = (now - st.last_tick) as f32 / 1000.0;
                                    if dt > 0.2 {
                                        if t >= st.last_tokens {
                                            let delta = (t - st.last_tokens) as f32;
                                            if delta > 0.0 {
                                                st.tokens_total += delta as u64;
                                                if processing {
                                                    let inst = delta / dt;
                                                    st.tps = if st.tps > 0.0 {
                                                        st.tps * 0.3 + inst * 0.7
                                                    } else {
                                                        inst
                                                    };
                                                }
                                            }
                                        } else {
                                            st.tokens_total += t;
                                        }
                                    }
                                }
                                if !processing && st.tps > 0.0 {
                                    st.tps *= 0.55;
                                    if st.tps < 0.2 {
                                        st.tps = 0.0;
                                    }
                                }
                                st.last_tokens = t;
                                st.last_tick = now;
                            }
                        }
                    } else {
                        let mut stats = shared.stats.lock();
                        if let Some(st) = stats.get_mut(&id) {
                            st.tps = 0.0;
                            st.last_tokens = 0;
                            st.last_tick = 0;
                        }
                    }
                    let tps = shared.stats.lock().get(&id).map(|s| s.tps).unwrap_or(0.0);
                    payload.push(json!({ "id": id, "status": status, "tps": tps }));
                }
                let mut stats = shared.stats.lock();
                stats.retain(|k, _| seen.contains(k));
            }

            let gpu = shared.gpu.lock().clone();
            let mem = shared.memory.lock().clone();
            let cpu = shared.cpu.lock().clone();
            let disk = shared.disk.lock().clone();
            let running = router::is_running(&shared);
            let port = shared.service.lock().as_ref().map(|s| s.port);
            let tps_total: f32 = payload
                .iter()
                .filter_map(|m| m.get("tps").and_then(|x| x.as_f64()))
                .sum::<f64>() as f32;
            let _ = app.emit(
                "tick",
                json!({
                    "gpu": gpu, "mem": mem, "cpu": cpu, "disk": disk,
                    "service": { "running": running, "port": port },
                    "models": payload,
                    "tps_total": tps_total
                }),
            );
            tokio::time::sleep(Duration::from_millis(3000)).await;
        }
    });
}
