use crate::config::FlashProfile;
use crate::device::DeviceSession;
use crate::expand::ExpandProgress;
use crate::flash::{
    is_overflow_flash_error, logical_flash_size, recreate_logical_partition, wipe_userdata,
    FlashResult, WipeOutcome, MIN_LOGICAL_FLASH_BYTES,
};
use crate::sdat2img::sdat2img;
use crate::sparse::is_android_sparse;
use anyhow::{anyhow, bail, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};

pub fn ensure_fastbootd(session: &DeviceSession) -> Result<()> {
    session.enter_fastbootd()
}

pub fn discover_id_candidates(rom_root: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let re_id = regex::Regex::new(r"(?i)\bid\b|mi_ext").unwrap();
    if let Ok(entries) = std::fs::read_dir(rom_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if (ext == "zip" || ext == "img") && re_id.is_match(name) {
                    candidates.push(p);
                }
            }
        }
    }
    candidates
}

pub fn resolve_id_input(input_path: &Path, work_dir: &Path) -> Result<PathBuf> {
    if !input_path.is_file() {
        bail!("指定的 ID 文件不存在：{:?}", input_path);
    }
    let ext = input_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if ext == "img" {
        return Ok(input_path.to_path_buf());
    }
    if ext != "zip" {
        bail!("ID 补丁只支持 .zip 或 .img 文件");
    }

    std::fs::create_dir_all(work_dir)?;
    let file = File::open(input_path).with_context(|| format!("无法打开 zip：{:?}", input_path))?;
    let mut archive =
        zip::ZipArchive::new(file).with_context(|| format!("无效 zip 压缩包：{:?}", input_path))?;

    let mut dat_file: Option<String> = None;
    let mut tf_file: Option<String> = None;

    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if name.ends_with("mi_ext.new.dat") {
            dat_file = Some(name);
        } else if name.ends_with("mi_ext.transfer.list") {
            tf_file = Some(name);
        }
    }

    let dat_name = dat_file.ok_or_else(|| anyhow!("ID zip 中未找到 mi_ext.new.dat"))?;
    let tf_name = tf_file.ok_or_else(|| anyhow!("ID zip 中未找到 mi_ext.transfer.list"))?;

    let extracted_dat = work_dir.join("id_mi_ext.new.dat");
    let extracted_tf = work_dir.join("id_mi_ext.transfer.list");

    {
        let mut z_dat = archive.by_name(&dat_name)?;
        let mut out = File::create(&extracted_dat)?;
        std::io::copy(&mut z_dat, &mut out)?;
    }
    {
        let mut z_tf = archive.by_name(&tf_name)?;
        let mut out = File::create(&extracted_tf)?;
        std::io::copy(&mut z_tf, &mut out)?;
    }

    let raw_out = work_dir.join("id_mi_ext.raw.img");
    sdat2img(&extracted_tf, &extracted_dat, &raw_out, 4096, |_, _| {})?;

    let _ = std::fs::remove_file(&extracted_dat);
    let _ = std::fs::remove_file(&extracted_tf);

    Ok(raw_out)
}

fn pad_image_file(src: &Path, work_dir: &Path, target: u64) -> Result<PathBuf> {
    let mut data = std::fs::read(src)?;
    if is_android_sparse(src) {
        bail!("sparse 格式无法直接补零");
    }
    if (data.len() as u64) < target {
        data.resize(target as usize, 0);
    }
    std::fs::create_dir_all(work_dir)?;
    let out = work_dir.join("mi_ext-padded.img");
    std::fs::write(&out, &data)?;
    Ok(out)
}

/// fastbootd 报告的当前槽位，统一成 "a" / "b"；读不到或不是 A/B 时为 None。
pub fn normalize_slot(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(|s| s.trim().trim_start_matches('_').to_ascii_lowercase()) {
        Some(s) if s == "a" => Some("a"),
        Some(s) if s == "b" => Some("b"),
        _ => None,
    }
}

