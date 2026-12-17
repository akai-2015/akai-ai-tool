use serde::Serialize;
use std::os::windows::process::CommandExt as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Serialize, Default)]
pub struct CpuInfo {
    pub name: String,
    pub cores: u32,
    pub threads: u32,
    pub pct: f32,
}

#[derive(Clone, Serialize, Default)]
pub struct DiskInfo {
    pub drive: String,
    pub total_gb: f64,
    pub free_gb: f64,
    pub ssd: bool,
}

static LAST_IDLE: AtomicU64 = AtomicU64::new(0);
static LAST_KERNEL: AtomicU64 = AtomicU64::new(0);
static LAST_USER: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
fn ft(v: &windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((v.dwHighDateTime as u64) << 32) | v.dwLowDateTime as u64
}

/// CPU 使用率（两次采样差值）
#[cfg(windows)]
pub fn cpu_load() -> f32 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    unsafe {
        let mut idle = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
            return 0.0;
        }
        let i = ft(&idle);
        let k = ft(&kernel);
        let u = ft(&user);
        let li = LAST_IDLE.swap(i, Ordering::Relaxed);
        let lk = LAST_KERNEL.swap(k, Ordering::Relaxed);
        let lu = LAST_USER.swap(u, Ordering::Relaxed);
        if lk == 0 {
            return 0.0;
        }
        let d_idle = i.saturating_sub(li) as f64;
        let d_total = (k.saturating_sub(lk) + u.saturating_sub(lu)) as f64;
        if d_total <= 0.0 {
            return 0.0;
        }
        (((d_total - d_idle) / d_total) * 100.0).clamp(0.0, 100.0) as f32
    }
}

#[cfg(not(windows))]
pub fn cpu_load() -> f32 {
    0.0
}

/// CPU 型号 / 核心数（启动时取一次）
pub fn cpu_info() -> (String, u32, u32) {
    let mut c = std::process::Command::new("powershell");
    c.args([
        "-NoProfile",
        "-Command",
        "Get-CimInstance Win32_Processor | Select-Object -First 1 -Property Name,NumberOfCores,NumberOfLogicalProcessors | ConvertTo-Json -Compress",
    ])
    .stdin(std::process::Stdio::null());
    // Windows: 隐藏控制台窗口，避免 GUI 进程启动时闪黑框
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let out = c.output();
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(s.trim()) {
            let name = v
                .get("Name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let cores = v.get("NumberOfCores").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let threads = v
                .get("NumberOfLogicalProcessors")
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u32;
            if !name.is_empty() {
                return (name, cores, threads);
            }
        }
    }
    ("未知处理器".into(), 0, 0)
}

/// 指定盘符的容量与剩余空间
#[cfg(windows)]
pub fn disk_of(drive: &str) -> DiskInfo {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let d = if drive.trim().is_empty() {
        "C:".to_string()
    } else {
        drive.trim_end_matches(['\\', '/']).to_string()
    };
    let root: Vec<u16> = std::ffi::OsStr::new(&format!("{d}\\"))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    unsafe {
        let ok = GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut total_free);
        if ok == 0 {
            return DiskInfo { drive: d, ..Default::default() };
        }
    }
    DiskInfo {
        drive: d,
        total_gb: (total as f64 / 1024.0 / 1024.0 / 1024.0 * 10.0).round() / 10.0,
        free_gb: (free as f64 / 1024.0 / 1024.0 / 1024.0 * 10.0).round() / 10.0,
        ssd: true,
    }
}

#[cfg(not(windows))]
pub fn disk_of(drive: &str) -> DiskInfo {
    DiskInfo { drive: drive.to_string(), ..Default::default() }
}

pub fn disk_for_path(path: &str) -> DiskInfo {
    let p = Path::new(path);
    let drive = p
        .components()
        .next()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .unwrap_or_else(|| "C:".into());
    disk_of(&drive)
}

/// 目录大小（GB），用于"模型盘已用"
pub fn dir_size_gb(path: &str) -> f64 {
    fn walk(p: &Path, depth: usize, acc: &mut u64) {
        if depth == 0 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, depth - 1, acc);
            } else if let Ok(m) = e.metadata() {
                *acc += m.len();
            }
        }
    }
    let mut acc = 0u64;
    walk(Path::new(path), 3, &mut acc);
    (acc as f64 / 1024.0 / 1024.0 / 1024.0 * 10.0).round() / 10.0
}

/// 本机局域网 IPv4：优先 192.168 / 10 / 172.16-31 的物理网卡
pub fn lan_ip() -> String {
    let mut best = String::new();
    if let Ok(out) = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } | Sort-Object -Property @{Expression={ if ($_.IPAddress -like '192.168.*') {0} elseif ($_.IPAddress -like '10.*') {1} else {2} }} | Select-Object -First 1 -ExpandProperty IPAddress",
        ])
        .creation_flags(0x0800_0000)
        .output()
    {
        best = String::from_utf8_lossy(&out.stdout).trim().to_string();
    }
    if best.is_empty() {
        "127.0.0.1".into()
    } else {
        best
    }
}

