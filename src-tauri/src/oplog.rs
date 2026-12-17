//! 操作日志：把「谁在什么时候干了什么」按一行一条落盘到 logs/ops.log。
//!
//! 目的很简单——出问题时能倒查：刚才是不是自动加载了、谁把服务重启了、
//! 哪次下载失败、设置被改成了什么。日志只写本机，超过 2MB 自动裁掉旧的一半。

use crate::config;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub fn path() -> PathBuf {
    config::logs_dir().join("ops.log")
}

/// 本机时间，形如 2026-12-16 19:30:12
fn stamp() -> String {
    #[cfg(windows)]
    unsafe {
        let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st);
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

fn rotate_if_needed(p: &PathBuf) -> bool {
    let big = fs::metadata(p).map(|m| m.len() > MAX_BYTES).unwrap_or(false);
    if !big {
        return false;
    }
    let txt = fs::read_to_string(p).unwrap_or_default();
    let keep: String = {
        let lines: Vec<&str> = txt.lines().collect();
        let start = lines.len().saturating_sub(lines.len() / 2);
        lines[start..].join("\n")
    };
    let _ = fs::write(p, format!("{keep}\n"));
    true
}

/// 记一条操作。kind 用短词：服务 / 模型 / 下载 / 设置 / 网关 / 文件 / 更新 / 应用
pub fn log(kind: &str, msg: &str) {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    rotate_if_needed(&p);
    let line = format!("{}  [{}] {}\n", stamp(), kind, msg.replace(['\r', '\n'], " "));
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// 取最后 N 行（新的在后）
pub fn tail(lines: usize) -> String {
    let p = path();
    let txt = fs::read_to_string(&p).unwrap_or_default();
    if txt.is_empty() {
        return String::new();
    }
    let v: Vec<&str> = txt.lines().collect();
    let start = v.len().saturating_sub(lines.max(1));
    v[start..].join("\n")
}

pub fn clear() {
    let _ = fs::write(path(), "");
}
