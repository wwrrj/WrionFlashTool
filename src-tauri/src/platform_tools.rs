//! 内置的完整 Android platform-tools（fastboot / adb 及其依赖），以及扩容用的 sgdisk-arm64。
//!
//! 所有刷机包（FlashProfile 刷机包和小米官方线刷包）都优先使用这份工具，不再依赖包内自带的版本。
//! `fastboot -w` 等命令需要同目录下的 make_f2fs / mke2fs 生成文件系统镜像，所以必须是完整的一套。
//! Windows 和 macOS 各内置一份对应系统的官方版本。
//!
//! 查找顺序：
//! 1. 程序旁边的 tools/platform-tools 或 platform-tools（方便手动替换版本）
//! 2. 编译进程序的内置版本，首次使用时释放到本机缓存目录
//! 3. 没有内置版本的系统（Linux）：PATH 里的 fastboot

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

macro_rules! embed {
    ($dir:literal: $($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../resources/", $dir, "/", $name)) as &[u8])),*]
    };
}

/// 可执行文件名：Windows 上加 .exe。
pub fn exe(name: &str) -> String {
    format!("{}{}", name, std::env::consts::EXE_SUFFIX)
}

/// (文件名, 内容)，来自 platform-tools 36.0.1（Windows）。
/// 其中 fastboot.exe 是 tools/fastboot 里自编译的 37.0.1 改版：设置 FASTBOOT_PROGRESS=1 时
/// 额外输出逐字节发送进度，其余行为与官方一致（32 位，与官方 AdbWinApi.dll 配套）。
#[cfg(windows)]
const EMBEDDED: &[(&str, &[u8])] = embed!["platform-tools":
    "fastboot.exe",
    "adb.exe",
    "AdbWinApi.dll",
    "AdbWinUsbApi.dll",
    "libwinpthread-1.dll",
    "make_f2fs.exe",
    "make_f2fs_casefold.exe",
    "mke2fs.exe",
    "mke2fs.conf",
    "NOTICE.txt",
    "source.properties",
];

/// (文件名, 内容)，来自 platform-tools 37.0.1（macOS，x86_64 + arm64 通用二进制，带 Google 签名）。
/// make_f2fs 通过 @loader_path/lib64 加载 libc++.dylib，所以要保持目录结构。
#[cfg(target_os = "macos")]
const EMBEDDED: &[(&str, &[u8])] = embed!["platform-tools-macos":
    "fastboot",
    "adb",
    "make_f2fs",
    "make_f2fs_casefold",
    "mke2fs",
    "mke2fs.conf",
    "lib64/libc++.dylib",
    "NOTICE.txt",
    "source.properties",
];

#[cfg(not(any(windows, target_os = "macos")))]
const EMBEDDED: &[(&str, &[u8])] = &[];

/// Android arm64 版 sgdisk 及其依赖库；刷机包没带 tools/sgdisk-arm64 时扩容用这份推送到手机。
/// 它运行在手机上，与电脑系统无关。
const SGDISK: &[(&str, &[u8])] = embed!["sgdisk-arm64":
    "sgdisk",
    "libc++.so",
    "libext2_uuid.so",
];

/// Root 修补工具。它们和 platform-tools 一样释放到隔离的缓存目录，运行时不要求用户安装
/// WSL、MSYS2、Python 或其它外部环境。
#[cfg(windows)]
const ROOT_TOOLS: &[(&str, &[u8])] = &[
    ("kernelsu/ksud.exe", include_bytes!("../resources/root-tools/kernelsu/ksud.exe") as &[u8]),
    ("apatch/kptools.exe", include_bytes!("../resources/root-tools/apatch/kptools.exe") as &[u8]),
    ("apatch/kpimg-android", include_bytes!("../resources/root-tools/apatch/kpimg-android") as &[u8]),
    ("apatch/msys-2.0.dll", include_bytes!("../resources/root-tools/apatch/msys-2.0.dll") as &[u8]),
    ("apatch/msys-z.dll", include_bytes!("../resources/root-tools/apatch/msys-z.dll") as &[u8]),
];

/// macOS（Apple Silicon）：内置原生 arm64 ksud、kptools 以及通用 kpimg-android。
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ROOT_TOOLS: &[(&str, &[u8])] = &[
    ("kernelsu/ksud", include_bytes!("../resources/root-tools-macos/kernelsu/ksud-aarch64") as &[u8]),
    ("apatch/kptools", include_bytes!("../resources/root-tools-macos/apatch/kptools") as &[u8]),
    ("apatch/kpimg-android", include_bytes!("../resources/root-tools/apatch/kpimg-android") as &[u8]),
];

/// macOS（Intel x86_64）：内置原生 x86_64 ksud 和 kpimg-android；上游 0.13.9 未提供 x86_64 kptools。
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const ROOT_TOOLS: &[(&str, &[u8])] = &[
    ("kernelsu/ksud", include_bytes!("../resources/root-tools-macos/kernelsu/ksud-x86_64") as &[u8]),
    ("apatch/kpimg-android", include_bytes!("../resources/root-tools/apatch/kpimg-android") as &[u8]),
];

/// 其他系统只内置 kpimg（它是给手机内核用的，与电脑系统无关）；
/// ksud / kptools 需要用户放一份本机版本，见 [`root_tool`]。
#[cfg(not(any(
    windows,
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "macos", target_arch = "x86_64")
)))]
const ROOT_TOOLS: &[(&str, &[u8])] = &[
    ("apatch/kpimg-android", include_bytes!("../resources/root-tools/apatch/kpimg-android") as &[u8]),
];

