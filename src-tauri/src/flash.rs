use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

use crate::config::{FlashProfile, ImageOp};
use crate::device::{parse_size, run_process, DeviceSession, EnvReport};
use crate::package::{is_preserved_data_partition, read_package_anti, validate_package};
use crate::sdat2img::sdat2img;
use crate::sparse::{build_android_sparse_from_raw, build_wipe_super_image, is_android_sparse, raw_to_sparse};

pub const MIN_LOGICAL_FLASH_BYTES: u64 = 1024 * 1024;
pub const SMALL_LOGICAL_RECREATE_BYTES: u64 = 8 * 1024 * 1024;
pub const LOGICAL_BLOCK_BYTES: u64 = 4096;

pub fn logical_flash_size(out_size: u64, pad_to_bytes: Option<u64>) -> u64 {
    let mut size = out_size.max(pad_to_bytes.unwrap_or(0));
    if size < MIN_LOGICAL_FLASH_BYTES {
        size = MIN_LOGICAL_FLASH_BYTES;
    }
    if size % LOGICAL_BLOCK_BYTES != 0 {
        size += LOGICAL_BLOCK_BYTES - (size % LOGICAL_BLOCK_BYTES);
    }
    size
}

pub fn logical_size_for_sparse_payload(logical_size: u64, sparse_bytes: u64) -> u64 {
    if sparse_bytes <= logical_size {
        logical_size
    } else {
        logical_flash_size(sparse_bytes + LOGICAL_BLOCK_BYTES, None)
    }
}

pub fn is_overflow_flash_error(text: &str) -> bool {
    let lowered = text.to_lowercase();
    lowered.contains("value too large") || lowered.contains("eoverflow")
}

pub fn recreate_logical_partition(
    session: &DeviceSession,
    name: &str,
    size_bytes: u64,
) -> Result<()> {
    let _ = session.run_fastboot(
        &["delete-logical-partition", name],
        Some(&format!("delete-logical-partition {}", name)),
        true,
    );
    let size_str = size_bytes.to_string();
    let res = session.run_fastboot(
        &["create-logical-partition", name, &size_str],
        Some(&format!("create-logical-partition {} {}", name, size_bytes)),
        true,
    )?;
    if res.code != 0 {
        bail!("创建逻辑分区 {} 失败（{}）：{}", name, res.code, res.text);
    }
    Ok(())
}

/// Return whether the device-side logical partition must grow before flashing.
/// `None` means fastbootd could not report the current size, so the caller must
/// use an explicit resize/recreate attempt instead of relying on auto-resize.
pub fn needs_logical_resize(current_bytes: Option<u64>, required_bytes: u64) -> bool {
    current_bytes.map_or(true, |current| current < required_bytes)
}

fn ensure_logical_partition(
    session: &DeviceSession,
    partition: &str,
    required_bytes: u64,
    force_recreate: bool,
) -> Result<()> {
    if !force_recreate {
        let reported = session.getvar(&format!("partition-size:{}", partition), true)?;
        let current = reported.as_deref().and_then(|value| parse_size(value).ok());
        if let Some(current_bytes) = current {
            if current_bytes >= required_bytes {
                return Ok(());
            }

            let size_str = required_bytes.to_string();
            let resized = session.run_fastboot(
                &["resize-logical-partition", partition, &size_str],
                Some(&format!(
                    "resize-logical-partition {} {}",
                    partition, required_bytes
                )),
                true,
            )?;
            if resized.code == 0 {
                // Some fastbootd builds return success even when the logical
                // partition was not actually opened. Verify before flashing.
                let verified = session
                    .getvar(&format!("partition-size:{}", partition), true)?
                    .and_then(|value| parse_size(&value).ok());
                if verified.map_or(false, |size| size >= required_bytes) {
                    return Ok(());
                }
                session.logger.write(&format!(
                    "  │  {} resize 返回成功但分区仍不可读，改为删除并重建",
                    partition
                ));
            } else {
                session.logger.write(&format!(
                    "  │  {} 无法直接 resize，改为删除并重建：{}",
                    partition, resized.text
                ));
            }
        } else {
            session.logger.write(&format!(
                "  │  {} 尚不存在，跳过 resize，直接删除并重建",
                partition
            ));
        }
    }

    recreate_logical_partition(session, partition, required_bytes)
}

fn flashed_partitions(text: &str) -> Vec<String> {
    let re = Regex::new(r"(?i)Partition\s+(\S+)\s+flashed successfully").unwrap();
    re.captures_iter(text).map(|c| c[1].to_string()).collect()
}

