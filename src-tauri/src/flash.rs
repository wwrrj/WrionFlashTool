use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Serialize;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SendError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

use crate::config::{DynamicPartition, FlashProfile, ImageOp};
use crate::device::{
    parse_img2simg_record, parse_size, parse_unlocked, run_process_with, DetailKind, DetailProgress, DeviceSession, EnvReport,
    FastbootRun, ProgressMeter, ProcessResult, RunOptions, SpeedMeter, IMG2SIMG_PROGRESS_ENV,
};
use crate::package::{is_preserved_data_partition, read_package_anti, validate_package};
use crate::logger::Logger;
use crate::sdat2img::{parse_transfer_list, sdat2img, DatImageReader};
use crate::sparse::{
    build_android_sparse_from_raw, build_wipe_super_image, is_android_sparse, raw_to_sparse, verify_sparse_image,
    write_sparse,
};

pub const MIN_LOGICAL_FLASH_BYTES: u64 = 1024 * 1024;
pub const SMALL_LOGICAL_RECREATE_BYTES: u64 = 8 * 1024 * 1024;
/// 转 sparse 前给原始镜像预留的余量，足够放下 sparse 文件头和约五千个分块头。
pub const SPARSE_HEADROOM_BYTES: u64 = 64 * 1024;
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
    let res = create_logical_partition(session, name, size_bytes)?;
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
            // 分区不存在：直接创建，省掉一条删除命令；创建失败（例如其实存在但打不开）再删除重建
            session.logger.write(&format!("  │  {} 尚不存在，直接创建", partition));
            if create_logical_partition(session, partition, required_bytes)?.code == 0 {
                return Ok(());
            }
            session.logger.write(&format!("  │  直接创建 {} 失败，改为删除并重建", partition));
        }
    }

    recreate_logical_partition(session, partition, required_bytes)
}

fn create_logical_partition(session: &DeviceSession, name: &str, size_bytes: u64) -> Result<ProcessResult> {
    let size_str = size_bytes.to_string();
    session.run_fastboot(
        &["create-logical-partition", name, &size_str],
        Some(&format!("create-logical-partition {} {}", name, size_bytes)),
        true,
    )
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
    // 只用于提示用户，读不到不影响检查
    let unlocked = session.getvar("unlocked", true)?.as_deref().and_then(parse_unlocked);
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
        unlocked,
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

/// 清除用户数据的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WipeOutcome {
    /// 没有清除（保留数据更新）
    Skipped,
    /// 已在 fastboot 下清除
    Done,
    /// 已让 Recovery 在下次重启时清除（fastboot 下无法直接清除时的最后办法）
    ViaRecovery,
    /// 所有办法都失败，数据没有清除
    Failed,
}

/// 清除用户数据时依次处理的分区：(分区, 是否必须清除成功)。
/// metadata / cache 很多机型没有，或 bootloader 不允许擦除；`fastboot -w` 自己也会忽略它们的失败。
const WIPE_PARTITIONS: &[(&str, bool)] = &[("userdata", true), ("metadata", false), ("cache", false)];

/// `fastboot -w` / `format` 的运行环境。
///
/// fastboot 生成文件系统镜像时，会把自己的目录和临时文件路径直接拼进命令行去调用
/// make_f2fs / mke2fs：路径里有空格或中文（例如 Windows 用户名）就会失败，
/// 报 “Cannot generate image for userdata”。所以这里换用路径安全的工具副本和临时目录。
struct FormatEnv {
    fastboot: PathBuf,
    envs: Vec<(String, std::ffi::OsString)>,
}

impl FormatEnv {
    fn prepare(session: &DeviceSession) -> Self {
        let (fastboot, temp) = crate::platform_tools::format_env(&session.fastboot);
        if fastboot != session.fastboot {
            session.logger.write(&format!("  │  工具路径含空格或非英文字符，清除数据改用副本：{}", fastboot.display()));
        }
        let mut envs = Vec::new();
        if let Some(dir) = temp {
            session.logger.write(&format!("  │  临时目录含空格或非英文字符，清除数据改用：{}", dir.display()));
            envs.push(("TMP".to_string(), dir.clone().into_os_string()));
            envs.push(("TEMP".to_string(), dir.into_os_string()));
        }
        Self { fastboot, envs }
    }

    fn run(&self, session: &DeviceSession, args: &[&str], label: &str) -> Result<ProcessResult> {
        session.run_fastboot_with(
            args,
            FastbootRun {
                label: Some(label),
                allow_failure: true,
                program: Some(&self.fastboot),
                envs: self.envs.clone(),
                ..Default::default()
            },
        )
    }
}

/// fastboot 的输出里是否确认擦除或写入了 `partition`。
/// `fastboot -w` 读不到分区类型时会直接跳过该分区，但仍然返回成功。
pub fn fastboot_wiped(text: &str, partition: &str) -> bool {
    let pattern = format!(r"(?i)(erasing|writing) '{}'\s+OKAY", regex::escape(partition));
    Regex::new(&pattern).map_or(false, |re| re.is_match(text))
}

