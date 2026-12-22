use anyhow::{anyhow, bail, Result};
use chrono::Local;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::backup::{self, BackupInfo};
use crate::config::{ExpansionConfig, FlashProfile};
use crate::device::run_process;
use crate::logger::Logger;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartInfo {
    pub number: u32,
    pub code: String,
    pub guid: String,
    pub first: u64,
    pub last: u64,
    pub name: String,
    pub lines: Vec<String>,
}

/// 读取扩容方案的步骤。
pub const PLAN_STEPS: &[&str] = &["连接手机", "准备 Recovery", "进入 Recovery", "核对机型与权限", "准备分区工具", "读取分区表"];
/// 执行扩容的步骤（会再次读取分区表）。
pub const APPLY_STEPS: &[&str] = &[
    "连接手机", "准备 Recovery", "进入 Recovery", "核对机型与权限", "准备分区工具", "读取分区表",
    "备份分区表", "清除数据", "重写分区表", "格式化 userdata",
];
/// 用备份恢复官方分区表的步骤。
pub const RESTORE_STEPS: &[&str] = &[
    "检查备份", "连接手机", "准备 Recovery", "进入 Recovery", "核对机型与权限", "准备分区工具",
    "核对分区布局", "写入官方分区表", "核对分区范围", "清除数据",
];

/// 改分区时使用哪个 Recovery。它必须提供带 root 权限的 ADB。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecoveryChoice {
    /// 刷机包内置的 Recovery（默认）
    #[default]
    Package,
    /// 用户选择的第三方 Recovery 镜像
    Image { path: String },
    /// 手机上已经装好的第三方 Recovery，不刷入任何东西
    Installed,
}

/// 推送给前端的 `expand_progress` 事件。
#[derive(Debug, Clone, Serialize)]
pub struct ExpandProgress {
    /// "plan" | "apply" | "restore" | "official" | "id" | "root"
    pub phase: &'static str,
    pub steps: &'static [&'static str],
    /// 当前步骤序号（从 0 开始）；等于 steps.len() 表示全部完成。
    pub current: usize,
    /// 当前步骤的补充说明，例如等待时长。
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpandPlan {
    pub disk: String,
    pub sector_bytes: u64,
    pub disk_sectors: u64,
    pub last_usable_sector: u64,
    pub target_bytes: u64,
    pub target_sectors: u64,
    pub super_info: PartInfo,
    pub userdata_info: PartInfo,
    pub current_super_bytes: u64,
    pub new_super_last: u64,
    pub new_userdata_first: u64,
    pub new_userdata_bytes: u64,
    pub super_part: u32,
    pub userdata_part: u32,
}