pub fn is_benign_flash_failure(partition: &str, text: &str) -> bool {
    let t = text;
    let has_1b = t.contains("0000001B");
    let has_error = t.to_lowercase().contains("error flashing partition");
    if !has_1b && !has_error {
        return false;
    }
    let ok = flashed_partitions(t);
    if ok.is_empty() {
        return false;
    }
    if partition.ends_with("_ab") {
        let base = &partition[..partition.len() - 3];
        let has_a = ok
            .iter()
            .any(|p| p == &format!("{}_a", base) || p.ends_with("_a"));
        let has_b = ok
            .iter()
            .any(|p| p == &format!("{}_b", base) || p.ends_with("_b"));
        if has_a && has_b {
            return true;
        }
        return has_1b && !ok.is_empty();
    }
    has_1b && !ok.is_empty()
}

pub fn flash_image(
    session: &DeviceSession,
    partition: &str,
    image_path: &Path,
    label: &str,
) -> Result<()> {
    let p_str = image_path.display().to_string();
    let res = session.run_fastboot(&["flash", partition, &p_str], Some(label), true)?;
    if res.code == 0 {
        return Ok(());
    }

    if is_benign_flash_failure(partition, &res.text) {
        session.logger.write(
            "  │  注：bootloader 已报告分区写入成功；远程错误 0000001B 在部分机型上可忽略。",
        );
        return Ok(());
    }

    if partition.ends_with("_ab") {
        let base = &partition[..partition.len() - 3];
        session.logger.write(&format!(
            "  │  {} 返回异常，尝试分别刷入 {}_a / {}_b …",
            partition, base, base
        ));
        for slot in &["a", "b"] {
            let part = format!("{}_{}", base, slot);
            let sub_lbl = format!(
                "刷入 {} ← {:?}",
                part,
                image_path.file_name().unwrap_or_default()
            );
            let r = session.run_fastboot(&["flash", &part, &p_str], Some(&sub_lbl), true)?;
            if r.code == 0 {
                continue;
            }
            if is_benign_flash_failure(&part, &r.text)
                || (r
                    .text
                    .contains(&format!("Partition {} flashed successfully", part))
                    && r.text.contains("0000001B"))
            {
                session.logger.write(&format!(
                    "  │  注：{} 已报告写入成功，忽略后续远程错误码。",
                    part
                ));
                continue;
            }
            bail!(
                "刷入 {} 失败（{}）：flash {} {:?}\n{}",
                part,
                r.code,
                part,
                image_path,
                r.text
            );
        }
        return Ok(());
    }

    bail!(
        "{} 失败（{}）：flash {} {:?}\n{}",
        label,
        res.code,
        partition,
        image_path,
        res.text
    );
}

pub fn gather_environment(
    profile: &FlashProfile,
    session: &mut DeviceSession,
    chosen_serial: Option<&str>,
) -> Result<EnvReport> {
    let serial = session.select_device(chosen_serial)?;
    let product = session
        .getvar("product", false)?
        .ok_or_else(|| anyhow!("无法读取 product 代号"))?;

    if !profile.codenames.iter().any(|c| c == &product) {
        bail!(
            "机型不匹配：检测到 {}，本包仅支持：{}",
            product,
            profile.codenames.join(", ")
        );
    }

    let size_text = session
        .getvar("partition-size:super", false)?
        .ok_or_else(|| anyhow!("无法读取 partition-size:super"))?;
    let super_bytes = parse_size(&size_text)?;
    let is_userspace = session
        .getvar("is-userspace", true)?
        .map_or(false, |v| v.to_lowercase() == "yes");
    let anti = session.getvar("anti", true)?;
    let anti_package = read_package_anti(profile)?;
    let anti_device = anti.as_deref().and_then(|a| a.trim().parse::<u32>().ok()).unwrap_or(0);

    Ok(EnvReport {
        serial,
        product,
        super_bytes,
        super_required: profile.minimum_super_bytes,
        super_ready: super_bytes >= profile.minimum_super_bytes,
        is_userspace,
        anti,
        anti_package,
        anti_ok: anti_package.map_or(true, |pkg| anti_device <= pkg),
    })
}

pub fn run_image_op(profile: &FlashProfile, session: &DeviceSession, op: &ImageOp) -> Result<()> {
    if op.action == "erase" {
        session.run_fastboot(
            &["erase", &op.partition],
            Some(&format!("擦除 {}", op.partition)),
            false,
        )?;
        return Ok(());
    }
    let file_name = op
        .file
        .as_ref()
        .ok_or_else(|| anyhow!("ImageOp 缺少 file"))?;
    let path = profile.images_dir.join(file_name);
    flash_image(
        session,
        &op.partition,
        &path,
        &format!("刷入 {} ← {}", op.partition, file_name),
    )
}

/// 清除用户数据时依次处理的分区：(分区, 读不到类型时的默认文件系统, 是否必须存在)。
const WIPE_PARTITIONS: &[(&str, &str, bool)] = &[
    ("userdata", "f2fs", true),
    ("metadata", "ext4", false),
    ("cache", "ext4", false),
];