/// 清除用户数据，依次尝试：
/// 1. `fastboot -w`
/// 2. 逐个分区 `format:<类型>` → `erase`
/// 3. 处于 fastbootd 时回到 bootloader，再试一遍 1、2
/// 4. 往 misc 写入 Recovery 指令，让手机下次重启时由 Recovery 清除
///
/// 不会返回错误：系统此时已经刷完，清除失败由调用方提示用户手动处理，而不是让整次刷入作废。
pub fn wipe_userdata(session: &DeviceSession) -> WipeOutcome {
    if session.dry_run {
        let _ = session.run_fastboot(&["-w"], Some("fastboot -w 清除 userdata / metadata"), true);
        return WipeOutcome::Done;
    }
    session.clear_scope();
    let env = FormatEnv::prepare(session);
    if wipe_in_current_mode(session, &env) {
        return WipeOutcome::Done;
    }

    if session.probe_mode() == Some(true) {
        session.logger.write("[兜底] 当前在 fastbootd，切换到 bootloader 后重试…");
        let switched = session
            .run_fastboot(&["reboot", "bootloader"], Some("重启到 bootloader"), false)
            .and_then(|_| session.wait_for_mode(false, 90));
        match switched {
            Ok(()) if wipe_in_current_mode(session, &env) => return WipeOutcome::Done,
            Ok(()) => {}
            Err(e) => session.logger.write(&format!("  切换到 bootloader 失败：{:#}", e)),
        }
    }

    if request_recovery_wipe(session) {
        return WipeOutcome::ViaRecovery;
    }
    session.logger.write("[失败] 清除数据失败：fastboot -w、format、erase 和 Recovery 指令都没有成功。");
    WipeOutcome::Failed
}

fn wipe_in_current_mode(session: &DeviceSession, env: &FormatEnv) -> bool {
    match env.run(session, &["-w"], "fastboot -w 清除 userdata / metadata") {
        Ok(res) if res.code == 0 && fastboot_wiped(&res.text, "userdata") => return true,
        Ok(res) if res.code == 0 => session
            .logger
            .write("[兜底] fastboot -w 没有报错，但没有实际清除 userdata，改为逐个分区清除…"),
        Ok(res) => session
            .logger
            .write(&format!("[兜底] fastboot -w 失败（{}），改为逐个分区清除…", res.code)),
        Err(e) => session.logger.write(&format!("[兜底] fastboot -w 无法执行（{:#}），改为逐个分区清除…", e)),
    }
    // 有未完成的系统更新（Virtual A/B 快照）时，bootloader 会拒绝擦除 userdata
    let _ = session.run_fastboot(&["snapshot-update", "cancel"], Some("取消未完成的系统更新快照"), true);

    for &(part, required) in WIPE_PARTITIONS {
        if let Err(reason) = wipe_partition(session, env, part, required) {
            if required {
                session.logger.write(&format!("  无法清除 {}：\n{}", part, reason));
                return false;
            }
            session.logger.write(&format!("  [警告] {} 没有清除成功，已跳过（不影响开机）：{}", part, reason));
        }
    }
    true
}

/// 清除单个分区。分区是否存在以手机的回答为准，不靠猜报错文字。
fn wipe_partition(session: &DeviceSession, env: &FormatEnv, part: &str, required: bool) -> std::result::Result<(), String> {
    let getvar = |name: &str| session.getvar(&format!("{}:{}", name, part), true).ok().flatten();
    let fs_type = getvar("partition-type");
    if !required && fs_type.is_none() && getvar("partition-size").is_none() {
        session.logger.write(&format!("  手机没有 {} 分区，跳过", part));
        return Ok(());
    }

    let mut errors = Vec::new();
    let last_line = |text: &str| text.lines().last().unwrap_or("").trim().to_string();
    // format 需要知道文件系统类型；手机没有报告时只能 erase
    if let Some(fs) = fs_type.filter(|t| matches!(t.as_str(), "f2fs" | "ext4")) {
        match env.run(session, &[&format!("format:{}", fs), part], &format!("格式化 {}（{}）", part, fs)) {
            Ok(res) if res.code == 0 => return Ok(()),
            Ok(res) => errors.push(format!("format：{}", last_line(&res.text))),
            Err(e) => errors.push(format!("format：{:#}", e)),
        }
    }
    match session.run_fastboot(&["erase", part], Some(&format!("擦除 {}", part)), true) {
        Ok(res) if res.code == 0 => {
            session.logger.write(&format!("  {} 已擦除，首次开机时系统会自动重新格式化", part));
            Ok(())
        }
        Ok(res) => {
            errors.push(format!("erase：{}", last_line(&res.text)));
            Err(errors.join("\n"))
        }
        Err(e) => {
            errors.push(format!("erase：{:#}", e));
            Err(errors.join("\n"))
        }
    }
}

/// misc 分区开头的 bootloader message（command[32] status[32] recovery[768] …，共 2048 字节）：
/// 让手机下次启动进入 Recovery 并执行 `--wipe_data`，与在系统设置里“恢复出厂设置”走的是同一条路。
pub fn recovery_wipe_message() -> Vec<u8> {
    let mut data = vec![0u8; 2048];
    let command = b"boot-recovery";
    let recovery = b"recovery\n--wipe_data\n";
    data[..command.len()].copy_from_slice(command);
    data[64..64 + recovery.len()].copy_from_slice(recovery);
    data
}

