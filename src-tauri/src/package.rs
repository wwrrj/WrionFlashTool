use std::path::PathBuf;
use anyhow::{anyhow, bail, Result};
use crate::config::{FlashProfile, ImageOp};

pub fn is_preserved_data_partition(partition: &str) -> bool {
    let mut name = partition.trim().to_lowercase();
    for suffix in &["_ab", "_a", "_b"] {
        if name.ends_with(suffix) {
            name.truncate(name.len() - suffix.len());
            break;
        }
    }
    name == "userdata" || name == "metadata"
}

fn image_path(profile: &FlashProfile, op: &ImageOp) -> Option<PathBuf> {
    if op.action != "flash" {
        return None;
    }
    op.file.as_ref().map(|f| profile.images_dir.join(f))
}

/// 是否是能运行的 Windows 程序：开头 `MZ`，0x3C 处指向的位置是 `PE\0\0`。
/// 文件为空、被截断或被杀毒软件改写时，Windows 会弹出“不支持的 16 位应用程序”，
/// 所以运行前先检查，避免刷机卡在这个弹窗上。
pub fn is_valid_windows_exe(path: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let check = || -> std::io::Result<bool> {
        let mut f = std::fs::File::open(path)?;
        let mut head = [0u8; 64];
        f.read_exact(&mut head)?;
        if &head[..2] != b"MZ" {
            return Ok(false);
        }
        let pe_offset = u32::from_le_bytes([head[60], head[61], head[62], head[63]]) as u64;
        let mut sig = [0u8; 4];
        f.seek(SeekFrom::Start(pe_offset))?;
        f.read_exact(&mut sig)?;
        Ok(&sig == b"PE\0\0")
    };
    path.is_file() && check().unwrap_or(false)
}

pub fn collect_required_paths(profile: &FlashProfile, preserve_data: bool) -> Vec<PathBuf> {
    let mut required = vec![
        profile.fastboot(),
        profile.adb(),
    ];

    // img2simg.exe / cygwin1.dll 不再是必需文件：缺失或损坏时刷机会改用内置的 sparse 转换
    if !profile.dynamic_partitions.is_empty() {

        if let Some(ref dat) = profile.wipe_super_dat {
            required.push(profile.super_dir.join(format!("{}.new.dat", dat)));
            required.push(profile.super_dir.join(format!("{}.transfer.list", dat)));
        } else if let Some(ref img) = profile.wipe_super_image {
            required.push(profile.images_dir.join(img));
        }
    }

    if profile.flash_crc_lists {
        required.push(profile.images_dir.join(&profile.crc_list_file));
        required.push(profile.images_dir.join(&profile.sparse_crc_list_file));
    }

    let all_ops = profile.firmware.iter()
        .chain(profile.boot_chain.iter())
        .chain(profile.final_data.iter());

    for op in all_ops {
        if preserve_data && is_preserved_data_partition(&op.partition) {
            continue;
        }
        if let Some(p) = image_path(profile, op) {
            required.push(p);
        }
    }

    for part in &profile.dynamic_partitions {
        required.push(part.data_file(&profile.super_dir));
        if !part.raw_image {
            required.push(profile.super_dir.join(format!("{}.transfer.list", part.name)));
        }
    }

    required
}

pub fn validate_package(profile: &FlashProfile, preserve_data: bool) -> Result<()> {
    let required = collect_required_paths(profile, preserve_data);
    let mut missing = Vec::new();
    for p in required {
        if !p.is_file() {
            missing.push(p.display().to_string());
        }
    }
    if !missing.is_empty() {
        let hint = match crate::cloud::last_error() {
            Some(err) => format!("\n\n云端方案同步失败：{}\n请联网后重新打开刷机工具或重新选择刷机包。", err),
            None => String::new(),
        };
        bail!("刷机包文件不完整：\n{}{}", missing.join("\n"), hint);
    }

    for part in &profile.dynamic_partitions {
        let path = part.data_file(&profile.super_dir);
        let actual = std::fs::metadata(&path)?.len();
        if actual != part.dat_bytes {
            bail!(
                "{:?} 大小异常：预期 {} 字节，实际 {} 字节",
                path.file_name().unwrap_or_default(),
                part.dat_bytes,
                actual
            );
        }
    }

    Ok(())
}

pub fn read_package_anti(profile: &FlashProfile) -> Result<Option<u32>> {
    let rel = match profile.anti_version_file {
        Some(ref f) => f,
        None => return Ok(None),
    };
    let path = profile.images_dir.join(rel);
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)?;
    let val: u32 = text.trim().parse()
        .map_err(|e| anyhow!("无法解析 anti 版本文件：{:?} -> {:?}: {}", path, text, e))?;
    Ok(Some(val))
}