/// 清除用户数据。先用 `fastboot -w`；部分机型 / 模式下它会报错
/// （读不到分区类型、本地生成文件系统失败、fastbootd 不支持等），这时逐个分区兜底：
/// `format:<类型>` → `erase`。仍然失败且处于 fastbootd 时，回到 bootloader 再完整试一遍。
pub fn wipe_userdata(session: &DeviceSession) -> Result<()> {
    let res = session.run_fastboot(&["-w"], Some("fastboot -w 格式化 userdata / metadata"), true)?;
    if res.code == 0 {
        return Ok(());
    }
    session.logger.write(&format!("[兜底] fastboot -w 失败（{}），改为逐个分区清除…", res.code));
    let first_err = match wipe_partitions(session) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };

    let in_fastbootd = session
        .getvar("is-userspace", true)
        .ok()
        .flatten()
        .is_some_and(|v| v.eq_ignore_ascii_case("yes"));
    if !in_fastbootd {
        return Err(wipe_failed(first_err));
    }

    session.logger.write("[兜底] 当前在 fastbootd，切换到 bootloader 后重试…");
    session.run_fastboot(&["reboot", "bootloader"], Some("重启到 bootloader"), false)?;
    std::thread::sleep(Duration::from_secs(2));
    match session.serial.as_deref() {
        Some(serial) => session.wait_for_fastboot_serial(serial, 90).map(|_| ())?,
        None => session.wait_for_any_fastboot(90).map(|_| ())?,
    }
    session.wait_for_mode(false, 90)?;

    let res = session.run_fastboot(&["-w"], Some("fastboot -w（bootloader）"), true)?;
    if res.code == 0 {
        return Ok(());
    }
    wipe_partitions(session).map_err(wipe_failed)
}

fn wipe_failed(err: anyhow::Error) -> anyhow::Error {
    anyhow!(
        "清除数据失败，fastboot -w、format、erase 都没有成功。\n\
         可以让手机进入 Recovery，选择“清除数据 / Wipe Data”后再开机。\n\n{:#}",
        err
    )
}

fn wipe_partitions(session: &DeviceSession) -> Result<()> {
    for &(part, default_fs, required) in WIPE_PARTITIONS {
        wipe_partition(session, part, default_fs, required)?;
    }
    Ok(())
}

fn wipe_partition(session: &DeviceSession, part: &str, default_fs: &str, required: bool) -> Result<()> {
    // 明确指定文件系统，避开 -w 依赖的 partition-type 查询
    let fs = session
        .getvar(&format!("partition-type:{}", part), true)
        .ok()
        .flatten()
        .filter(|t| matches!(t.as_str(), "f2fs" | "ext4"))
        .unwrap_or_else(|| default_fs.to_string());
    let format_cmd = format!("format:{}", fs);
    let formatted = session.run_fastboot(&[&format_cmd, part], Some(&format!("格式化 {}（{}）", part, fs)), true)?;
    if formatted.code == 0 {
        return Ok(());
    }

    let erased = session.run_fastboot(&["erase", part], Some(&format!("擦除 {}", part)), true)?;
    if erased.code == 0 {
        session.logger.write(&format!("  {} 已擦除，首次开机时系统会自动重新格式化", part));
        return Ok(());
    }

    let lower = erased.text.to_lowercase();
    let missing = ["does not exist", "no such", "not found", "unknown partition"].iter().any(|k| lower.contains(k));
    if !required && missing {
        session.logger.write(&format!("  手机没有 {} 分区，跳过", part));
        return Ok(());
    }
    bail!("无法清除 {}：\nformat：{}\nerase：{}", part, formatted.text, erased.text)
}

pub fn restore_dat_to_raw(
    profile: &FlashProfile,
    session: &DeviceSession,
    name: &str,
    dat: &Path,
    raw: &Path,
    app_handle: Option<&AppHandle>,
) -> Result<u64> {
    std::fs::create_dir_all(&profile.work_dir)?;
    let transfer = profile.super_dir.join(format!("{}.transfer.list", name));
    if !transfer.is_file() {
        bail!("缺少 {}.transfer.list，无法正确还原分区镜像", name);
    }
    if !dat.is_file() {
        bail!("缺少 {}.new.dat，无法正确还原分区镜像", name);
    }
    if session.dry_run {
        session.logger.write(&format!(
            "  ├─ [dry-run] sdat2img {:?} -> {:?}",
            transfer.file_name(),
            raw.file_name()
        ));
        File::create(raw)?;
        return Ok(0);
    }

    session
        .logger
        .write(&format!("sdat2img {:?} {:?} -> {:?}", transfer, dat, raw));

    let part_name = name.to_string();
    let handle_clone = app_handle.cloned();

    let out_size = sdat2img(&transfer, dat, raw, 4096, |done, total| {
        let pct = if total > 0 { (done * 100) / total } else { 0 };
        session.activity(
            &format!("正在还原 {} 镜像（{}%）", part_name, pct),
            Some(done as f64 / total.max(1) as f64),
        );
        if let Some(ref h) = handle_clone {
            let _ = h.emit(
                "partition_progress",
                serde_json::json!({
                    "name": part_name,
                    "done": done,
                    "total": total,
                    "percent": pct
                }),
            );
        }
    })?;

    session
        .logger
        .write(&format!("sdat2img {} raw 字节数: {}", name, out_size));
    Ok(out_size)
}