/// 外部目录必须包含这些文件才会被采用，否则仍使用内置的完整版本。
#[cfg(windows)]
const REQUIRED: &[&str] = &["fastboot.exe", "adb.exe", "AdbWinApi.dll", "AdbWinUsbApi.dll", "make_f2fs.exe", "mke2fs.exe"];
#[cfg(not(windows))]
const REQUIRED: &[&str] = &["fastboot", "adb", "make_f2fs", "mke2fs"];

fn complete(dir: &Path) -> bool {
    REQUIRED.iter().all(|name| dir.join(name).is_file())
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// 本工具保存数据（日志、Root 修补结果等）的目录：
/// Windows `%LOCALAPPDATA%\WrionFlashTool`，macOS `~/Library/Application Support/WrionFlashTool`，
/// 其他系统 `~/.local/share/WrionFlashTool`。
pub fn app_data_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home_dir().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home_dir().map(|h| h.join(".local").join("share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("WrionFlashTool")
}

/// 释放内置工具的缓存目录（可以随时删除，下次使用时会重新释放）：
/// Windows 与数据目录相同，macOS `~/Library/Caches/WrionFlashTool`，其他系统 `~/.cache/WrionFlashTool`。
pub fn cache_base_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home_dir().map(|h| h.join("Library").join("Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| home_dir().map(|h| h.join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("WrionFlashTool")
}

/// 内置工具的释放目录：<缓存目录>/<名称>-<标识>。
fn cache_dir(prefix: &str, files: &[(&str, &[u8])]) -> PathBuf {
    // 用全部文件的总大小区分版本：内置工具变化后释放到新目录，不会和旧文件混用
    let key: usize = files.iter().map(|(_, data)| data.len()).sum();
    cache_base_dir().join(format!("{}-{:x}", prefix, key))
}

/// 释放出来的文件要能执行（Windows 不需要）。
#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    if perms.mode() & 0o755 != 0o755 {
        perms.set_mode(0o755);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// 释放内置工具；已释放且大小一致的文件不会重写（adb 可能正在运行并占用它）。
fn extract_embedded(prefix: &str, files: &[(&str, &[u8])]) -> Result<PathBuf> {
    let dir = cache_dir(prefix, files);
    fs::create_dir_all(&dir).with_context(|| format!("无法创建工具目录：{:?}", dir))?;
    for (name, data) in files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::metadata(&path).map_or(false, |m| m.len() == data.len() as u64) {
            make_executable(&path).with_context(|| format!("无法设置 {} 的执行权限", name))?;
            continue;
        }
        // 临时文件按进程和线程区分：多个调用同时释放时互不覆盖
        let file_name = Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
        let tmp_name = format!("{}.{}-{:?}.part", file_name, std::process::id(), std::thread::current().id()).replace(['(', ')'], "");
        let tmp = path.with_file_name(tmp_name);
        fs::write(&tmp, data).with_context(|| format!("无法释放 {}", name))?;
        make_executable(&tmp).with_context(|| format!("无法设置 {} 的执行权限", name))?;
        if let Err(e) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            // 另一个调用已经写好了同样的文件（或 adb 正在占用它）时不算失败
            if !fs::metadata(&path).map_or(false, |m| m.len() == data.len() as u64) {
                return Err(e).with_context(|| format!("无法释放 {}", name));
            }
        }
    }
    remove_stale_copies(&dir, prefix);
    Ok(dir)
}

/// 返回内置 KernelSU/APatch 修补工具目录。
pub fn root_tools_dir() -> Result<PathBuf> {
    extract_embedded("root-tools", ROOT_TOOLS)
}

/// 找到一个 Root 修补工具，`rel` 形如 `kernelsu/ksud`（不带 .exe）。
///
/// Windows 用内置版本。其他系统没有内置 ksud / kptools，按顺序查找用户放置的本机版本：
/// 程序旁边的 root-tools/、数据目录里的 root-tools/、PATH。
pub fn root_tool(rel: &str) -> Result<PathBuf> {
    let rel_exe = exe(rel);
    let builtin = root_tools_dir()?.join(&rel_exe);
    if builtin.is_file() {
        return Ok(builtin);
    }
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir() {
        candidates.push(dir.join("root-tools").join(&rel_exe));
    }
    if let Some(dir) = app_bundle_parent() {
        candidates.push(dir.join("root-tools").join(&rel_exe));
    }
    let user_dir = app_data_dir().join("root-tools");
    candidates.push(user_dir.join(&rel_exe));
    let name = Path::new(&rel_exe).file_name().map(|n| n.to_os_string()).unwrap_or_default();
    candidates.extend(path_dirs().map(|dir| dir.join(&name)));
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        let _ = make_executable(&found);
        return Ok(found);
    }
    bail!(
        "这台电脑上没有 {}。\n当前架构（{}/{}）未内置该 Root 修补工具；请下载对应的本机版本（KernelSU 的 ksud、KernelPatch 的 kptools），放到：\n{}\n（目录结构：root-tools/kernelsu/ksud、root-tools/apatch/kptools），然后重试。",
        rel_exe,
        std::env::consts::OS,
        std::env::consts::ARCH,
        user_dir.display()
    )
}