fn request_recovery_wipe(session: &DeviceSession) -> bool {
    session.logger.write("[兜底] fastboot 下无法直接清除数据，改为让 Recovery 在下次重启时清除…");
    let path = std::env::temp_dir().join(format!("wrion-wipe-misc-{}.img", std::process::id()));
    if let Err(e) = std::fs::write(&path, recovery_wipe_message()) {
        session.logger.write(&format!("  无法生成 Recovery 指令文件：{}", e));
        return false;
    }
    let path_arg = path.display().to_string();
    let res = session.run_fastboot(&["flash", "misc", &path_arg], Some("写入 Recovery 清除数据指令（misc）"), true);
    let _ = std::fs::remove_file(&path);
    let ok = res.is_ok_and(|r| r.code == 0);
    if ok {
        session.logger.write("  已写入：手机下次重启会先进入 Recovery 自动清除数据，然后再开机。");
    }
    ok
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
    // 文字保持不变，百分比、速度和剩余时间放在进度明细里，界面不会每 1% 换一次文字
    let text = format!("正在还原 {} 镜像…", name);
    let mut meter = ProgressMeter::new(DetailKind::Restore);

    let out_size = sdat2img(&transfer, dat, raw, 4096, |done, total| {
        let pct = if total > 0 { (done * 100) / total } else { 0 };
        let detail = meter.sample(done, total);
        session.activity_detail(&text, Some(done as f64 / total.max(1) as f64), Some(detail));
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

/// 转换镜像时写日志、上报进度的方式。转换可能在后台线程进行，那里不能用 DeviceSession。
pub struct ConvertCtx<'a> {
    pub logger: &'a Logger,
    pub dry_run: bool,
    /// (说明文字, 这次准备内的完成比例 0–1, 进度明细)
    pub report: &'a dyn Fn(&str, f64, Option<DetailProgress>),
    /// 置位后尽快停止（刷入出错、已经不需要这个镜像时）
    pub cancel: Option<&'a AtomicBool>,
}

impl ConvertCtx<'_> {
    fn cancelled(&self) -> Result<()> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            bail!("已取消");
        }
        Ok(())
    }

    /// 在这次准备的 `[from, to]` 比例范围内执行 `f`。
    fn within<R>(&self, from: f64, to: f64, f: impl FnOnce(&ConvertCtx) -> R) -> R {
        let report = |text: &str, x: f64, detail: Option<DetailProgress>| {
            (self.report)(text, from + (to - from) * x.clamp(0.0, 1.0), detail)
        };
        f(&ConvertCtx { logger: self.logger, dry_run: self.dry_run, report: &report, cancel: self.cancel })
    }
}

/// DAT 动态分区：按 transfer.list 把 new.dat 直接写成 sparse 镜像，不落地原始镜像。
/// 以前要先还原出完整的原始镜像，再由 img2simg 读一遍、写一遍；现在只读一遍 new.dat、写一遍 sparse，
/// 也不需要额外几 GB 的磁盘空间。返回逻辑分区大小。
pub fn dat_to_logical_sparse(
    ctx: &ConvertCtx,
    profile: &FlashProfile,
    name: &str,
    dat: &Path,
    sparse: &Path,
    pad_to_bytes: Option<u64>,
) -> Result<u64> {
    std::fs::create_dir_all(&profile.work_dir)?;
    let transfer = profile.super_dir.join(format!("{}.transfer.list", name));
    if !transfer.is_file() {
        bail!("缺少 {}.transfer.list，无法正确还原分区镜像", name);
    }
    if !dat.is_file() {
        bail!("缺少 {}.new.dat，无法正确还原分区镜像", name);
    }
    if ctx.dry_run {
        ctx.logger.write(&format!("  ├─ [dry-run] {} DAT → sparse {:?}", name, sparse.file_name()));
        File::create(sparse)?;
        return Ok(logical_flash_size(pad_to_bytes.unwrap_or(0), None));
    }

    let list = parse_transfer_list(&transfer)?;
    let image_bytes = list.total_blocks * LOGICAL_BLOCK_BYTES;
    // sparse 封装比原始镜像多出头信息：先留出余量，一遍就能装进逻辑分区
    let mut target = logical_flash_size(image_bytes.max(pad_to_bytes.unwrap_or(0)) + SPARSE_HEADROOM_BYTES, pad_to_bytes);
    let text = format!("正在转换 {} 镜像…", name);
    for attempt in 1..=3 {
        let reader = match DatImageReader::open(&list, dat, LOGICAL_BLOCK_BYTES, target) {
            Ok(reader) => reader,
            Err(e) => {
                ctx.logger.write(&format!("  │  {} 不能直接转换（{:#}），改为先还原原始镜像", name, e));
                return dat_to_sparse_via_raw(ctx, profile, name, dat, sparse, pad_to_bytes);
            }
        };
        ctx.logger.write(&format!(
            "  │  {} DAT → sparse 直接转换：原始镜像 {} 字节，逻辑分区 {} 字节（第 {} 次）",
            name, image_bytes, target, attempt
        ));
        (ctx.report)(&text, 0.0, None);
        let started = Instant::now();
        let mut meter = ProgressMeter::new(DetailKind::Convert);
        write_sparse(reader, target, sparse, |done, total| {
            ctx.cancelled()?;
            (ctx.report)(&text, done as f64 / total.max(1) as f64, Some(meter.sample(done, total)));
            Ok(())
        })
        .with_context(|| format!("转换 {} 为 sparse 失败", name))?;

        let sparse_bytes = sparse.metadata()?.len();
        ctx.logger.write(&format!(
            "  │  {} 已转换：{} sparse 字节，耗时 {:.1} 秒",
            name,
            sparse_bytes,
            started.elapsed().as_secs_f64()
        ));
        let safe = logical_size_for_sparse_payload(target, sparse_bytes);
        if safe == target {
            return Ok(target);
        }
        let _ = std::fs::remove_file(sparse);
        ctx.logger.write(&format!("  │  {} sparse 封装比逻辑分区大，扩大到 {} 字节后重新转换", name, safe));
        target = safe;
    }
    bail!("{} sparse 封装尺寸连续超过逻辑分区，无法安全刷入", name)
}