pub fn convert_dat_to_sparse(
    profile: &FlashProfile,
    session: &DeviceSession,
    name: &str,
    dat: &Path,
    sparse: &Path,
    pad_to_bytes: Option<u64>,
    app_handle: Option<&AppHandle>,
) -> Result<u64> {
    let raw = profile.work_dir.join(format!("{}.raw.img", name));
    let mut out_size = restore_dat_to_raw(profile, session, name, dat, &raw, app_handle)?;
    if session.dry_run {
        session.logger.write(&format!(
            "  ├─ [dry-run] img2simg {:?} -> {:?}",
            raw.file_name(),
            sparse.file_name()
        ));
        File::create(sparse)?;
        return Ok(logical_flash_size(pad_to_bytes.unwrap_or(0), None));
    }

    let target_size = logical_flash_size(out_size, pad_to_bytes);
    if target_size > out_size {
        let f = std::fs::OpenOptions::new().write(true).open(&raw)?;
        f.set_len(target_size)?;
        session.logger.write(&format!(
            "  │  {} 已补零到 {} 字节（避免 fastbootd 过小分区失败）",
            name, target_size
        ));
        out_size = target_size;
    }

    for attempt in 1..=3 {
        session.logger.write(&format!(
            "  │  img2simg：{} → sparse…（第 {} 次尝试）",
            name, attempt
        ));
        let started = Instant::now();
        session.activity(&format!("正在压缩 {} 镜像，大分区需要一两分钟…", name), None);
        if profile.uses_external_img2simg() {
            let raw_str = raw.display().to_string();
            let sparse_str = sparse.display().to_string();
            let res = run_process(
                &profile.img2simg(),
                &[&raw_str, &sparse_str],
                Some(&session.logger),
            )?;
            if res.code != 0 {
                bail!("img2simg 转换 {} 失败: {}", name, res.text);
            }
        } else {
            // 刷机包里的 img2simg 是 Windows 程序：其他系统用内置的转换
            raw_to_sparse(&raw, sparse, |done, total| {
                let pct = if total > 0 { done * 100 / total } else { 0 };
                session.activity(&format!("正在压缩 {} 镜像（{}%）", name, pct), None);
            })
            .with_context(|| format!("转换 {} 为 sparse 失败", name))?;
        }

        let sparse_bytes = sparse.metadata()?.len();
        session.logger.write(&format!(
            "  │  img2simg 已完成：{} sparse 字节，耗时 {:.1} 秒",
            sparse_bytes,
            started.elapsed().as_secs_f64()
        ));
        let safe_size = logical_size_for_sparse_payload(out_size, sparse_bytes);
        if safe_size == out_size {
            break;
        }

        let f = std::fs::OpenOptions::new().write(true).open(&raw)?;
        f.set_len(safe_size)?;
        let _ = std::fs::remove_file(sparse);
        session.logger.write(&format!(
            "  │  {} sparse 封装比逻辑分区大，已补零到 {} 字节后重试",
            name, safe_size
        ));
        out_size = safe_size;
        if attempt == 3 {
            bail!("{} sparse 封装尺寸连续超过逻辑分区，无法安全刷入", name);
        }
    }

    let _ = std::fs::remove_file(&raw);
    Ok(out_size)
}

pub fn prepare_wipe_super_source(
    profile: &FlashProfile,
    session: &DeviceSession,
    app_handle: Option<&AppHandle>,
) -> Result<PathBuf> {
    if let Some(ref name) = profile.wipe_super_dat {
        let dat = profile.super_dir.join(format!("{}.new.dat", name));
        let raw = profile.work_dir.join(format!("{}.raw.img", name));
        session
            .logger
            .write(&format!("  │  正在还原空 super：{}.new.dat", name));
        restore_dat_to_raw(profile, session, name, &dat, &raw, app_handle)?;
        return Ok(raw);
    }
    if let Some(ref img) = profile.wipe_super_image {
        return Ok(profile.images_dir.join(img));
    }
    bail!("线刷配置未指定空 super 的 IMG 或 DAT");
}