/// 要写入的 mi_ext 分区与是否必须成功。
///
/// 授权只看开机槽位的 mi_ext：当前槽位排第一且必须成功；另一个槽位尽量写上，
/// 失败只警告。读不到当前槽位时两个都必须成功，保证无论从哪个槽位开机都带 ID。
pub fn id_flash_targets(current_slot: Option<&str>) -> Vec<(&'static str, bool)> {
    match normalize_slot(current_slot) {
        Some("a") => vec![("mi_ext_a", true), ("mi_ext_b", false)],
        Some("b") => vec![("mi_ext_b", true), ("mi_ext_a", false)],
        _ => vec![("mi_ext_a", true), ("mi_ext_b", true)],
    }
}

/// fastbootd 拒绝改动态分区时，系统更新的快照还没合并完是最常见的原因。
fn flash_failure_hint(text: &str) -> &'static str {
    let lowered = text.to_lowercase();
    if lowered.contains("snapshot") || lowered.contains("merge") {
        "\n提示：系统更新还没有合并完成。请先正常开机，等几分钟让更新合并完，再重新刷入 ID 补丁。"
    } else {
        ""
    }
}

pub fn flash_mi_ext_image(
    session: &DeviceSession,
    image: &Path,
    work_dir: &Path,
    current_slot: Option<&str>,
) -> Result<()> {
    if !image.is_file() {
        bail!("ID 镜像不存在：{:?}", image);
    }

    let is_sparse = is_android_sparse(image);
    let raw_size = image.metadata()?.len();
    let flash_path = if !is_sparse && raw_size < MIN_LOGICAL_FLASH_BYTES {
        pad_image_file(image, work_dir, MIN_LOGICAL_FLASH_BYTES)?
    } else {
        image.to_path_buf()
    };

    let size = logical_flash_size(flash_path.metadata()?.len(), None);
    session.logger.write(&format!(
        "  ID 镜像：{:?}  ({} 字节，逻辑分区 {})",
        flash_path,
        flash_path.metadata()?.len(),
        size
    ));

    match normalize_slot(current_slot) {
        Some(slot) => session.logger.write(&format!(
            "  当前槽位 {}：先写 mi_ext_{}，另一个槽位尽量同步，不切换活动槽位",
            slot, slot
        )),
        None => session
            .logger
            .write("  读不到当前槽位：mi_ext_a 与 mi_ext_b 都必须写入成功"),
    }

    for (part, required) in id_flash_targets(current_slot) {
        match flash_one_mi_ext(session, part, &flash_path, size, is_sparse, work_dir) {
            Ok(()) => {}
            Err(err) if !required => {
                session
                    .logger
                    .write(&format!("  警告：{} 未写入（不影响当前槽位开机）：{:#}", part, err));
            }
            Err(err) => return Err(err),
        }
    }

    // 不再 set_active：ID 只换 mi_ext，开机槽位保持刷入前的状态。以前固定切到 A 槽，
    // 走过 OTA、正在 B 槽的手机会被切回旧系统。
    Ok(())
}

fn flash_one_mi_ext(
    session: &DeviceSession,
    part: &str,
    flash_path: &Path,
    size: u64,
    is_sparse: bool,
    work_dir: &Path,
) -> Result<()> {
    recreate_logical_partition(session, part, size)
        .map_err(|err| anyhow!("{:#}{}", err, flash_failure_hint(&format!("{:#}", err))))?;
    let p_str = flash_path.display().to_string();
    let res = session.run_fastboot(
        &["flash", part, &p_str],
        Some(&format!("刷入 {}", part)),
        true,
    )?;
    if res.code == 0 {
        session.logger.write(&format!("  {} 完成", part));
        return Ok(());
    }

    if is_overflow_flash_error(&res.text) && !is_sparse {
        session
            .logger
            .write(&format!("  {} 仍过小，尝试 8MiB 补零…", part));
        let padded = pad_image_file(flash_path, work_dir, 8 * 1024 * 1024)?;
        let retry_size = logical_flash_size(padded.metadata()?.len(), None);
        recreate_logical_partition(session, part, retry_size)?;
        let p_str2 = padded.display().to_string();
        let res2 = session.run_fastboot(
            &["flash", part, &p_str2],
            Some(&format!("刷入 {}（8MiB padded）", part)),
            true,
        )?;
        if res2.code == 0 {
            session.logger.write(&format!("  {} 完成（padded）", part));
            return Ok(());
        }
        bail!("刷入 {} 失败：\n{}{}", part, res2.text, flash_failure_hint(&res2.text));
    }

    bail!("刷入 {} 失败：\n{}{}", part, res.text, flash_failure_hint(&res.text));
}