/// 旧的做法：sdat2img 还原出原始镜像，再转 sparse。transfer.list 不能顺序直接转换时使用。
fn dat_to_sparse_via_raw(
    ctx: &ConvertCtx,
    profile: &FlashProfile,
    name: &str,
    dat: &Path,
    sparse: &Path,
    pad_to_bytes: Option<u64>,
) -> Result<u64> {
    let transfer = profile.super_dir.join(format!("{}.transfer.list", name));
    let raw = profile.work_dir.join(format!("{}.raw.img", name));
    ctx.logger.write(&format!("sdat2img {:?} {:?} -> {:?}", transfer, dat, raw));
    let out_size = ctx.within(0.0, RESTORE_SHARE, |ctx| {
        let text = format!("正在还原 {} 镜像…", name);
        let mut meter = ProgressMeter::new(DetailKind::Restore);
        sdat2img(&transfer, dat, &raw, 4096, |done, total| {
            (ctx.report)(&text, done as f64 / total.max(1) as f64, Some(meter.sample(done, total)));
        })
    })?;
    ctx.logger.write(&format!("sdat2img {} raw 字节数: {}", name, out_size));
    ctx.within(RESTORE_SHARE, 1.0, |ctx| {
        raw_to_logical_sparse(ctx, profile, name, raw, true, out_size, sparse, pad_to_bytes)
    })
}

/// `format = "img"` 的动态分区：直接用刷机包里的原始镜像转 sparse，不经过 DAT 还原。
/// 原始镜像只读使用；需要补零时先复制到工作目录，不改刷机包里的文件。
pub fn img_to_logical_sparse(
    ctx: &ConvertCtx,
    profile: &FlashProfile,
    name: &str,
    img: &Path,
    sparse: &Path,
    pad_to_bytes: Option<u64>,
) -> Result<u64> {
    if !img.is_file() {
        bail!("缺少 {}.img，无法刷入该分区", name);
    }
    std::fs::create_dir_all(&profile.work_dir)?;
    let size = std::fs::metadata(img)?.len();
    ctx.logger.write(&format!("  │  直接使用原始镜像 {}.img（{} 字节）", name, size));
    raw_to_logical_sparse(ctx, profile, name, img.to_path_buf(), false, size, sparse, pad_to_bytes)
}