pub fn prepare_empty_super_flash_image(
    profile: &FlashProfile,
    session: &DeviceSession,
    app_handle: Option<&AppHandle>,
) -> Result<PathBuf> {
    std::fs::create_dir_all(&profile.work_dir)?;

    if let Some(ref name) = profile.wipe_super_dat {
        let dat = profile.super_dir.join(format!("{}.new.dat", name));
        let raw = profile.work_dir.join(format!("{}.raw.img", name));
        let sparse = profile.work_dir.join("super_empty.sparse.img");
        session.logger.write(&format!(
            "  │  从 {}.new.dat 生成物理 super sparse 镜像",
            name
        ));
        let logical_bytes = restore_dat_to_raw(profile, session, name, &dat, &raw, app_handle)?;
        build_android_sparse_from_raw(&raw, logical_bytes, &sparse, 16 * 1024 * 1024)?;
        let _ = std::fs::remove_file(&raw);
        session.logger.write(&format!(
            "  │  空 super sparse 已生成：{} 字节逻辑容量，{}",
            logical_bytes,
            sparse.display()
        ));
        return Ok(sparse);
    }

    let image = profile
        .wipe_super_image
        .as_ref()
        .map(|name| profile.images_dir.join(name))
        .ok_or_else(|| anyhow!("线刷配置未指定空 super 的 IMG 或 DAT"))?;
    if !image.is_file() {
        bail!("找不到空 super 刷写源：{:?}", image);
    }
    if is_android_sparse(&image) {
        return Ok(image);
    }

    let sparse = profile.work_dir.join("super_empty.sparse.img");
    let logical_bytes = image.metadata()?.len();
    build_android_sparse_from_raw(&image, logical_bytes, &sparse, 16 * 1024 * 1024)?;
    Ok(sparse)
}

pub fn flash_empty_super_bootloader(session: &mut DeviceSession, image: &Path) -> Result<()> {
    if !image.is_file() {
        bail!("空 super sparse 镜像不存在：{:?}", image);
    }

    let is_userspace = session
        .getvar("is-userspace", true)?
        .map_or(false, |value| value.to_lowercase() == "yes");
    if is_userspace {
        session
            .logger
            .write("  │  当前已在 fastbootd，先返回 bootloader 刷写物理 super");
        session.run_fastboot(&["reboot", "bootloader"], Some("返回 bootloader"), false)?;
        if !session.dry_run {
            session.wait_for_mode(false, 90)?;
        }
    }

    let image_path = image.display().to_string();
    let _ = session.run_fastboot(&["erase", "super"], Some("擦除物理 super"), true)?;
    session.run_fastboot(
        &["flash", "super", &image_path],
        Some("在 bootloader 刷入空 super"),
        false,
    )?;
    session.logger.write("  │  空 super 已写入物理分区");
    Ok(())
}

fn create_logical_partitions_from_profile(profile: &FlashProfile, session: &DeviceSession) -> bool {
    if profile.dynamic_partitions.is_empty() {
        return false;
    }
    let suffix = &profile.slot_suffix;
    let mut ok_any = false;
    for part in &profile.dynamic_partitions {
        let name = format!("{}{}", part.name, suffix);
        let size = logical_flash_size(part.pad_to_bytes.unwrap_or(part.dat_bytes), None);
        let _ = session.run_fastboot(&["delete-logical-partition", &name], None, true);
        let size_str = size.to_string();
        if let Ok(res) =
            session.run_fastboot(&["create-logical-partition", &name, &size_str], None, true)
        {
            if res.code == 0 {
                ok_any = true;
            }
        }
    }
    ok_any
}

fn clear_profile_logical_partitions(profile: &FlashProfile, session: &DeviceSession) {
    let selected_suffix = if profile.slot_suffix.is_empty() {
        ""
    } else {
        &profile.slot_suffix
    };
    let other_suffix = match selected_suffix {
        "_a" => "_b",
        "_b" => "_a",
        _ => "",
    };
    let mut names = Vec::new();
    for part in &profile.dynamic_partitions {
        let bases = [
            format!("{}{}", part.name, selected_suffix),
            format!("{}{}", part.name, other_suffix),
            part.name.clone(),
        ];
        for base in bases {
            for candidate in [
                base.clone(),
                format!("{}-cow", base),
                format!("{}_cow", base),
            ] {
                if !names.iter().any(|name| name == &candidate) {
                    names.push(candidate);
                }
            }
        }
    }

    session
        .logger
        .write("  │  清理现有动态逻辑分区（含另一槽位与 COW）以释放 super 空间");
    for name in names {
        let _ = session.run_fastboot(
            &["delete-logical-partition", &name],
            Some(&format!("删除逻辑分区 {}", name)),
            true,
        );
    }
}