pub struct ExpandSession {
    pub profile: FlashProfile,
    pub cfg: ExpansionConfig,
    pub logger: Logger,
    pub device: String,
    /// 手机报告过的、刷机包支持的所有代号，用来核对备份归属
    identities: Vec<String>,
    pub sgdisk_cmd: String,
    pub adb_serial: Option<String>,
    pub fastboot_serial: Option<String>,
    phase: Option<(&'static str, &'static [&'static str])>,
    current: std::cell::Cell<usize>,
}

/// 按名字找分区编号；列表里没有或不唯一时用配置里的编号（随后还会核对名字）。
fn part_number(rows: &[crate::gpt::GptPart], name: &str, fallback: u32) -> u32 {
    let mut hits = rows.iter().filter(|r| r.name == name);
    match (hits.next(), hits.next()) {
        (Some(only), None) => only.number,
        _ => fallback,
    }
}

impl ExpandSession {
    pub fn new(profile: FlashProfile, logger: Logger) -> Result<Self> {
        let cfg = profile
            .expansion
            .clone()
            .ok_or_else(|| anyhow!("当前配置未启用物理扩容（[expansion].enabled）"))?;
        if !profile.adb().is_file() {
            bail!("缺少 adb：{:?}", profile.adb());
        }
        if !profile.fastboot().is_file() {
            bail!("缺少 fastboot：{:?}", profile.fastboot());
        }
        Ok(Self {
            profile,
            cfg,
            logger,
            device: String::new(),
            identities: Vec::new(),
            sgdisk_cmd: "sgdisk".to_string(),
            adb_serial: None,
            fastboot_serial: None,
            phase: None,
            current: std::cell::Cell::new(0),
        })
    }

    /// 只用于恢复官方分区表：官方线刷包没有扩容配置，这时用默认的磁盘和备份目录。
    pub fn for_layout(mut profile: FlashProfile, logger: Logger) -> Result<Self> {
        if profile.expansion.is_none() {
            profile.expansion = Some(ExpansionConfig {
                enabled: true,
                codenames: profile.codenames.clone(),
                target_bytes: 0,
                disk: "/dev/block/sda".to_string(),
                super_part: 0,
                userdata_part: 0,
                backup_dir: profile.rom_root.join("backup"),
                sgdisk_dir: profile.rom_root.join("tools").join("sgdisk-arm64"),
                remote_sgdisk_dir: "/tmp/wrion-sgdisk".to_string(),
                confirm_word: "EXPAND".to_string(),
                restore_confirm_word: "RESTORE".to_string(),
            });
        }
        Self::new(profile, logger)
    }

    /// 手机是否就是（官方包里写的）这个机型。
    pub(crate) fn is_device(&self, package_device: &str) -> bool {
        self.identities.iter().any(|d| crate::gpt::same_device(package_device, d))
    }

    /// 开始一个带进度的阶段，之后用 [`mark`](Self::mark) 推进。
    pub fn begin(&mut self, phase: &'static str, steps: &'static [&'static str]) {
        self.phase = Some((phase, steps));
        self.current.set(0);
        self.emit_progress(None);
    }

    /// 进入名为 `step` 的步骤；不属于当前阶段的步骤会被忽略。
    pub(crate) fn mark(&self, step: &str) {
        let Some((_, steps)) = self.phase else { return };
        if let Some(index) = steps.iter().position(|s| *s == step) {
            self.current.set(index);
            self.emit_progress(None);
        }
    }

    /// 更新当前步骤的补充说明（不改变步骤）。
    pub(crate) fn detail(&self, text: String) {
        self.emit_progress(Some(text));
    }

    /// 标记当前阶段全部完成。
    pub fn finish(&self) {
        if let Some((_, steps)) = self.phase {
            self.current.set(steps.len());
            self.emit_progress(None);
        }
    }

    fn emit_progress(&self, detail: Option<String>) {
        if let Some((phase, steps)) = self.phase {
            self.logger.emit("expand_progress", ExpandProgress { phase, steps, current: self.current.get(), detail });
        }
    }

    pub fn adb_run(&self, args: &[&str], allow_fail: bool) -> Result<String> {
        let mut full_args = Vec::with_capacity(args.len() + 2);
        if args.first().copied() != Some("devices") {
            if let Some(serial) = self.adb_serial.as_deref() {
                full_args.extend(["-s", serial]);
            }
        }
        full_args.extend_from_slice(args);
        let res = run_process(&self.profile.adb(), &full_args, Some(&self.logger))?;
        if res.code != 0 && !allow_fail {
            bail!(
                "ADB 失败（{}）：adb {}\n{}",
                res.code,
                args.join(" "),
                res.text
            );
        }
        Ok(res.text)
    }

    pub fn adb_shell(&self, cmd: &str, allow_fail: bool) -> Result<String> {
        self.adb_run(&["shell", cmd], allow_fail)
    }

    /// 执行 sgdisk 写分区表。个别 Recovery 自带的 sgdisk 写不了备份 GPT
    /// （"Unable to save backup partition table"，返回 4），此时换成工具内置的
    /// sgdisk 重试一次；内置版本也失败就照常报错。
    fn gpt_shell(&mut self, cmd: &str) -> Result<String> {
        match self.adb_shell(cmd, false) {
            Err(e)
                if self.sgdisk_cmd == "sgdisk"
                    && e.to_string().contains("Unable to save backup partition table") =>
            {
                self.logger
                    .write("设备自带 sgdisk 写分区表失败，改用工具内置 sgdisk 重试");
                self.init_sgdisk_with(true)?;
                let retry = cmd.replacen("sgdisk", &self.sgdisk_cmd.clone(), 1);
                self.adb_shell(&retry, false)
            }
            other => other,
        }
    }

    /// 手机上可写的临时目录。2.3.1 起使用手机现有的第三方 Recovery，
    /// 不是每个 Recovery 的 /tmp 都存在且可写，依次尝试几个目录。
    pub(crate) fn remote_tmp_dir(&self) -> String {
        for dir in ["/tmp", "/dev", "/data/local/tmp", "/sdcard"] {
            let probe = format!(
                "mkdir -p {d} 2>/dev/null; echo x > {d}/.wrion-w 2>/dev/null && rm -f {d}/.wrion-w && echo WRITABLE",
                d = dir
            );
            if self.adb_shell(&probe, true).map(|o| o.contains("WRITABLE")).unwrap_or(false) {
                if dir != "/tmp" {
                    self.logger.write(&format!("手机上的 /tmp 不可写，临时文件改放到 {}", dir));
                }
                return dir.to_string();
            }
        }
        "/tmp".to_string()
    }

    /// 用 sgdisk 导出 GPT 到手机上的 `remote`，并确认文件真的生成了。
    ///
    /// 有的 Recovery 的 adbd 不回传命令的退出码，sgdisk 失败时 `adb shell` 依然返回 0，
    /// 之后 pull 就会报找不到文件。这里直接检查文件；设备自带的 sgdisk 导不出来时换内置 sgdisk 再试。
    pub(crate) fn export_gpt(&mut self, remote: &str, disk: &str) -> Result<()> {
        let mut last_output = String::new();
        for attempt in 0..2 {
            let _ = self.adb_shell(&format!("rm -f {}", remote), true);
            let out = self
                .adb_shell(&format!("{} --backup={} {} 2>&1; echo WRION_RC=$?", self.sgdisk_cmd, remote, disk), true)
                .unwrap_or_else(|e| e.to_string());
            self.logger.write(&format!("sgdisk --backup 输出：{}", out.trim()));
            let exists = self
                .adb_shell(&format!("[ -s {} ] && echo GPT_EXPORTED", remote), true)
                .map(|o| o.contains("GPT_EXPORTED"))
                .unwrap_or(false);
            if exists {
                return Ok(());
            }
            last_output = out;
            if attempt == 0 && self.sgdisk_cmd == "sgdisk" {
                self.logger.write("设备自带 sgdisk 没有导出 GPT，改用工具内置 sgdisk 重试");
                self.init_sgdisk_with(true)?;
            } else {
                break;
            }
        }
        bail!(
            "导出 GPT 备份失败：手机上没有生成 {}。sgdisk 输出：{}\n已停止扩容，分区没有被修改。",
            remote,
            last_output.trim()
        )
    }

    pub fn fb_run(&self, args: &[&str], allow_fail: bool) -> Result<String> {
        let mut full_args = Vec::with_capacity(args.len() + 2);
        if args.first().copied() != Some("devices") {
            if let Some(serial) = self.fastboot_serial.as_deref() {
                full_args.extend(["-s", serial]);
            }
        }
        full_args.extend_from_slice(args);
        let res = run_process(&self.profile.fastboot(), &full_args, Some(&self.logger))?;
        if res.code != 0 && !allow_fail {
            bail!(
                "fastboot 失败（{}）：fastboot {}\n{}",
                res.code,
                args.join(" "),
                res.text
            );
        }
        Ok(res.text)
    }

    pub fn adb_transport_state(&mut self) -> String {
        if let Ok(text) = self.adb_run(&["devices"], true) {
            let re = Regex::new(r"(?m)^(\S+)\s+(recovery|device|sideload)\s*$").unwrap();
            let matches: Vec<_> = re.captures_iter(&text).collect();
            if matches.len() == 1 {
                self.adb_serial = Some(matches[0][1].to_string());
                return matches[0][2].to_string();
            }
        }
        String::new()
    }

    fn fastboot_devices(&mut self) -> Result<Vec<String>> {
        let res = run_process(&self.profile.fastboot(), &["devices"], Some(&self.logger))?;
        let re = Regex::new(r"^(\S+)\s+fastboot")?;
        let devices = res
            .text
            .lines()
            .filter_map(|line| re.captures(line.trim()).map(|caps| caps[1].to_string()))
            .collect::<Vec<_>>();
        // 序列号在 ADB 和 Fastboot 下相同：优先认准刚才那台，避免把分区表写到另一台手机
        let same = devices.iter().find(|s| self.adb_serial.as_ref() == Some(*s));
        match (same, devices.as_slice()) {
            (Some(serial), _) => self.fastboot_serial = Some(serial.clone()),
            (None, [only]) => self.fastboot_serial = Some(only.clone()),
            (None, []) => {}
            _ => bail!("同时连接了多台 Fastboot 手机，请只保留要操作的那一台"),
        }
        Ok(devices)
    }

    fn wait_for_fastboot(&mut self) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(90) {
            if !self.fastboot_devices()?.is_empty() {
                return Ok(());
            }
            self.detail(format!("等待手机进入 Fastboot… 已等待 {} 秒", start.elapsed().as_secs()));
            std::thread::sleep(Duration::from_secs(1));
        }
        bail!("等待设备进入 fastboot 超时。请确认手机已连接，并已解锁 Bootloader")
    }

    pub(crate) fn fb_var(&self, name: &str) -> Option<String> {
        let text = self.fb_run(&["getvar", name], true).ok()?;
        let prefix = format!("{}:", name);
        text.lines()
            .find_map(|l| l.trim().strip_prefix(&prefix).map(|v| v.trim().to_string()))
            .filter(|v| !v.is_empty())
    }

    /// 让手机进入 bootloader（不是 fastbootd），并以 Bootloader 报告的机型核对刷机包。
    /// 第三方系统会改掉系统和 fastbootd 里的机型，只有这里读到的可信。
    pub(crate) fn enter_bootloader(&mut self) -> Result<()> {
        let state = self.adb_transport_state();
        if !state.is_empty() {
            self.logger.write(&format!("检测到 ADB/{}，正在重启到 bootloader", state));
            self.adb_run(&["reboot", "bootloader"], false)?;
            std::thread::sleep(Duration::from_secs(2));
        }
        self.wait_for_fastboot()?;
        let userspace = |s: &Self| s.fb_var("is-userspace").is_some_and(|v| v.eq_ignore_ascii_case("yes"));
        if userspace(self) {
            self.logger.write("检测到 fastbootd，正在返回 bootloader");
            self.fb_run(&["reboot", "bootloader"], false)?;
            let start = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                self.wait_for_fastboot()?;
                if !userspace(self) {
                    break;
                }
                if start.elapsed() > Duration::from_secs(60) {
                    bail!("手机没有从 Fastbootd 回到 Bootloader，请手动重启到 Fastboot 后重试");
                }
            }
        }
        let product = self.fb_var("product").ok_or_else(|| anyhow!("无法从 Bootloader 读取机型"))?;
        if !self.cfg.codenames.contains(&product) {
            bail!("{}", crate::model::mismatch_message(&product, &self.cfg.codenames));
        }
        self.logger.write(&format!("Bootloader 确认机型为 {}", product));
        self.device = product.clone();
        self.identities.push(product);
        Ok(())
    }

    /// 刷机包里刷入 recovery 的操作：(分区名, 镜像路径)。
    pub fn package_recovery(profile: &FlashProfile) -> Vec<(String, PathBuf)> {
        profile
            .boot_chain
            .iter()
            .filter(|op| op.action == "flash" && op.partition.starts_with("recovery"))
            .filter_map(|op| Some((op.partition.clone(), profile.images_dir.join(op.file.as_ref()?))))
            .collect()
    }

    /// 按选择得到要刷入的 (分区名, 镜像)，并在动手机之前检查镜像。使用手机现有的 Recovery 时为空。
    fn recovery_images(&self, choice: &RecoveryChoice) -> Result<Vec<(String, PathBuf)>> {
        let package = Self::package_recovery(&self.profile);
        let images = match choice {
            RecoveryChoice::Installed => return Ok(Vec::new()),
            RecoveryChoice::Package if package.is_empty() => {
                bail!("这个刷机包没有内置 Recovery。请改选“自选镜像”，或使用手机上已经装好的第三方 Recovery。手机没有被修改。")
            }
            RecoveryChoice::Package => package,
            RecoveryChoice::Image { path } => {
                let partitions = if package.is_empty() {
                    vec!["recovery_a".to_string(), "recovery_b".to_string()]
                } else {
                    package.into_iter().map(|(part, _)| part).collect()
                };
                partitions.into_iter().map(|part| (part, PathBuf::from(path))).collect()
            }
        };
        for (_, path) in &images {
            let mut magic = [0u8; 8];
            let read = std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic));
            if let Err(e) = read {
                bail!("无法读取 Recovery 镜像 {:?}：{}。手机没有被修改。", path, e);
            }
            if &magic != b"ANDROID!" && &magic != b"VNDRBOOT" {
                bail!("{:?} 不是有效的 Recovery 镜像（需要 Android boot 格式的 .img）。手机没有被修改。", path);
            }
        }
        Ok(images)
    }

    /// 改分区要求 Recovery 提供带 root 权限的 ADB，官方 Recovery 没有。
    const NEED_ROOT_REC: &'static str = "这个 Recovery 没有 root 权限的 ADB（多半是官方 Recovery），不能用来改分区。\
        分区表和数据没有被修改。请把 Recovery 改选为“自选镜像”，选择适配本机型的第三方 Recovery（如 TWRP）后重试。";

    /// 等待 ADB 进入 Recovery。官方 Recovery 通常不会出现 recovery 状态的 ADB 设备
    /// （最多是 sideload），超时或检测到 sideload 都按没有 root 权限提示。
    fn wait_for_recovery(&mut self) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(90) {
            match self.adb_transport_state().as_str() {
                "recovery" => return Ok(()),
                "sideload" => bail!("{}", Self::NEED_ROOT_REC),
                _ => {}
            }
            self.detail(format!("等待手机进入 Recovery… 已等待 {} 秒", start.elapsed().as_secs()));
            std::thread::sleep(Duration::from_secs(1));
        }
        bail!("等待 Recovery 的 ADB 超时。{}", Self::NEED_ROOT_REC)
    }

    /// 已在 Recovery 里的 ADB 是否有 root 权限。
    fn recovery_is_root(&self) -> bool {
        self.adb_shell("id", true)
            .map(|out| out.contains("uid=0"))
            .unwrap_or(false)
    }

    fn reboot_fastboot_to_recovery(&mut self) -> Result<()> {
        self.fb_run(&["reboot", "recovery"], false)?;
        std::thread::sleep(Duration::from_secs(2));
        self.mark("进入 Recovery");
        self.wait_for_recovery()
    }

    /// 让手机进入选定的 Recovery，确认有 root 权限，并核对真实机型。
    /// `reuse` 为 true 时，手机已经在可用的 Recovery 里就直接使用，不重复刷入。
    pub fn ensure_recovery(&mut self, choice: &RecoveryChoice, reuse: bool) -> Result<()> {
        self.mark("连接手机");
        let images = self.recovery_images(choice)?;
        let state = self.adb_transport_state();
        let in_recovery = state == "recovery";

        if in_recovery && (reuse || images.is_empty()) && self.recovery_is_root() {
            self.logger.write("手机已在可用的 Recovery 中，直接使用");
        } else if images.is_empty() {
            // 使用手机现有的 Recovery，不刷入任何东西
            if in_recovery {
                bail!("{}", Self::NEED_ROOT_REC);
            }
            self.mark("进入 Recovery");
            self.logger.write("正在重启到手机现有的 Recovery（不刷入任何 Recovery）");
            if !state.is_empty() {
                self.adb_run(&["reboot", "recovery"], false)?;
            } else if !self.fastboot_devices()?.is_empty() {
                self.fb_run(&["reboot", "recovery"], false)?;
            } else {
                bail!("未检测到手机，请用数据线连接手机（开机、Recovery、Fastboot 均可）后重试");
            }
            std::thread::sleep(Duration::from_secs(2));
            self.wait_for_recovery()?;
        } else {
            self.mark("准备 Recovery");
            self.enter_bootloader()?;
            let link = crate::link::test(&self.profile.fastboot(), self.fastboot_serial.as_deref(), &self.logger);
            if link.level == crate::link::LinkLevel::Unstable {
                bail!("{}\n已停止，手机没有被修改。", link.message);
            }
            for (part, path) in &images {
                self.detail(format!("刷入 {}", part));
                self.logger.write(&format!("正在刷入 Recovery：{} ← {:?}", part, path));
                self.fb_run(&["flash", part, &path.display().to_string()], false)?;
            }
            self.reboot_fastboot_to_recovery()?;
        }

        self.mark("核对机型与权限");
        if !self.recovery_is_root() {
            bail!("{}", Self::NEED_ROOT_REC);
        }
        self.logger.write("Recovery ADB 具有 root 权限");

        let props = self.adb_shell(&crate::model::probe_command(), true).unwrap_or_default();
        match crate::model::resolve_props(&props, &self.cfg.codenames) {
            crate::model::PropModel::Match(name) => {
                if self.device.is_empty() {
                    self.device = name.clone();
                }
                self.identities.push(name);
            }
            // 刚才已经在 Bootloader 里确认过机型，Recovery 里的属性不同不影响
            _ if !self.device.is_empty() => {}
            other => {
                self.logger.write(&format!(
                    "Recovery 报告的机型是 {}，与刷机包不一致；重启到 Bootloader 核对真实机型",
                    other.name().unwrap_or("未知")
                ));
                self.enter_bootloader()?;
                self.reboot_fastboot_to_recovery()?;
                self.mark("核对机型与权限");
                if !self.recovery_is_root() {
                    bail!("{}", Self::NEED_ROOT_REC);
                }
            }
        }
        Ok(())
    }

    pub fn init_sgdisk(&mut self) -> Result<()> {
        self.init_sgdisk_with(false)
    }

    fn init_sgdisk_with(&mut self, skip_device: bool) -> Result<()> {
        self.mark("准备分区工具");
        let probe = if skip_device {
            String::new()
        } else {
            self.adb_shell("command -v sgdisk >/dev/null 2>&1 && sgdisk --version >/dev/null 2>&1 && echo SGDISK_OK", true).unwrap_or_default()
        };
        if probe.contains("SGDISK_OK") {
            self.sgdisk_cmd = "sgdisk".to_string();
            self.logger.write("设备自带可用 sgdisk");
            return Ok(());
        }

        // 刷机包没带 sgdisk 时改用工具内置的一份
        let sgdisk_dir = if self.cfg.sgdisk_dir.join("sgdisk").is_file() {
            self.cfg.sgdisk_dir.clone()
        } else {
            let dir = crate::platform_tools::sgdisk_dir().map_err(|e| {
                anyhow!("Recovery 无内置 sgdisk，刷机包也未提供，且释放内置 sgdisk 失败：{}", e)
            })?;
            self.logger.write("刷机包未提供 sgdisk，使用工具内置版本");
            dir
        };

        // 默认放在 /tmp 下；这个 Recovery 的 /tmp 不可写时换到可写的临时目录
        // （/sdcard 通常不能执行程序，不用它放 sgdisk）
        if let Some(rest) = self.cfg.remote_sgdisk_dir.strip_prefix("/tmp/") {
            let tmp = self.remote_tmp_dir();
            if tmp != "/tmp" && tmp != "/sdcard" {
                self.cfg.remote_sgdisk_dir = format!("{}/{}", tmp, rest);
            }
        }
        self.logger.write(&format!(
            "正在推送 sgdisk 到设备：{}",
            self.cfg.remote_sgdisk_dir
        ));
        let _ = self.adb_shell(&format!("mkdir -p {}", self.cfg.remote_sgdisk_dir), true);

        // Push files from sgdisk_dir
        if let Ok(entries) = std::fs::read_dir(&sgdisk_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    let remote_file = format!("{}/{}", self.cfg.remote_sgdisk_dir, name);
                    let _ = self.adb_run(&["push", &p.display().to_string(), &remote_file], true);
                }
            }
        }

        let binary_path = format!("{}/sgdisk", self.cfg.remote_sgdisk_dir);
        let _ = self.adb_shell(&format!("chmod 755 {}", binary_path), true);
        self.sgdisk_cmd = format!(
            "LD_LIBRARY_PATH={} {}",
            self.cfg.remote_sgdisk_dir, binary_path
        );
        Ok(())
    }

    fn parse_part_info_text(part_num: u32, text: &str) -> Result<PartInfo> {
        let lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();

        let mut code = String::new();
        let mut guid = String::new();
        let mut first = 0u64;
        let mut last = 0u64;
        let mut name = String::new();

        let re_code = Regex::new(r"(?i)Partition GUID code:\s*(\S+)")?;
        let re_guid = Regex::new(r"(?i)Partition unique GUID:\s*(\S+)")?;
        // sgdisk normally prints First sector and Last sector on separate
        // lines.  Keep the two expressions independent so both the Android
        // and desktop builds of sgdisk are accepted.
        let re_first = Regex::new(r"(?i)First sector:\s*(\d+)")?;
        let re_last = Regex::new(r"(?i)Last sector:\s*(\d+)")?;
        let re_name = Regex::new(r"(?i)Partition name:\s*'([^']*)'")?;

        for l in &lines {
            if let Some(c) = re_code.captures(l) {
                code = c[1].to_string();
            }
            if let Some(c) = re_guid.captures(l) {
                guid = c[1].to_string();
            }
            if let Some(c) = re_first.captures(l) {
                first = c[1].parse().unwrap_or(0);
            }
            if let Some(c) = re_last.captures(l) {
                last = c[1].parse().unwrap_or(0);
            }
            if let Some(c) = re_name.captures(l) {
                name = c[1].to_string();
            }
        }

        if code.is_empty() || guid.is_empty() || last <= first {
            bail!("无法解析分区 {} 信息:\n{}", part_num, text);
        }

        Ok(PartInfo {
            number: part_num,
            code,
            guid,
            first,
            last,
            name,
            lines,
        })
    }

    fn parse_part_info(&self, part_num: u32, disk: &str) -> Result<PartInfo> {
        let text = self.adb_shell(
            &format!("{} --info={} {}", self.sgdisk_cmd, part_num, disk),
            false,
        )?;
        Self::parse_part_info_text(part_num, &text)
    }

    pub fn build_plan(&self) -> Result<ExpandPlan> {
        self.mark("读取分区表");
        let print_text = self.adb_shell(
            &format!("{} --print {}", self.sgdisk_cmd, self.cfg.disk),
            false,
        )?;
        let mut logical = 4096u64;
        let mut disk_sectors = 0u64;
        let mut last_usable = 0u64;

        let re_ss = Regex::new(r"Sector size \(logical/physical\):\s*(\d+)")?;
        let re_ds = Regex::new(r"Disk [^:]+:\s*(\d+)\s+sectors")?;
        let re_lu = Regex::new(r"last usable sector is\s*(\d+)")?;

        for line in print_text.lines() {
            if let Some(c) = re_ss.captures(line) {
                logical = c[1].parse().unwrap_or(4096);
            }
            if let Some(c) = re_ds.captures(line) {
                disk_sectors = c[1].parse().unwrap_or(0);
            }
            if let Some(c) = re_lu.captures(line) {
                last_usable = c[1].parse().unwrap_or(0);
            }
        }

        // 同一机型的新旧官方分区表里 super 的编号不同（小米 14 有 32 和 33 两种），以手机上的分区名为准
        let rows = crate::gpt::parse_sgdisk_print(&print_text);
        let super_part = part_number(&rows, "super", self.cfg.super_part);
        let userdata_part = part_number(&rows, "userdata", self.cfg.userdata_part);
        let super_info = self.parse_part_info(super_part, &self.cfg.disk)?;
        let userdata_info = self.parse_part_info(userdata_part, &self.cfg.disk)?;

        if super_info.name != "super" {
            bail!(
                "分区 {} 名称是 {:?}，不是 super",
                super_part,
                super_info.name
            );
        }
        if userdata_info.name != "userdata" {
            bail!(
                "分区 {} 名称是 {:?}，不是 userdata",
                userdata_part,
                userdata_info.name
            );
        }
        if (super_info.last + 1) != userdata_info.first {
            bail!(
                "super 与 userdata 之间还有别的分区（例如新版分区表的 super_ext），目前不支持在这种布局上扩容，分区没有被修改：super_last={}, userdata_first={}",
                super_info.last,
                userdata_info.first
            );
        }
        // 目标大小默认取自 minimum_super_bytes，未必按扇区对齐：向上取整到整扇区
        let target_sectors = self.cfg.target_bytes.div_ceil(logical);
        let target_bytes = target_sectors * logical;
        let new_super_last = super_info.first + target_sectors - 1;
        let new_userdata_first = new_super_last + 1;

        if new_super_last > last_usable {
            bail!(
                "目标 super 结束扇区 {} 超过最后可用扇区 {}",
                new_super_last,
                last_usable
            );
        }
        if new_userdata_first > userdata_info.last {
            bail!(
                "目标 super 超过 userdata 结束扇区：new_userdata_first={}",
                new_userdata_first
            );
        }

        let current_super = (super_info.last - super_info.first + 1) * logical;
        let new_ud_bytes = (userdata_info.last - new_userdata_first + 1) * logical;

        Ok(ExpandPlan {
            disk: self.cfg.disk.clone(),
            sector_bytes: logical,
            disk_sectors,
            last_usable_sector: last_usable,
            target_bytes,
            target_sectors,
            super_info,
            userdata_info,
            current_super_bytes: current_super,
            new_super_last,
            new_userdata_first,
            new_userdata_bytes: new_ud_bytes,
            super_part,
            userdata_part,
        })
    }

    /// 导出 GPT 并打包成 zip 备份，校验通过后才返回；任何一步失败都会中止扩容。
    pub fn create_backup(&mut self, plan: &ExpandPlan) -> Result<PathBuf> {
        let now = Local::now();
        let dev_name = if self.device.is_empty() {
            "unknown-device".to_string()
        } else {
            self.device.clone()
        };
        let zip_path = self.cfg.backup_dir.join(format!(
            "{}-super-expand-{}.zip",
            dev_name,
            now.format("%Y%m%d-%H%M%S")
        ));

        let staging = self.profile.work_dir.join("gpt-backup");
        std::fs::create_dir_all(&staging)?;
        let local_gpt = staging.join(backup::GPT_FILE);
        let _ = std::fs::remove_file(&local_gpt);

        self.mark("备份分区表");
        self.logger.write("正在导出 GPT 分区表…");
        let remote_gpt = format!("{}/wrion-gpt-before.bin", self.remote_tmp_dir());
        self.export_gpt(&remote_gpt, &plan.disk)?;
        let pull = self.adb_run(&["pull", &remote_gpt, &local_gpt.display().to_string()], false)?;
        let _ = self.adb_shell(&format!("rm -f {}", remote_gpt), true);
        let gpt = std::fs::read(&local_gpt).map_err(|e| {
            anyhow!("从手机取回 GPT 备份失败：{:?} 没有生成（{}）。adb 输出：{}\n已停止扩容，分区没有被修改。", local_gpt, e, pull.trim())
        })?;
        if gpt.is_empty() {
            bail!("取回的 GPT 备份是空文件，已停止扩容，分区没有被修改。");
        }

        let plan_content = format!(
            "disk={}\ndevice={}\ncreated={}\nsector_bytes={}\ntarget_bytes={}\ntarget_sectors={}\nsuper_old={}-{}\nsuper_new={}-{}\nuserdata_old={}-{}\nuserdata_new={}-{}\n",
            plan.disk, dev_name, now.format("%Y-%m-%d %H:%M"), plan.sector_bytes, plan.target_bytes, plan.target_sectors,
            plan.super_info.first, plan.super_info.last,
            plan.super_info.first, plan.new_super_last,
            plan.userdata_info.first, plan.userdata_info.last,
            plan.new_userdata_first, plan.userdata_info.last
        );
        backup::write_backup_zip(&zip_path, &gpt, &plan_content)?;
        let _ = std::fs::remove_dir_all(&staging);

        let check = backup::inspect_backup(&zip_path, &self.cfg);
        if !check.supported {
            bail!("GPT 备份校验失败，已停止扩容：{}", check.problems.join("；"));
        }
        self.logger
            .write(&format!("GPT 备份已保存并校验通过：{:?}", zip_path));
        Ok(zip_path)
    }

    pub fn apply_expand(&mut self, plan: &ExpandPlan) -> Result<PathBuf> {
        if plan.current_super_bytes == plan.target_bytes {
            self.logger.write("super 已是目标大小，无需扩容。");
            return Ok(self.cfg.backup_dir.clone());
        }
        if plan.current_super_bytes > plan.target_bytes {
            bail!("当前 super 超过目标大小，脚本不会缩小分区。");
        }

        let backup_dir = self.create_backup(plan)?;

        // Run every destructive operation as a separate command so the user
        // can identify the exact failing step in the log.
        self.mark("清除数据");
        self.logger.write("步骤 1/9：卸载 /data");
        let _ = self.adb_shell("umount -l /data", true);
        self.logger.write("步骤 2/9：卸载 /metadata");
        let _ = self.adb_shell("umount -l /metadata", true);
        self.logger.write("步骤 3/9：Recovery 擦除 data");
        let _ = self.adb_shell("twrp wipe data", true);
        self.logger.write("步骤 4/9：Recovery 擦除 metadata");
        let _ = self.adb_shell("twrp wipe metadata", true);
        let commands =
            [
                format!(
                    "{} --delete={} {}",
                    self.sgdisk_cmd, plan.super_part, plan.disk
                ),
                format!(
                    "{} --delete={} {}",
                    self.sgdisk_cmd, plan.userdata_part, plan.disk
                ),
                format!(
                "{} --new={}:{}:{} --change-name={}:{} --typecode={}:{} --partition-guid={}:{} {}",
                self.sgdisk_cmd,
                plan.super_part, plan.super_info.first, plan.new_super_last,
                plan.super_part, plan.super_info.name,
                plan.super_part, plan.super_info.code,
                plan.super_part, plan.super_info.guid,
                plan.disk,
            ),
                format!(
                "{} --new={}:{}:{} --change-name={}:{} --typecode={}:{} --partition-guid={}:{} {}",
                self.sgdisk_cmd,
                plan.userdata_part, plan.new_userdata_first, plan.userdata_info.last,
                plan.userdata_part, plan.userdata_info.name,
                plan.userdata_part, plan.userdata_info.code,
                plan.userdata_part, plan.userdata_info.guid,
                plan.disk,
            ),
            ];
        self.mark("重写分区表");
        for (index, command) in commands.iter().enumerate() {
            self.detail(format!("分区表操作 {}/{}", index + 1, commands.len()));
            self.logger
                .write(&format!("步骤 {}/9：执行 GPT 操作 {}", index + 5, command));
            let output = self.gpt_shell(command).map_err(|e| anyhow!(
                "重写分区表时中断（第 {}/{} 步），分区表可能只改了一半。\n不要重启或关机。先重试；仍然失败就到“恢复官方分区表”，用刚才的备份（{}）或官方分区表恢复。\n{}",
                index + 1, commands.len(), backup_dir.display(), e
            ))?;
            self.logger
                .write(&format!("GPT 操作 {} 输出：{}", index + 1, output));
        }

        // 备份 GPT 写失败时 sgdisk 也返回非 0，这里以实际读回的分区范围为准。
        for (part, first, last) in [
            (plan.super_part, plan.super_info.first, plan.new_super_last),
            (plan.userdata_part, plan.new_userdata_first, plan.userdata_info.last),
        ] {
            let info = self.parse_part_info(part, &plan.disk)?;
            if info.first != first || info.last != last {
                bail!(
                    "分区表写入后核对失败：分区 {} 实际为 {}-{}，预期 {}-{}。请不要重启手机，用备份恢复官方分区表。",
                    part, info.first, info.last, first, last
                );
            }
        }

        self.mark("格式化 userdata");
        self.logger.write("步骤 9/9：格式化新 userdata");
        let _ = self.adb_shell("twrp wipe data", true);

        Ok(backup_dir)
    }

    pub fn list_backups(&self) -> Vec<BackupInfo> {
        backup::list_backups(&self.cfg)
    }

    /// 用备份（zip 或旧版目录）恢复扩容前的官方 GPT，并核对恢复后的分区范围。
    pub fn restore_official(&mut self, backup_path: &Path, recovery: &RecoveryChoice) -> Result<()> {
        self.mark("检查备份");
        let check = backup::inspect_backup(backup_path, &self.cfg);
        if !check.supported {
            bail!("这个备份不能用于当前刷机包：{}", check.problems.join("；"));
        }
        let contents = backup::read_backup(backup_path)?;

        self.ensure_recovery(recovery, false)?;
        if let Some(expected) = check.device.as_deref().filter(|d| *d != "unknown-device") {
            if !self.identities.iter().any(|d| d == expected) {
                bail!(
                    "备份来自 {}，当前手机是 {}。为防止写错分区表，已停止恢复。",
                    expected,
                    self.device
                );
            }
        }
        self.init_sgdisk()?;
        self.mark("核对分区布局");
        self.check_backup_layout(&contents.gpt)?;

        let local_gpt = self.profile.work_dir.join("gpt-restore.bin");
        std::fs::create_dir_all(&self.profile.work_dir)?;
        std::fs::write(&local_gpt, &contents.gpt)?;

        let remote_gpt = format!("{}/wrion-gpt-restore.bin", self.remote_tmp_dir());
        self.adb_run(&["push", &local_gpt.display().to_string(), &remote_gpt], false)?;
        let _ = std::fs::remove_file(&local_gpt);
        let size = self
            .adb_shell(&format!("wc -c < {}", remote_gpt), true)
            .unwrap_or_default();
        if size.trim().parse::<usize>().ok() != Some(contents.gpt.len()) {
            bail!("GPT 备份没有完整推送到手机（{}，手机上大小 {:?}），已停止恢复，分区没有被修改。", remote_gpt, size.trim());
        }

        self.mark("写入官方分区表");
        self.logger.write("正在通过 sgdisk 恢复官方 GPT…");
        let cmd = format!(
            "{} --load-backup={} {}",
            self.sgdisk_cmd, remote_gpt, self.cfg.disk
        );
        let res = self.gpt_shell(&cmd)?;
        self.logger.write(&format!("恢复输出: {}", res));
        let _ = self.adb_shell(&format!("rm -f {}", remote_gpt), true);

        self.mark("核对分区范围");
        self.verify_restored(&contents.plan)?;

        self.mark("清除数据");
        self.logger.write("官方分区表恢复成功，正在格式化数据…");
        let _ = self.adb_shell("twrp wipe data", true);
        let _ = self.adb_shell("twrp wipe metadata", true);
        Ok(())
    }

    fn print_rows(&self) -> Result<Vec<crate::gpt::GptPart>> {
        let text = self.adb_shell(&format!("{} --print {}", self.sgdisk_cmd, self.cfg.disk), false)?;
        Ok(crate::gpt::parse_sgdisk_print(&text))
    }

    /// 备份之后手机可能换过另一版官方分区表。除 super / userdata 外位置有任何不同就不能写回，
    /// 否则 devinfo、misc 等分区会错位。
    fn check_backup_layout(&self, gpt: &[u8]) -> Result<()> {
        let backup = match crate::gpt::parse_sgdisk_backup(gpt, 4096) {
            Ok(table) => table,
            Err(e) => {
                self.logger.write(&format!("[注意] 备份里的分区项无法解析（{}），跳过布局核对", e));
                return Ok(());
            }
        };
        let diff = crate::gpt::layout_diff(&backup.parts, &self.print_rows()?);
        if !diff.is_empty() {
            bail!(
                "这份备份和手机现在的分区布局不是同一版，写回会让其他分区错位。已停止恢复，分区没有被修改。\n涉及分区：{}",
                diff.join("、")
            );
        }
        self.logger.write("布局核对通过：除 super / userdata 外与备份一致");
        Ok(())
    }

    /// 恢复后读取 super / userdata 的扇区范围，与备份记录的扩容前范围比对。
    fn verify_restored(&self, plan: &std::collections::HashMap<String, String>) -> Result<()> {
        let rows = self.print_rows()?;
        let checks = [
            (part_number(&rows, "super", self.cfg.super_part), "super_old"),
            (part_number(&rows, "userdata", self.cfg.userdata_part), "userdata_old"),
        ];
        for (part, key) in checks {
            let Some((first, last)) = plan.get(key).and_then(|v| backup::parse_range(v)) else {
                self.logger
                    .write(&format!("备份未记录 {}，跳过恢复结果核对", key));
                continue;
            };
            let info = self.parse_part_info(part, &self.cfg.disk)?;
            if info.first != first || info.last != last {
                bail!(
                    "恢复后分区 {} 范围为 {}-{}，与备份记录的 {}-{} 不一致，请不要重启手机并联系作者",
                    part,
                    info.first,
                    info.last,
                    first,
                    last
                );
            }
        }
        self.logger.write("恢复结果核对通过：分区范围与扩容前一致");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{part_number, ExpandSession, RecoveryChoice};

    #[test]
    fn partition_numbers_follow_names() {
        // 小米 14 新版官方分区表：super 33、userdata 34，与内置默认值 32/33 不同
        let rows = crate::gpt::parse_sgdisk_print(
            "  32          214528          241151   104.0 MiB   FFFF  vm-persist\n  33          241152         3124735   11.0 GiB    FFFF  super\n  34         3124736       124895226   464.5 GiB   A03A  userdata\n",
        );
        assert_eq!((part_number(&rows, "super", 32), part_number(&rows, "userdata", 33)), (33, 34));
        assert_eq!(part_number(&[], "super", 32), 32);
    }

    #[test]
    fn recovery_defaults_to_package() {
        assert_eq!(RecoveryChoice::default(), RecoveryChoice::Package);
        let parse = |s: &str| serde_json::from_str::<RecoveryChoice>(s).unwrap();
        assert_eq!(parse(r#"{"kind":"package"}"#), RecoveryChoice::Package);
        assert_eq!(parse(r#"{"kind":"installed"}"#), RecoveryChoice::Installed);
        assert_eq!(parse(r#"{"kind":"image","path":"D:/twrp.img"}"#), RecoveryChoice::Image { path: "D:/twrp.img".into() });
    }

    #[test]
    fn parses_sgdisk_sector_fields_on_separate_lines() {
        let output = r#"Partition GUID code: 8A12DE1-5E41-4C3B-8B4C-B1441E5D3A38 (Unknown)
Partition unique GUID: 821E3EBA-1B33-F194-B4B3-2FD3EABB567F
First sector: 228864 (at 894.0 MiB)
Last sector: 4423167 (at 16.9 GiB)
Partition size: 4194304 sectors (16.0 GiB)
Attribute flags: 0000000000000000
Partition name: 'super'
"#;

        let info = ExpandSession::parse_part_info_text(32, output).unwrap();
        assert_eq!(info.number, 32);
        assert_eq!(info.first, 228864);
        assert_eq!(info.last, 4423167);
        assert_eq!(info.name, "super");
    }
}