/// 删除旧版本释放的工具目录；正在被占用（如 adb 仍在运行）的会删不掉，留到下次。
fn remove_stale_copies(current: &Path, prefix: &str) {
    let Some(parent) = current.parent() else { return };
    let Ok(entries) = fs::read_dir(parent) else { return };
    let prefix = format!("{}-", prefix);
    for entry in entries.flatten() {
        let path = entry.path();
        let is_copy = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix));
        if is_copy && path != current && path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// 若程序位于 macOS `.app/Contents/MacOS/` 内，返回 `.app` 所在的父目录，
/// 方便用户将 `.app` 直接放进 ROM 目录或在 `.app` 同级放置外部工具。
pub fn app_bundle_parent() -> Option<PathBuf> {
    let dir = exe_dir()?;
    if dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents = dir.parent()?;
    if contents.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let app = contents.parent()?;
    if app.extension().and_then(|e| e.to_str()) != Some("app") {
        return None;
    }
    app.parent().map(Path::to_path_buf)
}

fn path_dirs() -> impl Iterator<Item = PathBuf> {
    std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default().into_iter()
}

/// 返回可用的完整 platform-tools 目录。
pub fn tools_dir() -> Result<PathBuf> {
    if let Some(dir) = exe_dir() {
        // macOS 的 .app 里程序在 Contents/MacOS，也允许把工具放在 Contents/Resources 或 .app 同级目录
        let mut candidates = vec![dir.join("tools").join("platform-tools"), dir.join("platform-tools")];
        if cfg!(target_os = "macos") {
            candidates.push(dir.join("..").join("Resources").join("platform-tools"));
        }
        if let Some(bundle_parent) = app_bundle_parent() {
            candidates.push(bundle_parent.join("tools").join("platform-tools"));
            candidates.push(bundle_parent.join("platform-tools"));
        }
        if let Some(found) = candidates.into_iter().find(|c| complete(c)) {
            return Ok(found);
        }
    }
    if !EMBEDDED.is_empty() {
        return extract_embedded("platform-tools", EMBEDDED);
    }
    // 没有内置版本：使用系统里安装的 platform-tools
    path_dirs()
        .find(|dir| dir.join(exe("fastboot")).is_file() && dir.join(exe("adb")).is_file())
        .ok_or_else(|| anyhow::anyhow!("没有找到 fastboot / adb：请先安装 Android platform-tools，并确保它们在 PATH 中"))
}