pub fn wipe_or_init_super(
    profile: &FlashProfile,
    session: &DeviceSession,
    wipe_img: &Path,
) -> Result<()> {
    if !wipe_img.is_file() {
        bail!("找不到空 super 刷写源：{:?}", wipe_img);
    }

    let us = session.getvar("is-userspace", true)?.unwrap_or_default();
    if us != "yes" {
        session
            .logger
            .write("  │  未检测到 fastbootd，尝试重新进入…");
        session.enter_fastbootd()?;
    }

    let _ = session.run_fastboot(
        &["snapshot-update", "cancel"],
        Some("取消 Virtual A/B 快照"),
        true,
    );

    std::fs::create_dir_all(&profile.work_dir)?;
    let mut candidates: Vec<(&str, PathBuf)> = Vec::new();

    let wipe_meta = profile.work_dir.join("super_empty_wipe.img");
    match build_wipe_super_image(wipe_img, &wipe_meta, 16 * 1024 * 1024) {
        Ok(_) => {
            session.logger.write(&format!(
                "  │  已生成 wipe-super 元数据镜像（{:?} 字节）",
                wipe_meta.metadata()?.len()
            ));
            candidates.push(("wipe-super", wipe_meta));
        }
        Err(e) => {
            session
                .logger
                .write(&format!("  │  生成 wipe-super 镜像失败：{}", e));
            if !is_android_sparse(wipe_img) {
                candidates.push(("wipe-super", wipe_img.to_path_buf()));
            }
        }
    }

    if is_android_sparse(wipe_img) {
        candidates.push(("flash-super", wipe_img.to_path_buf()));
    }

    let mut last_error = String::new();
    for (mode, path) in candidates {
        let attempts = if mode == "flash-super" { 3 } else { 2 };
        let p_str = path.display().to_string();
        for attempt in 1..=attempts {
            let label = format!(
                "{} ← {:?}（第 {}/{} 次）",
                mode,
                path.file_name().unwrap_or_default(),
                attempt,
                attempts
            );
            let res = if mode == "wipe-super" {
                session.run_fastboot(&["wipe-super", &p_str], Some(&label), true)?
            } else {
                session.run_fastboot(&["flash", "super", &p_str], Some(&label), true)?
            };
            if res.code == 0 {
                session
                    .logger
                    .write(&format!("  │  空 super 初始化成功（{}）", mode));
                return Ok(());
            }
            last_error = res.text;
            if last_error.contains("No such file")
                || last_error.to_lowercase().contains("not found")
            {
                std::thread::sleep(Duration::from_secs(2 + attempt));
            } else {
                break;
            }
        }
        session
            .logger
            .write(&format!("  │  {} 未成功，尝试下一方案…", mode));
    }

    session
        .logger
        .write("  │  尝试按配置 create-logical-partition 创建逻辑分区…");
    if create_logical_partitions_from_profile(profile, session) {
        session
            .logger
            .write("  │  逻辑分区已创建，继续刷写动态分区");
        return Ok(());
    }

    bail!(
        "在 fastbootd 初始化空 super 失败。\n最后错误：{}",
        last_error
    );
}

pub fn flash_dynamic_partition_image(
    session: &DeviceSession,
    partition: &str,
    image: &Path,
    logical_size: u64,
) -> Result<()> {
    let small = logical_size <= SMALL_LOGICAL_RECREATE_BYTES;
    ensure_logical_partition(session, partition, logical_size, small)?;
    let img_str = image.display().to_string();
    let res = session.run_fastboot(
        &["flash", partition, &img_str],
        Some(&format!("刷入 {}", partition)),
        true,
    )?;
    if res.code == 0 {
        return Ok(());
    }

    if is_overflow_flash_error(&res.text) || small {
        let retry_size = logical_size.max(MIN_LOGICAL_FLASH_BYTES);
        session
            .logger
            .write("  │  逻辑分区写入失败，正在重建后重试…");
        ensure_logical_partition(session, partition, retry_size, true)?;
        let res2 = session.run_fastboot(
            &["flash", partition, &img_str],
            Some(&format!("刷入 {}（重试）", partition)),
            true,
        )?;
        if res2.code == 0 {
            return Ok(());
        }
        bail!(
            "刷入 {} 失败（{}）：flash {} {:?}\n{}",
            partition,
            res2.code,
            partition,
            image,
            res2.text
        );
    }

    bail!(
        "刷入 {} 失败（{}）：flash {} {:?}\n{}",
        partition,
        res.code,
        partition,
        image,
        res.text
    );
}

/// 单个动态分区内部各步骤占的比例：还原 DAT、压缩成 sparse，其余为刷入。
const CONVERT_SHARE: f64 = 0.30;
const SPARSE_SHARE: f64 = 0.15;