/// 把原始镜像转成可安全刷入逻辑分区的 sparse 镜像，返回逻辑分区大小。
/// `owned` 为 false 时 `raw` 是刷机包里的文件：要补零时先复制一份再改。
#[allow(clippy::too_many_arguments)]
fn raw_to_logical_sparse(
    ctx: &ConvertCtx,
    profile: &FlashProfile,
    name: &str,
    mut raw: PathBuf,
    mut owned: bool,
    mut out_size: u64,
    sparse: &Path,
    pad_to_bytes: Option<u64>,
) -> Result<u64> {
    let take_ownership = |raw: &mut PathBuf, owned: &mut bool| -> Result<()> {
        if !*owned {
            let copy = profile.work_dir.join(format!("{}.raw.img", name));
            ctx.logger.write(&format!("  │  需要补零，先把 {}.img 复制到工作目录", name));
            (ctx.report)(&format!("正在复制 {} 镜像…", name), 0.0, None);
            std::fs::copy(&*raw, &copy).with_context(|| format!("复制 {:?} 失败", raw))?;
            *raw = copy;
            *owned = true;
        }
        Ok(())
    };
    if ctx.dry_run {
        ctx.logger.write(&format!(
            "  ├─ [dry-run] img2simg {:?} -> {:?}",
            raw.file_name(),
            sparse.file_name()
        ));
        File::create(sparse)?;
        return Ok(logical_flash_size(pad_to_bytes.unwrap_or(0), None));
    }

    // sparse 封装比原始镜像多出头信息（几百字节到几十 KB）：镜像里没有全零块时会超出逻辑分区，
    // 以前要补零后再转一遍。自己生成的原始镜像先留出余量（扩展文件长度，不实际写入），一遍就够。
    let headroom = if owned { SPARSE_HEADROOM_BYTES } else { 0 };
    let target_size = logical_flash_size(out_size.max(pad_to_bytes.unwrap_or(0)) + headroom, pad_to_bytes);
    if target_size > out_size {
        take_ownership(&mut raw, &mut owned)?;
        let f = std::fs::OpenOptions::new().write(true).open(&raw)?;
        f.set_len(target_size)?;
        ctx.logger.write(&format!(
            "  │  {} 已补零到 {} 字节（满足最小分区大小，并留出 sparse 封装余量）",
            name, target_size
        ));
        out_size = target_size;
    }

    for attempt in 1..=3 {
        ctx.cancelled()?;
        ctx.logger.write(&format!(
            "  │  img2simg：{} → sparse…（第 {} 次尝试）",
            name, attempt
        ));
        let started = Instant::now();
        let text = format!("正在压缩 {} 镜像…", name);
        (ctx.report)(&text, 0.0, None);
        let external = profile.uses_external_img2simg() && {
            let exe = profile.img2simg();
            let ok = crate::package::is_valid_windows_exe(&exe);
            if !ok {
                ctx.logger.write(&format!(
                    "  │  刷机包里的 {:?} 已损坏或不是有效的 Windows 程序（可能解压不完整或被杀毒软件处理过），改用内置转换",
                    exe
                ));
            }
            ok
        };
        let external_ok = external && {
            let raw_str = raw.display().to_string();
            let sparse_str = sparse.display().to_string();
            // 改版 img2simg 会输出扫描和写出的实时进度；刷机包自带的旧版不认识这个变量，照常转换
            let meter = std::cell::RefCell::new(SpeedMeter::default());
            let report = |line: &str| {
                let Some((kind, record)) = parse_img2simg_record(line) else { return };
                let speed = meter.borrow_mut().update(&record);
                let phase = record.sent as f64 / record.total as f64;
                let fraction = if kind == DetailKind::Scan { SCAN_SHARE * phase } else { SCAN_SHARE + (1.0 - SCAN_SHARE) * phase };
                (ctx.report)(&text, fraction, Some(DetailProgress::from_record(kind, &record, speed)));
            };
            let opts = RunOptions {
                envs: vec![(IMG2SIMG_PROGRESS_ENV.to_string(), "1".into())],
                on_output: Some(&report),
                ..Default::default()
            };
            match run_process_with(&profile.img2simg(), &[&raw_str, &sparse_str], Some(ctx.logger), opts) {
                Ok(res) if res.code == 0 && sparse.metadata().map(|m| m.len() > 0).unwrap_or(false) => true,
                Ok(res) => {
                    ctx.logger.write(&format!(
                        "  │  img2simg 转换 {} 失败（{}）：{}，改用内置转换",
                        name, res.code, res.text.trim()
                    ));
                    false
                }
                Err(e) => {
                    ctx.logger.write(&format!("  │  无法运行 img2simg：{}，改用内置转换", e));
                    false
                }
            }
        };
        if !external_ok {
            // 刷机包里的 img2simg 是 Windows 程序：其他系统、或它无法使用时用内置的转换
            let mut meter = ProgressMeter::new(DetailKind::Pack);
            raw_to_sparse(&raw, sparse, |done, total| {
                let detail = meter.sample(done, total);
                (ctx.report)(&text, done as f64 / total.max(1) as f64, Some(detail));
            })
            .with_context(|| format!("转换 {} 为 sparse 失败", name))?;
        }

        let sparse_bytes = sparse.metadata()?.len();
        ctx.logger.write(&format!(
            "  │  img2simg 已完成：{} sparse 字节，耗时 {:.1} 秒",
            sparse_bytes,
            started.elapsed().as_secs_f64()
        ));
        let safe_size = logical_size_for_sparse_payload(out_size, sparse_bytes);
        if safe_size == out_size {
            break;
        }

        take_ownership(&mut raw, &mut owned)?;
        let f = std::fs::OpenOptions::new().write(true).open(&raw)?;
        f.set_len(safe_size)?;
        let _ = std::fs::remove_file(sparse);
        ctx.logger.write(&format!(
            "  │  {} sparse 封装比逻辑分区大，已补零到 {} 字节后重试",
            name, safe_size
        ));
        out_size = safe_size;
        if attempt == 3 {
            bail!("{} sparse 封装尺寸连续超过逻辑分区，无法安全刷入", name);
        }
    }

    if owned {
        let _ = std::fs::remove_file(&raw);
    }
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

/// fastbootd 的 `getvar all` 里列出的逻辑分区（`is-logical:<名称>:yes`）。
/// 输出里没有任何 is-logical 项（命令失败、不是 fastbootd 等）时返回空，调用方应退回逐个删除。
fn existing_logical_partitions(session: &DeviceSession) -> Option<Vec<String>> {
    let res = session.run_fastboot(&["getvar", "all"], Some("读取 super 中的逻辑分区"), true).ok()?;
    parse_logical_partitions(&res.text)
}

pub fn parse_logical_partitions(text: &str) -> Option<Vec<String>> {
    let re = Regex::new(r"is-logical:([^:\s]+):\s*(yes|no)").ok()?;
    let mut seen = false;
    let mut names = Vec::new();
    for caps in re.captures_iter(text) {
        seen = true;
        if &caps[2] == "yes" && !names.iter().any(|n| n == &caps[1]) {
            names.push(caps[1].to_string());
        }
    }
    seen.then_some(names)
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
    session.activity("正在清理 super 中的旧逻辑分区…", None);
    // 先问手机 super 里实际有哪些逻辑分区，只删存在的。刚刷过空 super 时通常一个都没有，
    // 逐个名字盲删要发几十条命令（每条约 0.3 秒）。读不到列表时照旧全部尝试删除。
    match existing_logical_partitions(session) {
        Some(existing) => {
            names.retain(|name| existing.iter().any(|e| e == name));
            session.logger.write(&format!(
                "  │  super 中现有逻辑分区 {} 个，需要删除 {} 个{}",
                existing.len(),
                names.len(),
                if names.is_empty() { String::new() } else { format!("：{}", names.join(", ")) }
            ));
        }
        None => session.logger.write("  │  读不到逻辑分区列表，逐个尝试删除"),
    }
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

/// fastboot 在电脑这边读 sparse 镜像出错（不是手机拒绝写入）时的输出特征。
pub fn is_host_read_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["error reading sparse file", "cannot load"]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// 电脑读不出临时镜像时给用户看的说明：问题在电脑，不在手机。
fn host_read_failure_message(name: &str, image: &Path, detail: &str) -> String {
    format!(
        "电脑读取 {} 的临时镜像失败，重新生成一份后仍然读不出来：{}
{}

         这是电脑这边的问题，不是手机或刷机包的问题，常见原因是硬盘读取出错（坏道），         或者杀毒软件、网盘客户端（如 123 云盘、百度网盘）占用了这个文件。
         请退出网盘客户端、暂停杀毒软件的实时防护，把刷机包移到其他磁盘的短路径目录（例如 D:\rom）         后重新选择完整线刷；已经扩容过的手机不用再扩容。仍然失败请换一块硬盘或换一台电脑。",
        name,
        image.display(),
        detail.trim()
    )
}

/// 把一个动态分区转换成 sparse 镜像，并像 fastboot 一样完整读一遍确认电脑能读出来。
/// 读不出来时换一个文件名重新生成一次；仍然不行就报电脑读文件出错。返回 (镜像路径, 逻辑分区大小)。
fn prepare_dynamic_sparse(
    ctx: &ConvertCtx,
    profile: &FlashProfile,
    part: &DynamicPartition,
    attempt_tag: &str,
) -> Result<(PathBuf, u64)> {
    let data = part.data_file(&profile.super_dir);
    let mut last_error = String::new();
    for attempt in 1..=2 {
        let sparse = profile
            .work_dir
            .join(format!("{}{}{}.img", part.name, attempt_tag, if attempt == 1 { "" } else { ".regen" }));
        let size = ctx.within(0.0, VERIFY_FROM, |ctx| {
            if part.raw_image {
                img_to_logical_sparse(ctx, profile, &part.name, &data, &sparse, part.pad_to_bytes)
            } else {
                dat_to_logical_sparse(ctx, profile, &part.name, &data, &sparse, part.pad_to_bytes)
            }
        })?;
        if ctx.dry_run {
            return Ok((sparse, size));
        }
        let text = format!("正在校验 {} 镜像…", part.name);
        let started = Instant::now();
        let verified = ctx.within(VERIFY_FROM, 1.0, |ctx| {
            (ctx.report)(&text, 0.0, None);
            let mut meter = ProgressMeter::new(DetailKind::Verify);
            verify_sparse_image(&sparse, |done, total| {
                (ctx.report)(&text, done as f64 / total.max(1) as f64, Some(meter.sample(done, total)));
            })
        });
        match verified {
            Ok(blocks) => {
                ctx.logger.write(&format!(
                    "  │  已完整读出 {} 镜像校验通过（{} 块，耗时 {:.1} 秒）",
                    part.name,
                    blocks,
                    started.elapsed().as_secs_f64()
                ));
                return Ok((sparse, size));
            }
            Err(e) => {
                last_error = format!("{:#}", e);
                ctx.logger.write(&format!(
                    "  │  [警告] 电脑读取 {} 镜像出错（第 {} 次）：{}",
                    part.name, attempt, last_error
                ));
                let _ = std::fs::remove_file(&sparse);
                if attempt == 1 {
                    ctx.logger.write("  │  换一个文件重新生成后再校验…");
                }
            }
        }
    }
    bail!(host_read_failure_message(&part.name, &profile.work_dir, &last_error))
}

/// 每个动态分区的工作量里“准备镜像”（转换 + 校验）占的比例，其余为刷入。
/// 准备在后台进行，这部分进度随后台进展累加，不必等到刷到这个分区。
const PREP_SHARE: f64 = 0.45;
/// 准备镜像内部：校验从这个位置开始，之前是转换。
const VERIFY_FROM: f64 = 0.92;
/// 旧做法（先还原原始镜像）里还原约占转换的比例。
const RESTORE_SHARE: f64 = 0.62;
/// img2simg 里扫描原始镜像约占的比例，其余是写出 sparse 镜像。
const SCAN_SHARE: f64 = 0.45;
/// 后台准备进度最快这么久推送一次。
const PREPARE_EVENT_INTERVAL: Duration = Duration::from_millis(200);

/// 后台准备镜像的当前状态。主线程刷写时用它累加整体进度，等待时用它显示进度。
#[derive(Default)]
struct PrepState {
    text: String,
    /// 当前分区准备的完成比例
    fraction: f64,
    /// 当前分区的字节权重
    weight: f64,
    detail: Option<DetailProgress>,
    /// 已准备好的分区的字节权重之和
    done_weight: f64,
    /// 主线程正在等这个分区准备完成（界面上由主进度显示，不再单独显示后台进度）
    waited: bool,
}

impl PrepState {
    fn progress_weight(&self) -> f64 {
        self.done_weight + self.weight * self.fraction
    }
}

/// 推送给前端的 `flash_prepare` 事件：后台正在准备哪个分区的镜像。
#[derive(Clone, Serialize)]
struct PrepareEvent {
    name: String,
    /// 这个分区的准备进度（0–100）
    percent: f64,
    done: bool,
    waited: bool,
}

/// 在后台依次准备各动态分区的 sparse 镜像，每准备好一个就交给主线程刷写。
/// 通道没有缓冲：交出一个之前不会开始下一个，所以同时最多只有“正在刷写的”和“准备好待刷的”两份镜像。
fn prepare_worker(
    profile: &FlashProfile,
    logger: &Logger,
    dry_run: bool,
    shared: &Mutex<PrepState>,
    cancel: &AtomicBool,
    tx: SyncSender<Result<(PathBuf, u64)>>,
) {
    let total = profile.dynamic_partitions.len();
    for (i, part) in profile.dynamic_partitions.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut st = shared.lock().unwrap();
            st.text = format!("正在准备 {} 镜像…", part.name);
            st.fraction = 0.0;
            st.weight = part.dat_bytes.max(1) as f64;
            st.detail = None;
        }
        logger.write(&format!("  ├─ 后台准备 [{}/{}] {} 镜像", i + 1, total, part.name));
        let last_emit = std::cell::Cell::new(None::<Instant>);
        let report = |text: &str, fraction: f64, detail: Option<DetailProgress>| {
            let waited = {
                let mut st = shared.lock().unwrap();
                st.text = text.to_string();
                st.fraction = fraction.clamp(0.0, 1.0);
                st.detail = detail;
                st.waited
            };
            if last_emit.get().is_none_or(|at| at.elapsed() >= PREPARE_EVENT_INTERVAL) {
                last_emit.set(Some(Instant::now()));
                logger.emit(
                    "flash_prepare",
                    PrepareEvent { name: part.name.clone(), percent: fraction.clamp(0.0, 1.0) * 100.0, done: false, waited },
                );
            }
        };
        let ctx = ConvertCtx { logger, dry_run, report: &report, cancel: Some(cancel) };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare_dynamic_sparse(&ctx, profile, part, "")))
            .unwrap_or_else(|_| Err(anyhow!("准备 {} 镜像时内部出错", part.name)));
        {
            let mut st = shared.lock().unwrap();
            if result.is_ok() {
                st.done_weight += st.weight;
            }
            st.fraction = 0.0;
            st.detail = None;
        }
        logger.emit("flash_prepare", PrepareEvent { name: part.name.clone(), percent: 100.0, done: true, waited: false });
        let failed = result.is_err();
        if let Err(SendError(unsent)) = tx.send(result) {
            // 主线程已经不要了（刷入出错）：删掉刚生成的镜像
            if let Ok((path, _)) = unsent {
                let _ = std::fs::remove_file(path);
            }
            return;
        }
        if failed {
            return;
        }
    }
}

