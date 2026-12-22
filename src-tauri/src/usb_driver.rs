//! 内置的 Windows Android USB 驱动（WinUSB，按接口类型匹配，支持各品牌手机的 ADB 与 Fastboot）。
//!
//! 驱动文件释放到本机缓存目录后，用系统自带的 pnputil 安装；安装需要管理员权限，
//! 会弹出一次 UAC 授权。
//!
//! 检测“手机插上了但没有驱动”：Windows 会把这样的接口列为有错误码的设备，
//! 其兼容 ID 为 USB\Class_FF&SubClass_42（Android ADB / Fastboot 接口）。

use std::fs;
use std::path::PathBuf;

#[cfg(windows)]
use anyhow::Context;
use anyhow::{bail, Result};
use serde::Serialize;

use crate::embedded::USB_DRIVER;
use crate::platform_tools::extract_embedded;

pub const INF_NAME: &str = "android_winusb.inf";

/// 驱动的签名目录，用来判断系统里装的是不是这份驱动。
const CATALOG: &[u8] = include_bytes!("../resources/usb-driver/android_winusb.cat");

#[derive(Debug, Clone, Serialize)]
pub struct DriverStatus {
    /// 这个系统需要单独安装驱动（只有 Windows 需要）；为 false 时界面不显示任何驱动相关内容。
    pub needed: bool,
    /// 系统驱动库里已有这份驱动。
    pub installed: bool,
    /// 已连接、但缺少驱动的 Android 接口名称。
    pub missing_devices: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallResult {
    /// 需要重启电脑才能生效。
    pub reboot_required: bool,
    pub message: String,
}

/// 系统驱动库（DriverStore）里是否已有这份驱动：按 .cat 内容比对，不依赖系统语言。
fn installed_in_driver_store() -> bool {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let store = root.join("System32").join("DriverStore").join("FileRepository");
    let Ok(entries) = fs::read_dir(store) else { return false };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name.starts_with("android_winusb.inf_")
            && fs::read(e.path().join("android_winusb.cat")).is_ok_and(|c| c == CATALOG)
    })
}

#[cfg(windows)]
fn powershell(script: &str) -> Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let full = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; {}", script);
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &full])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("无法启动 PowerShell")
}

/// 缺少驱动的 Android 接口（ADB 或 Fastboot）。
#[cfg(windows)]
pub fn missing_devices() -> Vec<String> {
    let script = "Get-CimInstance Win32_PnPEntity -Filter 'ConfigManagerErrorCode<>0' | \
        Where-Object { (($_.CompatibleID + $_.HardwareID) -join ' ') -match 'Class_FF&SubClass_42' } | \
        ForEach-Object { $_.Name }";
    powershell(script)
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn missing_devices() -> Vec<String> {
    Vec::new()
}

pub fn status() -> DriverStatus {
    if !cfg!(windows) {
        return DriverStatus { needed: false, installed: true, missing_devices: Vec::new() };
    }
    DriverStatus { needed: true, installed: installed_in_driver_store(), missing_devices: missing_devices() }
}

/// 释放驱动文件，返回 .inf 路径。
/// macOS / Linux 自带 ADB 与 Fastboot 所需的 USB 支持，不内置这些文件。
pub fn extract() -> Result<PathBuf> {
    if USB_DRIVER.is_empty() {
        bail!("这个系统不需要安装 USB 驱动");
    }
    Ok(extract_embedded("usb-driver", &USB_DRIVER)?.join(INF_NAME))
}

/// 以管理员身份运行 pnputil 安装驱动（会弹出 UAC 授权）。
#[cfg(windows)]
pub fn install() -> Result<InstallResult> {
    let inf = extract()?;
    let inf_ps = inf.display().to_string().replace('\'', "''");
    // 用户在 UAC 里点“否”时 Start-Process 会抛异常，转成 ERROR_CANCELLED(1223)
    let script = format!(
        "try {{ $p = Start-Process -FilePath pnputil.exe -ArgumentList '/add-driver', ('\"' + '{inf}' + '\"'), '/install' \
         -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode }} catch {{ exit 1223 }}",
        inf = inf_ps
    );
    let output = powershell(&script)?;
    match output.status.code() {
        Some(0) | Some(259) => Ok(InstallResult { reboot_required: false, message: "USB 驱动已安装".to_string() }),
        Some(3010) => Ok(InstallResult { reboot_required: true, message: "USB 驱动已安装，需要重启电脑后生效".to_string() }),
        Some(1223) => bail!("已取消安装：需要在弹出的“用户账户控制”窗口中点击“是”"),
        code => bail!(
            "USB 驱动安装失败（pnputil 退出码 {:?}）。\n{}",
            code,
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

#[cfg(not(windows))]
pub fn install() -> Result<InstallResult> {
    bail!("只能在 Windows 上安装 USB 驱动")
}