/// 刷入 super 和全部动态分区。`progress` 是这一阶段在整体进度里的 (起点, 终点) 百分比。
pub fn flash_dynamic_partitions(
    profile: &FlashProfile,
    session: &mut DeviceSession,
    app_handle: Option<&AppHandle>,
    progress: (f64, f64),
) -> Result<()> {
    let (start, end) = progress;
    let width = (end - start).max(0.0);
    // 前 5% 留给空 super 和进入 fastbootd，其余按各分区大小分配
    let parts_start = start + width * 0.05;
    let parts_width = width * 0.95;

    session.set_scope(start, width * 0.03);
    session.activity("正在准备空 super 镜像…", Some(0.0));
    let empty_super = prepare_empty_super_flash_image(profile, session, app_handle)?;
    flash_empty_super_bootloader(session, &empty_super)?;

    session.clear_scope();
    session.enter_fastbootd()?;

    clear_profile_logical_partitions(profile, session);

    let _ = std::fs::remove_dir_all(&profile.work_dir);
    std::fs::create_dir_all(&profile.work_dir)?;

    let total = profile.dynamic_partitions.len();
    let total_bytes: u64 = profile.dynamic_partitions.iter().map(|p| p.dat_bytes.max(1)).sum();
    let mut done_bytes = 0u64;
    for (i, part) in profile.dynamic_partitions.iter().enumerate() {
        let index = i + 1;
        let target = format!("{}{}", part.name, profile.slot_suffix);
        let dat = profile.super_dir.join(format!("{}.new.dat", part.name));
        let sparse = profile.work_dir.join(format!("{}.img", part.name));
        session.logger.write(&format!(
            "  ├─ [{}/{}] 转换与刷写 {} DAT → sparse",
            index, total, part.name
        ));

        let part_start = parts_start + parts_width * (done_bytes as f64 / total_bytes as f64);
        let part_width = parts_width * (part.dat_bytes.max(1) as f64 / total_bytes as f64);
        if let Some(h) = app_handle {
            let _ = h.emit(
                "flash_step",
                serde_json::json!({ "index": index, "total": total, "label": format!("写入 {}", part.name), "percent": part_start }),
            );
        }

        session.set_scope(part_start, part_width * CONVERT_SHARE);
        let flashed_size = convert_dat_to_sparse(
            profile,
            session,
            &part.name,
            &dat,
            &sparse,
            part.pad_to_bytes,
            app_handle,
        )?;

        let flash_start = part_start + part_width * (CONVERT_SHARE + SPARSE_SHARE);
        session.set_scope(flash_start, part_width * (1.0 - CONVERT_SHARE - SPARSE_SHARE));
        session.activity(&format!("正在刷入 {}…", target), Some(0.0));
        flash_dynamic_partition_image(session, &target, &sparse, flashed_size)?;
        let _ = std::fs::remove_file(&sparse);
        done_bytes += part.dat_bytes.max(1);
    }
    session.clear_scope();

    let _ = std::fs::remove_dir_all(&profile.work_dir);

    session.run_fastboot(&["reboot", "bootloader"], Some("返回 bootloader"), false)?;
    if !session.dry_run {
        session.wait_for_mode(false, 90)?;
    }

    Ok(())
}

pub fn initialize_crc(profile: &FlashProfile, session: &DeviceSession) -> Result<()> {
    if !profile.flash_crc_lists {
        return Ok(());
    }
    if let Ok(Some(crc)) = session.getvar("crc", true) {
        if crc == "1" {
            let crc_img = profile
                .images_dir
                .join(&profile.crc_list_file)
                .display()
                .to_string();
            let sparse_crc_img = profile
                .images_dir
                .join(&profile.sparse_crc_list_file)
                .display()
                .to_string();
            let _ = session.run_fastboot(
                &["flash", "crclist", &crc_img],
                Some("加载普通镜像 CRC 表"),
                true,
            );
            let _ = session.run_fastboot(
                &["flash", "sparsecrclist", &sparse_crc_img],
                Some("加载 sparse 镜像 CRC 表"),
                true,
            );
        }
    }
    Ok(())
}

/// 各阶段在整体进度条上的起点（百分比）；最后一项是全部完成。
/// 写入系统分区（super）耗时最长，占了大部分。
const STAGE_PERCENT: [f64; 7] = [0.0, 2.0, 9.0, 13.0, 93.0, 98.0, 100.0];

/// 依次执行一组镜像操作，进度均匀分布在 `[start, end]`。
fn run_image_ops(profile: &FlashProfile, session: &DeviceSession, ops: &[ImageOp], start: f64, end: f64) -> Result<()> {
    let step = (end - start) / ops.len().max(1) as f64;
    for (i, op) in ops.iter().enumerate() {
        session.set_scope(start + step * i as f64, step);
        run_image_op(profile, session, op)?;
    }
    session.clear_scope();
    Ok(())
}