/// 等后台交出分区 `part` 的镜像。还没准备好时，把后台的转换进度当作当前动作显示。
fn wait_prepared(
    session: &DeviceSession,
    rx: &Receiver<Result<(PathBuf, u64)>>,
    shared: &Mutex<PrepState>,
    part: &DynamicPartition,
) -> Result<(PathBuf, u64)> {
    let mut waited = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(result) => {
                shared.lock().unwrap().waited = false;
                if waited {
                    session.logger.write(&format!("  │  {} 镜像已准备好", part.name));
                }
                return result;
            }
            Err(RecvTimeoutError::Timeout) => {
                let (text, detail) = {
                    let mut st = shared.lock().unwrap();
                    st.waited = true;
                    (st.text.clone(), st.detail.clone())
                };
                waited = true;
                session.activity_detail(&text, Some(0.0), detail);
            }
            Err(RecvTimeoutError::Disconnected) => bail!("准备 {} 镜像的后台任务意外结束", part.name),
        }
    }
}

/// 刷入 super 和全部动态分区。`progress` 是这一阶段在整体进度里的 (起点, 终点) 百分比。
///
/// 镜像准备（DAT 转 sparse、校验）在后台线程里提前进行：手机重启进 fastbootd、写入上一个分区时，
/// 电脑已经在准备下一个分区，刷到它时通常可以直接发送。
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

    session.begin_unit();
    session.set_scope(start, width * 0.03);
    session.activity("正在准备空 super 镜像…", Some(0.0));
    let _ = std::fs::remove_dir_all(&profile.work_dir);
    let empty_super = prepare_empty_super_flash_image(profile, session, app_handle)?;
    flash_empty_super_bootloader(session, &empty_super)?;
    if empty_super.starts_with(&profile.work_dir) {
        let _ = std::fs::remove_file(&empty_super);
    }
    std::fs::create_dir_all(&profile.work_dir)?;

    let total_bytes: f64 = profile.dynamic_partitions.iter().map(|p| p.dat_bytes.max(1) as f64).sum();
    let prep_width = parts_width * PREP_SHARE;
    let flash_width = parts_width * (1.0 - PREP_SHARE);

    let shared = Arc::new(Mutex::new(PrepState::default()));
    let cancel = AtomicBool::new(false);
    let (tx, rx) = sync_channel::<Result<(PathBuf, u64)>>(0);
    let logger = session.logger.clone();
    let dry_run = session.dry_run;

    let result = std::thread::scope(|scope| {
        scope.spawn(|| prepare_worker(profile, &logger, dry_run, &shared, &cancel, tx));

        // 整体进度 = 已刷写的部分 + 后台已准备的部分
        let bonus_state = Arc::clone(&shared);
        session.set_percent_bonus(Some(Box::new(move || {
            prep_width * bonus_state.lock().unwrap().progress_weight() / total_bytes
        })));
        // rx 交给刷写流程：它一结束（无论成败）通道就关闭，后台线程不会卡在交付上
        let flashed = flash_prepared_partitions(profile, session, rx, &shared, (parts_start, flash_width, total_bytes));
        if flashed.is_err() {
            cancel.store(true, Ordering::Relaxed);
        }
        session.set_percent_bonus(None);
        flashed
    });
    session.clear_scope();
    if result.is_err() {
        // 后台可能留下没刷的镜像
        let _ = std::fs::remove_dir_all(&profile.work_dir);
    }
    result?;

    let _ = std::fs::remove_dir_all(&profile.work_dir);

    session.run_fastboot(&["reboot", "bootloader"], Some("返回 bootloader"), false)?;
    if !session.dry_run {
        session.wait_for_mode(false, 90)?;
    }

    Ok(())
}