/// 返回内置 sgdisk-arm64 的释放目录。
pub fn sgdisk_dir() -> Result<PathBuf> {
    extract_embedded("sgdisk-arm64", SGDISK)
}

/// 路径是否只含 ASCII 可见字符（没有空格、中文等）。
///
/// fastboot 调用 make_f2fs / mke2fs 时把自己的目录和临时文件路径直接拼进命令行，不加引号，
/// 也不做编码转换；路径里有空格或非 ASCII 字符（常见于 Windows 用户名）时，
/// `fastboot -w` / `format` 会报 “Cannot generate image”。
pub fn is_plain_path(path: &Path) -> bool {
    path.to_str().is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic()))
}

/// 一个路径安全、当前用户可写的目录（%ProgramData%\WrionFlashTool 等），找不到时为空。
fn plain_base_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("ProgramData").map(PathBuf::from),
        std::env::var_os("PUBLIC").map(PathBuf::from),
        std::env::var_os("SystemDrive").map(|drive| PathBuf::from(format!("{}\\", drive.to_string_lossy()))),
    ];
    candidates.into_iter().flatten().map(|base| base.join("WrionFlashTool")).find(|dir| {
        is_plain_path(dir) && fs::create_dir_all(dir).is_ok()
    })
}

/// 把 `source` 目录里的工具复制到路径安全的目录，返回其中的 fastboot。
/// 每次都重新复制：这个目录其他用户也能写，不沿用里面已有的文件。
fn plain_tools_copy(source: &Path, base: &Path) -> Option<PathBuf> {
    let dest = base.join("format-tools");
    fs::create_dir_all(&dest).ok()?;
    for entry in fs::read_dir(source).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let target = dest.join(entry.file_name());
        if fs::copy(&path, &target).is_err() {
            // 目标正被占用时，内容一致才算可用
            let same = fs::read(&path).ok().zip(fs::read(&target).ok()).is_some_and(|(a, b)| a == b);
            if !same {
                return None;
            }
        }
    }
    let fastboot = dest.join(exe("fastboot"));
    (fastboot.is_file() && complete(&dest)).then_some(fastboot)
}

/// 清除数据（`fastboot -w` / `format`）使用的 fastboot 和临时目录。
///
/// Windows 上当前 fastboot 所在目录或系统临时目录的路径不安全时，换成路径安全的副本 / 目录；
/// 返回 (fastboot 路径, 需要覆盖的临时目录)。找不到安全目录时保持原样。
pub fn format_env(fastboot: &Path) -> (PathBuf, Option<PathBuf>) {
    // 只有 Windows 版 fastboot 会把路径拼进命令行；macOS / Linux 用参数数组启动子进程，不受影响
    if !cfg!(windows) {
        return (fastboot.to_path_buf(), None);
    }
    let tools_plain = fastboot.parent().is_some_and(is_plain_path);
    let temp_plain = is_plain_path(&std::env::temp_dir());
    if tools_plain && temp_plain {
        return (fastboot.to_path_buf(), None);
    }
    let Some(base) = plain_base_dir() else {
        return (fastboot.to_path_buf(), None);
    };
    let program = if tools_plain {
        None
    } else {
        fastboot.parent().and_then(|dir| plain_tools_copy(dir, &base))
    };
    let temp = if temp_plain {
        None
    } else {
        let dir = base.join("tmp");
        fs::create_dir_all(&dir).is_ok().then_some(dir)
    };
    (program.unwrap_or_else(|| fastboot.to_path_buf()), temp)
}