pub fn execute_flash_pipeline(
    profile: &FlashProfile,
    mut session: DeviceSession,
    preserve_data: bool,
    app_handle: Option<&AppHandle>,
) -> Result<bool> {
    let emit_stage = |stage: u32, title: &str| {
        if let Some(h) = app_handle {
            let _ = h.emit(
                "flash_stage",
                serde_json::json!({
                    "stage": stage,
                    "total": 6,
                    "title": title,
                    "percent": STAGE_PERCENT[stage as usize - 1]
                }),
            );
        }
    };

    // Stage 1: Preflight
    emit_stage(1, "安全预检与环境确认");
    validate_package(profile, preserve_data)?;

    let chosen_serial = session.serial.clone();
    let report = gather_environment(profile, &mut session, chosen_serial.as_deref())?;
    if !report.super_ready {
        bail!(
            "super 只有 {} 字节，未达到要求的 {} 字节。请先运行独立扩容工具。",
            report.super_bytes,
            profile.minimum_super_bytes
        );
    }

    if report.is_userspace {
        session.run_fastboot(
            &["reboot", "bootloader"],
            Some("从 fastbootd 返回 bootloader"),
            false,
        )?;
        if !session.dry_run {
            session.wait_for_mode(false, 90)?;
        }
    }

    if let Some(pkg_anti) = read_package_anti(profile)? {
        let mut dev_anti = 0u32;
        if let Some(ref a_str) = report.anti {
            if let Ok(num) = a_str.trim().parse::<u32>() {
                dev_anti = num;
            }
        }
        if dev_anti > pkg_anti {
            bail!(
                "Anti rollback 检查失败：设备={}，刷机包={}。",
                dev_anti,
                pkg_anti
            );
        }
        session.logger.write(&format!(
            "Anti check OK: device={}, package={}",
            dev_anti, pkg_anti
        ));
    }

    initialize_crc(profile, &session)?;

    // Stage 2: Firmware
    emit_stage(2, "固件与擦除操作");
    for name in &profile.erase_if_present {
        if let Ok(Some(ptype)) = session.getvar(&format!("partition-type:{}", name), true) {
            if ptype == "raw" {
                session.run_fastboot(&["erase", name], Some(&format!("擦除 {}", name)), true)?;
            }
        }
    }
    for name in &profile.pre_erase {
        session.run_fastboot(&["erase", name], Some(&format!("擦除 {}", name)), true)?;
    }
    run_image_ops(profile, &session, &profile.firmware, STAGE_PERCENT[1], STAGE_PERCENT[2])?;

    // Stage 3: Boot Chain
    emit_stage(3, "补齐 fastbootd 启动链");
    run_image_ops(profile, &session, &profile.boot_chain, STAGE_PERCENT[2], STAGE_PERCENT[3])?;
    if let Some(ref slot) = profile.set_active_slot {
        session.run_fastboot(
            &["set_active", slot],
            Some(&format!("预设活动槽位 {}", slot)),
            true,
        )?;
    }

    // Stage 4: Super & Dynamic
    emit_stage(4, "super 与动态分区刷写");
    if !profile.dynamic_partitions.is_empty() {
        flash_dynamic_partitions(profile, &mut session, app_handle, (STAGE_PERCENT[3], STAGE_PERCENT[4]))?;
    }

    // Stage 5: Final Data
    emit_stage(
        5,
        if preserve_data {
            "保留数据分区处理"
        } else {
            "数据分区与最终槽位"
        },
    );
    for op in &profile.final_data {
        if preserve_data && is_preserved_data_partition(&op.partition) {
            session.logger.write(&format!(
                "  ├─ [更新模式] 跳过 {} {}",
                op.action, op.partition
            ));
            continue;
        }
        if !preserve_data && op.action == "erase" && is_preserved_data_partition(&op.partition) {
            session.logger.write(&format!(
                "  ├─ 延后 {}，统一使用 fastboot -w 格式化数据",
                op.partition
            ));
            continue;
        }
        run_image_op(profile, &session, op)?;
    }
    if !preserve_data {
        wipe_userdata(&session)?;
    }
    if let Some(ref slot) = profile.set_active_slot {
        session.run_fastboot(
            &["set_active", slot],
            Some(&format!("设置最终活动槽位 {}", slot)),
            true,
        )?;
    }

    // Stage 6: Complete
    emit_stage(6, "刷写圆满完成");
    session.logger.write("=== 刷机流程全部完成 ===");

    session.reboot_to_system(profile.reboot_after_success)
}