pub fn format_userdata_metadata(session: &DeviceSession) -> WipeOutcome {
    session.logger.write("  格式化 Data（fastboot -w）…");
    wipe_userdata(session)
}

/// ID 刷入的步骤，按是否清除数据 / 是否重启组合。
const ID_STEPS: [&[&str]; 4] = [
    &["连接手机", "校验机型", "进入 Fastbootd", "刷入 mi_ext"],
    &["连接手机", "校验机型", "进入 Fastbootd", "刷入 mi_ext", "重启手机"],
    &["连接手机", "校验机型", "进入 Fastbootd", "刷入 mi_ext", "清除数据"],
    &["连接手机", "校验机型", "进入 Fastbootd", "刷入 mi_ext", "清除数据", "重启手机"],
];

pub fn run_id_flash(
    profile: &FlashProfile,
    session: &mut DeviceSession,
    id_file: &Path,
    format_data: bool,
    reboot: bool,
) -> Result<FlashResult> {
    let steps = ID_STEPS[(format_data as usize) * 2 + reboot as usize];
    let mark = |session: &DeviceSession, step: &str| {
        let current = steps.iter().position(|s| *s == step).unwrap_or(steps.len());
        session.logger.emit("expand_progress", ExpandProgress { phase: "id", steps, current, detail: None });
    };

    mark(session, "连接手机");
    let chosen_serial = session.serial.clone();
    session.select_device(chosen_serial.as_deref())?;
    mark(session, "校验机型");
    let product = session
        .getvar("product", false)?
        .ok_or_else(|| anyhow!("无法读取机型 product 代号"))?;
    if !profile.codenames.iter().any(|c| c == &product) {
        bail!(
            "机型不匹配：检测到 {}，支持：{}",
            product,
            profile.codenames.join(", ")
        );
    }

    mark(session, "进入 Fastbootd");
    ensure_fastbootd(session)?;
    mark(session, "刷入 mi_ext");
    let resolved = resolve_id_input(id_file, &profile.work_dir)?;
    let current_slot = session.getvar("current-slot", true)?;
    flash_mi_ext_image(session, &resolved, &profile.work_dir, current_slot.as_deref())?;
    session.logger.write("  ID 补丁刷入完成。");

    let mut wipe = WipeOutcome::Skipped;
    if format_data {
        mark(session, "清除数据");
        wipe = format_userdata_metadata(session);
    }
    if wipe == WipeOutcome::Failed {
        // 带着旧数据开机多半进不了系统：留在 Fastboot，让用户先清除数据
        session.logger.write("  ID 补丁已刷入，但数据没有清除成功；手机保持在 Fastboot，不自动重启。");
        mark(session, "");
        return Ok(FlashResult { rebooted: false, wipe });
    }

    if reboot {
        mark(session, "重启手机");
    }
    let rebooted = session.reboot_to_system(reboot)?;
    mark(session, "");
    Ok(FlashResult { rebooted, wipe })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_values_from_fastbootd_are_normalized() {
        assert_eq!(normalize_slot(Some("a")), Some("a"));
        assert_eq!(normalize_slot(Some("_b")), Some("b"));
        assert_eq!(normalize_slot(Some(" B ")), Some("b"));
        assert_eq!(normalize_slot(Some("")), None);
        assert_eq!(normalize_slot(Some("c")), None);
        assert_eq!(normalize_slot(None), None);
    }

    #[test]
    fn current_slot_is_written_first_and_required() {
        assert_eq!(
            id_flash_targets(Some("b")),
            vec![("mi_ext_b", true), ("mi_ext_a", false)]
        );
        assert_eq!(
            id_flash_targets(Some("_a")),
            vec![("mi_ext_a", true), ("mi_ext_b", false)]
        );
    }

    #[test]
    fn unknown_slot_requires_both_partitions() {
        assert_eq!(
            id_flash_targets(None),
            vec![("mi_ext_a", true), ("mi_ext_b", true)]
        );
    }

    #[test]
    fn snapshot_merge_failure_gets_hint() {
        assert!(flash_failure_hint("FAILED (remote: 'Cannot create partitions during snapshot merge')")
            .contains("合并"));
        assert!(flash_failure_hint("FAILED (remote: 'Value too large')").is_empty());
    }
}