/// 进入 fastbootd，清理旧逻辑分区，然后依次刷写后台准备好的镜像。
/// `layout` 是 (分区部分起点, 刷写部分总宽度, 全部分区字节权重)。
fn flash_prepared_partitions(
    profile: &FlashProfile,
    session: &mut DeviceSession,
    rx: Receiver<Result<(PathBuf, u64)>>,
    shared: &Mutex<PrepState>,
    layout: (f64, f64, f64),
) -> Result<()> {
    let (parts_start, flash_width, total_bytes) = layout;
    session.clear_scope();
    session.enter_fastbootd()?;
    clear_profile_logical_partitions(profile, session);

    let total = profile.dynamic_partitions.len();
    let mut flashed_bytes = 0f64;
    for (i, part) in profile.dynamic_partitions.iter().enumerate() {
        let index = i + 1;
        let target = format!("{}{}", part.name, profile.slot_suffix);
        let weight = part.dat_bytes.max(1) as f64;
        session.logger.write(&format!(
            "  ├─ [{}/{}] 刷写 {}（{}）",
            index,
            total,
            target,
            if part.raw_image { "IMG" } else { "DAT" }
        ));
        session.begin_unit();
        let part_start = parts_start + flash_width * flashed_bytes / total_bytes;
        let part_width = flash_width * weight / total_bytes;
        session.logger.emit(
            "flash_step",
            serde_json::json!({ "index": index, "total": total, "label": format!("写入 {}", part.name), "percent": part_start }),
        );
        session.set_scope(part_start, part_width);
        let (sparse, flashed_size) = wait_prepared(session, &rx, shared, part)?;

        session.activity(&format!("正在刷入 {}…", target), Some(0.0));
        if let Err(e) = flash_dynamic_partition_image(session, &target, &sparse, flashed_size) {
            let detail = format!("{:#}", e);
            let _ = std::fs::remove_file(&sparse);
            if !is_host_read_error(&detail) {
                return Err(e);
            }
            // fastboot 在电脑上读镜像出错：原文件不能再用（重试只会在同一位置再失败），重新生成一份再刷
            session.logger.write(&format!(
                "  │  [警告] fastboot 在电脑上读取 {} 镜像出错，不是手机的问题；重新生成镜像后再刷一次",
                part.name
            ));
            let report = |text: &str, _: f64, detail: Option<DetailProgress>| session.activity_detail(text, Some(0.0), detail);
            let ctx = ConvertCtx { logger: &session.logger, dry_run: session.dry_run, report: &report, cancel: None };
            let (retry, retry_size) = prepare_dynamic_sparse(&ctx, profile, part, ".retry")?;
            session.activity(&format!("正在重新刷入 {}…", target), Some(0.0));
            if let Err(e2) = flash_dynamic_partition_image(session, &target, &retry, retry_size) {
                let detail2 = format!("{:#}", e2);
                let _ = std::fs::remove_file(&retry);
                if is_host_read_error(&detail2) {
                    bail!(host_read_failure_message(&part.name, &retry, &detail2));
                }
                return Err(e2);
            }
            let _ = std::fs::remove_file(&retry);
        } else {
            let _ = std::fs::remove_file(&sparse);
        }
        flashed_bytes += weight;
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

/// 刷入流程的结果。
#[derive(Debug, Clone, Copy)]
pub struct FlashResult {
    /// 手机是否已收到重启命令
    pub rebooted: bool,
    pub wipe: WipeOutcome,
}

/// 各阶段在整体进度条上的起点（百分比）；最后一项是全部完成。
/// 写入系统分区（super）耗时最长，占了大部分。
const STAGE_PERCENT: [f64; 7] = [0.0, 2.0, 9.0, 13.0, 93.0, 98.0, 100.0];

/// 依次执行一组镜像操作，进度均匀分布在 `[start, end]`。
fn run_image_ops(profile: &FlashProfile, session: &DeviceSession, ops: &[ImageOp], start: f64, end: f64) -> Result<()> {
    let step = (end - start) / ops.len().max(1) as f64;
    for (i, op) in ops.iter().enumerate() {
        session.begin_unit();
        session.set_scope(start + step * i as f64, step);
        run_image_op(profile, session, op)?;
    }
    session.clear_scope();
    Ok(())
}

/// 执行完整刷入流程。
pub fn execute_flash_pipeline(
    profile: &FlashProfile,
    mut session: DeviceSession,
    preserve_data: bool,
    app_handle: Option<&AppHandle>,
) -> Result<FlashResult> {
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
    let wipe = if preserve_data {
        WipeOutcome::Skipped
    } else {
        session.activity("正在清除用户数据…", None);
        wipe_userdata(&session)
    };
    if let Some(ref slot) = profile.set_active_slot {
        session.run_fastboot(
            &["set_active", slot],
            Some(&format!("设置最终活动槽位 {}", slot)),
            true,
        )?;
    }

    // Stage 6: Complete
    emit_stage(6, "刷写圆满完成");
    if wipe == WipeOutcome::Failed {
        // 带着旧数据开机多半进不了系统：留在 Fastboot，让用户先清除数据
        session.logger.write("=== 系统已刷入，但数据没有清除成功；手机保持在 Fastboot，不自动重启 ===");
        return Ok(FlashResult { rebooted: false, wipe });
    }
    session.logger.write("=== 刷机流程全部完成 ===");

    let rebooted = session.reboot_to_system(profile.reboot_after_success)?;
    Ok(FlashResult { rebooted, wipe })
}
