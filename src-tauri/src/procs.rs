use serde::Serialize;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use sysinfo::{ProcessesToUpdate, System};

static SYS: OnceLock<Mutex<System>> = OnceLock::new();

fn sys() -> &'static Mutex<System> {
    SYS.get_or_init(|| Mutex::new(System::new_all()))
}

#[derive(Clone, Serialize)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    /// 占整机 CPU 的百分比（和任务管理器一致，100% = 全部核心跑满）
    pub cpu: f32,
    pub mem_mb: u64,
    pub gpu_mb: u64,
    pub kind: String,
}

const SYSTEM_NAMES: &[&str] = &[
    "system",
    "idle",
    "registry",
    "memory compression",
    "csrss.exe",
    "smss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "sihost.exe",
    "ctfmon.exe",
    "svchost.exe",
    "explorer.exe",
];

/// 每进程显存占用（MB）。
/// Windows 上优先用性能计数器「GPU Process Memory\Dedicated Usage」，
/// 它按 WDDM 统计所有进程的专用显存；NVIDIA 驱动在 WDDM 下 nvidia-smi 常返回 [N/A]，仅作兜底。
pub fn gpu_usage() -> HashMap<u32, u64> {
    #[cfg(windows)]
    {
        let m = gpu_usage_pdh();
        if m.values().any(|v| *v > 0) {
            return m;
        }
    }
    nvidia_smi_usage()
}

#[cfg(windows)]
fn gpu_usage_pdh() -> HashMap<u32, u64> {
    use std::slice::from_raw_parts;
    use windows_sys::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    };

    let mut m = HashMap::new();
    let path: Vec<u16> = "\\GPU Process Memory(*)\\Dedicated Usage\0"
        .encode_utf16()
        .collect();
    unsafe {
        let mut q: isize = 0;
        if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 {
            return m;
        }
        let mut c: isize = 0;
        if PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) != 0 {
            PdhCloseQuery(q);
            return m;
        }
        let _ = PdhCollectQueryData(q);
        std::thread::sleep(std::time::Duration::from_millis(80));
        if PdhCollectQueryData(q) != 0 {
            PdhCloseQuery(q);
            return m;
        }
        let mut size: u32 = 0;
        let mut count: u32 = 0;
        let _ = PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut());
        if size == 0 || count == 0 {
            PdhCloseQuery(q);
            return m;
        }
        let mut buf = vec![0u8; size as usize];
        let rc = PdhGetFormattedCounterArrayW(
            c,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            buf.as_mut_ptr() as *mut _,
        );
        if rc == 0 {
            let items = from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize);
            for it in items {
                let name = cstr_wide(it.szName);
                let Some(pid) = name
                    .strip_prefix("pid_")
                    .and_then(|s| s.split('_').next())
                    .and_then(|s| s.parse::<u32>().ok())
                else {
                    continue;
                };
                let bytes = it.FmtValue.Anonymous.doubleValue;
                if bytes > 0.0 {
                    let mb = (bytes / 1024.0 / 1024.0).round() as u64;
                    let e = m.entry(pid).or_insert(0u64);
                    if mb > *e {
                        *e = mb;
                    }
                }
            }
        }
        PdhCloseQuery(q);
    }
    m
}

#[cfg(windows)]
fn cstr_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0usize;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// nvidia-smi 的每进程显存占用：pid -> MB（部分驱动返回 N/A，此时为空）
fn nvidia_smi_usage() -> HashMap<u32, u64> {
    let mut m = HashMap::new();
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-compute-apps=pid,used_memory",
        "--format=csv,noheader,nounits",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else { return m };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split(',');
        let pid: u32 = it.next().unwrap_or("").trim().parse().unwrap_or(0);
        let mb: u64 = it.next().unwrap_or("").trim().parse().unwrap_or(0);
        if pid > 0 {
            *m.entry(pid).or_insert(0) += mb;
        }
    }
    m
}

/// 列出进程，按「显存 → 内存」从大到小排序
pub fn snapshot() -> Vec<ProcInfo> {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8) as f32;
    let gpu = gpu_usage();
    let me = std::process::id();

    let mut lock = sys().lock().unwrap_or_else(|e| e.into_inner());
    lock.refresh_processes(ProcessesToUpdate::All, true);

    let mut out: Vec<ProcInfo> = Vec::new();
    for (pid, p) in lock.processes() {
        let pid = pid.as_u32();
        if pid == 0 {
            continue;
        }
        let name = p.name().to_string_lossy().to_string();
        if name.is_empty() {
            continue;
        }
        let lower = name.to_lowercase();
        let gpu_mb = *gpu.get(&pid).unwrap_or(&0);
        let mem_mb = p.memory() / 1024 / 1024;
        let cpu = (p.cpu_usage() / cores.max(1.0) * 10.0).round() / 10.0;
        let kind = if pid == me {
            "本应用"
        } else if lower.contains("llama-server") || lower.contains("ollama") || lower.contains("llama-cli") {
            "模型进程"
        } else if SYSTEM_NAMES.contains(&lower.as_str()) {
            "系统"
        } else if gpu_mb > 0 {
            "GPU 占用"
        } else {
            "应用"
        };
        out.push(ProcInfo {
            pid,
            name,
            exe: p
                .exe()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default(),
            cpu,
            mem_mb,
            gpu_mb,
            kind: kind.to_string(),
        });
    }
    drop(lock);

    out.sort_by(|a, b| {
        b.gpu_mb
            .cmp(&a.gpu_mb)
            .then(b.mem_mb.cmp(&a.mem_mb))
            .then(b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal))
    });
    out.truncate(180);
    out
}

/// 结束进程。只拦明显不能动的系统进程，其余交给系统权限判断。
pub fn kill(pid: u32) -> Result<(), String> {
    if pid == 0 || pid == 4 || pid == std::process::id() {
        return Err("这个进程不能结束".into());
    }
    let mut cmd = Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg2 = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if msg.is_empty() { msg2 } else { msg })
    }
}
