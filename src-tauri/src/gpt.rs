//! 解析 GPT 分区表镜像，以及用官方线刷包里的 `gpt_both0.bin` 在 Fastboot 下恢复官方分区表。
//!
//! 扩容只改 LUN 0（/dev/block/sda）的 super 和 userdata，所以只刷 `partition:0`，其他 LUN 一律不动。
//!
//! 同一机型的官方分区表也有新旧几种布局（例如 devinfo 在旧布局的扇区 8192、新布局的 32768）。
//! 直接把另一种布局刷进去，devinfo 等分区会错位，可能丢失解锁状态。因此写入前先核对：
//! - super 之前的分区都一致，只是尾部（super / super_ext / userdata）不同：直接在 Fastboot 下写入；
//! - 前面的分区也变了：返回 `needs_upgrade`，改由 [`crate::relayout`] 在 Recovery 里连数据一起搬过去。

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Serialize;

use crate::config::FlashProfile;
use crate::device::{parse_size, DeviceSession};
use crate::expand::ExpandProgress;
use crate::model;

pub const GPT_BOTH: &str = "gpt_both0.bin";
const SIGNATURE: &[u8] = b"EFI PART";
const MAX_GPT_BYTES: u64 = 1 << 20;
/// 磁盘尾部、恢复时会重新划分的分区。新版官方分区表多了 super_ext，旧布局的手机上没有它。
const TAIL: [&str; 3] = ["super", "super_ext", "userdata"];
/// 内容不需要保留的分区：预留空间、日志、崩溃转储，以及恢复后本来就要清除的数据。
const DISPOSABLE: [&str; 9] = ["rawdump", "logfs", "oops", "mtdblk", "blackbox", "mem", "metadata", "cache", "charger"];

/// 是否属于会重新划分的尾部。super_ext 只有排在 super 之后才算。
fn is_tail(part: &GptPart, super_first: u64) -> bool {
    TAIL.contains(&part.name.as_str()) && part.first >= super_first
}

fn super_first(parts: &[GptPart]) -> u64 {
    parts.iter().find(|p| p.name == "super").map_or(u64::MAX, |p| p.first)
}

fn is_disposable(name: &str) -> bool {
    DISPOSABLE.contains(&name) || name.strip_prefix("bk").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// 内置的官方分区表：(机型代号, gpt_both0.bin)。
const BUILTIN: &[(&str, &[u8])] = &[("houji", include_bytes!("../resources/gpt/houji/gpt_both0.bin"))];

pub const STEPS: &[&str] = &["检查分区表文件", "连接手机", "核对机型", "核对分区布局", "写入官方分区表", "核对分区大小", "清除数据"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GptPart {
    pub number: u32,
    pub name: String,
    pub first: u64,
    /// 最后一个扇区；空分区（官方表里等待撑满磁盘的 userdata）为 first - 1
    pub last: u64,
}

impl GptPart {
    pub fn sectors(&self) -> u64 {
        (self.last + 1).saturating_sub(self.first)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GptTable {
    pub sector_bytes: u64,
    pub parts: Vec<GptPart>,
}

impl GptTable {
    pub fn find(&self, name: &str) -> Option<&GptPart> {
        self.parts.iter().find(|p| p.name == name)
    }

    pub fn bytes_of(&self, name: &str) -> Option<u64> {
        self.find(name).map(|p| p.sectors() * self.sector_bytes)
    }
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut crc, byte| {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(d[at..at + 4].try_into().unwrap())
}

fn u64_at(d: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(d[at..at + 8].try_into().unwrap())
}

struct Header {
    my_lba: u64,
    other_lba: u64,
    count: usize,
    entry_size: usize,
    entries_crc: u32,
}

fn read_header(data: &[u8], at: usize) -> Result<Header> {
    let raw = data.get(at..at + 92).filter(|h| h.starts_with(SIGNATURE)).ok_or_else(|| anyhow!("没有找到 GPT 头"))?;
    let size = u32_at(raw, 12) as usize;
    let full = data.get(at..at + size).filter(|_| (92..=512).contains(&size)).ok_or_else(|| anyhow!("GPT 头长度无效"))?;
    let mut copy = full.to_vec();
    copy[16..20].fill(0);
    if crc32(&copy) != u32_at(raw, 16) {
        bail!("GPT 头校验失败，文件可能已损坏");
    }
    let header = Header {
        my_lba: u64_at(raw, 24),
        other_lba: u64_at(raw, 32),
        count: u32_at(raw, 80) as usize,
        entry_size: u32_at(raw, 84) as usize,
        entries_crc: u32_at(raw, 88),
    };
    if header.count == 0 || header.count > 256 || header.entry_size != 128 {
        bail!("GPT 分区项数量或大小无效");
    }
    Ok(header)
}

fn read_entries(data: &[u8], at: usize, header: &Header) -> Result<Vec<GptPart>> {
    let raw = data.get(at..at + header.count * header.entry_size).ok_or_else(|| anyhow!("GPT 分区项不完整"))?;
    if crc32(raw) != header.entries_crc {
        bail!("GPT 分区项校验失败，文件可能已损坏");
    }
    let mut parts = Vec::new();
    for (i, e) in raw.chunks_exact(header.entry_size).enumerate() {
        if e[..16].iter().all(|b| *b == 0) {
            continue;
        }
        let name: Vec<u16> = e[56..128].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        let part = GptPart { number: i as u32 + 1, name: String::from_utf16_lossy(&name), first: u64_at(e, 32), last: u64_at(e, 40) };
        if part.last == u64::MAX || part.last + 1 < part.first {
            bail!("分区 {} 的范围无效", part.name);
        }
        parts.push(part);
    }
    Ok(parts)
}

/// 解析并严格检查官方的 `gpt_both0.bin`（主表 + 备份表）。
pub fn parse_gpt_both(data: &[u8]) -> Result<GptTable> {
    let sector = [4096usize, 512]
        .into_iter()
        .find(|s| data.get(*s..).is_some_and(|d| d.starts_with(SIGNATURE)))
        .ok_or_else(|| anyhow!("不是有效的 GPT 分区表镜像"))?;
    let main = read_header(data, sector)?;
    let parts = read_entries(data, sector * 2, &main)?;

    // fastboot 要的是同时带主表和备份表的 gpt_both；gpt_main / gpt_backup / gpt_empty 都不行
    let backup = (sector * 2..data.len())
        .step_by(sector)
        .find(|at| data[*at..].starts_with(SIGNATURE))
        .ok_or_else(|| anyhow!("文件里只有主分区表，没有备份分区表。请选择 {}", GPT_BOTH))
        .and_then(|at| read_header(data, at))?;
    if backup.my_lba != main.other_lba || backup.entries_crc != main.entries_crc {
        bail!("主分区表和备份分区表不一致，文件可能已损坏");
    }

    let table = GptTable { sector_bytes: sector as u64, parts };
    let (Some(sup), Some(data_part)) = (table.find("super"), table.find("userdata")) else {
        let sample = table.parts.iter().take(3).map(|p| p.name.as_str()).collect::<Vec<_>>().join("、");
        bail!("这份分区表属于手机的另一块存储区（里面是 {} 等分区），本来就没有 super 和 userdata，不能用来恢复。需要的是 {}", sample, GPT_BOTH);
    };
    if sup.sectors() == 0 || data_part.first <= sup.last {
        bail!("super 与 userdata 的位置不正常，不是预期的官方分区表");
    }
    let mut sorted: Vec<&GptPart> = table.parts.iter().filter(|p| p.sectors() > 0).collect();
    sorted.sort_by_key(|p| p.first);
    if sorted.windows(2).any(|w| w[1].first <= w[0].last) {
        bail!("分区范围互相重叠，不是有效的官方分区表");
    }
    if table.parts.iter().any(|p| p.name != "userdata" && p.last >= data_part.first) {
        bail!("userdata 不是最后一个分区，不是预期的官方分区表");
    }
    Ok(table)
}

/// 解析 `sgdisk --backup` 导出的文件：保护 MBR、主表头、备份表头各 512 字节，随后是分区项。
pub fn parse_sgdisk_backup(data: &[u8], sector_bytes: u64) -> Result<GptTable> {
    let header = read_header(data, 512)?;
    Ok(GptTable { sector_bytes, parts: read_entries(data, 1536, &header)? })
}

/// 解析 `sgdisk --print` 的分区列表。
pub fn parse_sgdisk_print(text: &str) -> Vec<GptPart> {
    let re = Regex::new(r"(?m)^\s*(\d+)\s+(\d+)\s+(\d+)\s+[\d.]+\s+\S+\s+[0-9A-Fa-f]{4}\s+(\S[^\r\n]*?)\s*$").unwrap();
    re.captures_iter(text)
        .filter_map(|c| {
            Some(GptPart { number: c[1].parse().ok()?, first: c[2].parse().ok()?, last: c[3].parse().ok()?, name: c[4].to_string() })
        })
        .collect()
}

/// 除尾部（super / super_ext / userdata）外，两份分区表里位置不同（或只有一边有）的分区名。
pub fn layout_diff(a: &[GptPart], b: &[GptPart]) -> Vec<String> {
    let differs = |from: &[GptPart], other: &[GptPart]| -> Vec<String> {
        let start = super_first(from);
        from.iter()
            .filter(|p| !is_tail(p, start))
            .filter(|p| !other.iter().any(|q| q.name == p.name && q.first == p.first && q.last == p.last))
            .map(|p| p.name.clone())
            .collect()
    };
    let mut names = differs(a, b);
    names.extend(differs(b, a));
    names.sort();
    names.dedup();
    names
}

/// 用 Fastboot 能读到的分区大小核对布局。返回 (大小不一致的分区, 手机上没有或读不到的分区)。
pub fn size_diff(official: &GptTable, size_of: impl Fn(&str) -> Option<u64>) -> (Vec<String>, Vec<String>) {
    let (mut wrong, mut missing) = (Vec::new(), Vec::new());
    let start = super_first(&official.parts);
    for part in official.parts.iter().filter(|p| !is_tail(p, start)) {
        match size_of(&part.name) {
            Some(size) if size == part.sectors() * official.sector_bytes => {}
            Some(_) => wrong.push(part.name.clone()),
            None => missing.push(part.name.clone()),
        }
    }
    (wrong, missing)
}

/// 一份可用于恢复的官方分区表。
#[derive(Debug, Clone, Serialize)]
pub struct OfficialGptInfo {
    /// 传回给 [`restore`] 的标识：`builtin:<机型>` 或文件路径
    pub source: String,
    pub label: String,
    /// 适用机型；文件里没有记录时为空
    pub device: Option<String>,
    pub super_bytes: Option<u64>,
    pub supported: bool,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStatus {
    /// 已写入官方分区表
    Restored,
    /// 手机本来就是官方大小，什么都没有写入
    Unchanged,
    /// 手机是另一版布局，什么都没有写入；要用 [`crate::relayout`] 连数据一起升级
    NeedsUpgrade,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreOutcome {
    pub status: RestoreStatus,
    pub message: String,
}

fn device_in_misc(text: &str) -> Option<String> {
    crate::backup::parse_plan(text).get("device").filter(|d| !d.is_empty()).cloned()
}

/// 官方包的 device 可能带地区后缀（houji_global），机型代号是下划线前面的部分。
pub(crate) fn same_device(package_device: &str, product: &str) -> bool {
    package_device == product || package_device.strip_prefix(product).is_some_and(|rest| rest.starts_with('_'))
}

fn read_limited(path: &Path) -> Result<Vec<u8>> {
    let size = std::fs::metadata(path).with_context(|| format!("无法读取 {}", path.display()))?.len();
    if size > MAX_GPT_BYTES {
        bail!("{} 太大，不是分区表文件", path.display());
    }
    Ok(std::fs::read(path)?)
}

/// 选到了同一套里的别的文件（gpt_both4.bin、gpt_main0.bin…）时，找同一文件夹里能用的 `gpt_both0.bin`。
fn usable_sibling(source: &str) -> Option<String> {
    let path = Path::new(source);
    if source.starts_with("builtin:") || !path.is_file() {
        return None;
    }
    let sibling = path.with_file_name(GPT_BOTH);
    let data = (sibling != path && sibling.is_file()).then(|| read_limited(&sibling).ok())??;
    parse_gpt_both(&data).ok().map(|_| sibling.display().to_string())
}

/// 读取分区表：内置、`gpt_both0.bin`、含有它的 zip，或官方线刷包目录。返回 (内容, 适用机型)。
pub(crate) fn load(source: &str) -> Result<(Vec<u8>, Option<String>)> {
    if let Some(name) = source.strip_prefix("builtin:") {
        let (_, data) = BUILTIN.iter().find(|(n, _)| *n == name).ok_or_else(|| anyhow!("没有内置 {} 的官方分区表", name))?;
        return Ok((data.to_vec(), Some(name.to_string())));
    }
    let path = Path::new(source);
    if path.is_dir() {
        let file = [path.join(GPT_BOTH), path.join("images").join(GPT_BOTH)]
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| anyhow!("这个文件夹里没有 {}（也没有 images/{}）", GPT_BOTH, GPT_BOTH))?;
        return load(&file.display().to_string());
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        let file = std::fs::File::open(path).with_context(|| format!("无法打开 {}", path.display()))?;
        let mut zip = zip::ZipArchive::new(file).map_err(|_| anyhow!("这不是有效的 zip 压缩包"))?;
        let member = |zip: &zip::ZipArchive<std::fs::File>, name: &str| {
            zip.file_names().filter(|n| n.replace('\\', "/").rsplit('/').next() == Some(name)).min_by_key(|n| n.len()).map(String::from)
        };
        let read = |zip: &mut zip::ZipArchive<std::fs::File>, name: &str| -> Result<Vec<u8>> {
            let entry = zip.by_name(name)?;
            if entry.size() > MAX_GPT_BYTES {
                bail!("{} 太大，不是分区表文件", name);
            }
            let mut buf = Vec::new();
            entry.take(MAX_GPT_BYTES).read_to_end(&mut buf)?;
            Ok(buf)
        };
        let gpt = member(&zip, GPT_BOTH).ok_or_else(|| anyhow!("压缩包里没有 {}", GPT_BOTH))?;
        let data = read(&mut zip, &gpt)?;
        let misc = member(&zip, "misc.txt").and_then(|n| read(&mut zip, &n).ok());
        return Ok((data, misc.and_then(|m| device_in_misc(&String::from_utf8_lossy(&m)))));
    }
    // 官方包：images/gpt_both0.bin 的上一层有 misc.txt
    let device = path
        .ancestors()
        .skip(1)
        .take(2)
        .find_map(|dir| std::fs::read_to_string(dir.join("misc.txt")).ok())
        .and_then(|t| device_in_misc(&t));
    Ok((read_limited(path)?, device))
}

pub fn inspect(source: &str, codenames: &[String]) -> OfficialGptInfo {
    let label = match source.strip_prefix("builtin:") {
        Some(_) => "工具内置的官方分区表".to_string(),
        None => Path::new(source).file_name().map_or_else(|| source.to_string(), |n| n.to_string_lossy().into_owned()),
    };
    let mut info = OfficialGptInfo {
        source: source.to_string(), label, device: None, super_bytes: None, supported: false, problems: Vec::new(), warnings: Vec::new(),
    };
    let read = |source: &str| load(source).and_then(|(data, device)| Ok((parse_gpt_both(&data)?, device)));
    let mut parsed = read(source);
    if parsed.is_err() {
        // 用户选错了同一套里的文件：直接换成对的，不让用户自己排查
        if let Some(better) = usable_sibling(source) {
            info.warnings.push(format!("你选的 {} 不能用来恢复，已自动改用同一文件夹里的 {}", info.label, GPT_BOTH));
            info.label = GPT_BOTH.to_string();
            parsed = read(&better);
            info.source = better;
        }
    }
    match parsed {
        Ok((table, device)) => {
            info.super_bytes = table.bytes_of("super");
            match device.as_deref() {
                Some(d) if !codenames.iter().any(|c| same_device(d, c)) => {
                    info.problems.push(format!("这份分区表属于 {}，当前刷机包支持 {}", d, codenames.join(" / ")))
                }
                None => info.warnings.push("文件里没有写明机型，请确认它来自这台手机的官方线刷包。写入前工具会核对手机的分区布局".to_string()),
                _ => {}
            }
            info.device = device;
        }
        Err(e) => {
            info.problems.push(format!("{:#}", e));
            if BUILTIN.iter().any(|(name, _)| codenames.iter().any(|c| c == name)) {
                info.problems.push("也可以直接选列表里工具内置的那一份".to_string());
            }
        }
    }
    info.supported = info.problems.is_empty();
    info
}

/// 不用用户找文件就能用的分区表：当前刷机包自带的，以及内置的。
pub fn available(profile: &FlashProfile) -> Vec<OfficialGptInfo> {
    let mut list = Vec::new();
    let in_package = profile.images_dir.join(GPT_BOTH);
    if in_package.is_file() {
        let mut info = inspect(&in_package.display().to_string(), &profile.codenames);
        info.label = "当前刷机包自带的分区表".to_string();
        list.push(info);
    }
    list.extend(
        BUILTIN
            .iter()
            .filter(|(name, _)| profile.codenames.iter().any(|c| c == name))
            .map(|(name, _)| inspect(&format!("builtin:{}", name), &profile.codenames)),
    );
    list
}

fn partition_size(session: &DeviceSession, name: &str) -> Option<u64> {
    session.getvar(&format!("partition-size:{}", name), true).ok().flatten().and_then(|v| parse_size(&v).ok()).filter(|v| *v > 0)
}

/// 磁盘尾部三个分区的大小；没有这个分区或读不到时为空。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TailSizes {
    pub sup: Option<u64>,
    pub ext: Option<u64>,
    pub userdata: Option<u64>,
}

impl TailSizes {
    pub fn read(size_of: impl Fn(&str) -> Option<u64>) -> Self {
        Self { sup: size_of("super"), ext: size_of("super_ext"), userdata: size_of("userdata") }
    }

    /// 三者之和，重新划分前后应当不变。
    pub fn total(&self) -> Option<u64> {
        Some(self.sup? + self.ext.unwrap_or(0) + self.userdata?)
    }
}

/// 写入后核对尾部分区的大小。`total` 是写入前的总和，写入后应当不变。
pub fn check_written(now: TailSizes, official: &GptTable, total: Option<u64>) -> Result<()> {
    for (name, now, want) in [("super", now.sup, official.bytes_of("super")), ("super_ext", now.ext, official.bytes_of("super_ext"))] {
        if now != want {
            bail!("{} 为 {:?} 字节，应为 {:?} 字节", name, now, want);
        }
    }
    let Some(userdata) = now.userdata.filter(|v| *v > 0) else {
        bail!("userdata 大小为 0 或读不到，没有自动撑满剩余空间");
    };
    let fixed = now.sup.unwrap_or(0) + now.ext.unwrap_or(0);
    if let Some(want) = total.map(|t| t.saturating_sub(fixed)) {
        if userdata.abs_diff(want) > 64 << 20 {
            bail!("userdata 为 {} 字节，应为约 {} 字节", userdata, want);
        }
    }
    Ok(())
}

/// 在 Bootloader 下刷入官方分区表，不需要 Recovery，也不需要扩容前的备份。
/// 完成后手机停在 Bootloader，必须接着完整刷入官方线刷包。
pub fn restore(profile: &FlashProfile, session: &mut DeviceSession, source: &str) -> Result<RestoreOutcome> {
    let mark = |session: &DeviceSession, current: usize| {
        session.logger.emit("expand_progress", ExpandProgress { phase: "official", steps: STEPS, current, detail: None });
    };
    const UNTOUCHED: &str = "已停止，分区没有被修改。";

    mark(session, 0);
    let (data, device) = load(source)?;
    let table = parse_gpt_both(&data)?;

    mark(session, 1);
    let chosen = session.serial.clone();
    if chosen.is_none() && session.list_fastboot_serials()?.len() + session.list_adb_devices()?.len() > 1 {
        bail!("同时连接了多台手机，请只保留要恢复的那一台。{}", UNTOUCHED);
    }
    session.select_device(chosen.as_deref())?;

    mark(session, 2);
    let product = model::confirm_model(session, &profile.codenames)?;
    if let Some(d) = device.as_deref().filter(|d| !same_device(d, &product)) {
        bail!("机型不匹配：这份分区表属于 {}，手机是 {}。{}", d, product, UNTOUCHED);
    }
    if session.getvar("is-userspace", true)?.is_some_and(|v| v.eq_ignore_ascii_case("yes")) {
        session.run_fastboot(&["reboot", "bootloader"], Some("从 fastbootd 返回 bootloader"), false)?;
        session.wait_for_mode(false, 90)?;
    }
    if session.getvar("unlocked", true)?.as_deref().and_then(crate::device::parse_unlocked) == Some(false) {
        bail!("手机还没有解锁 Bootloader（device is locked），不能写入分区表。{}", UNTOUCHED);
    }

    mark(session, 3);
    let link = crate::link::test(&session.fastboot, session.serial.as_deref(), &session.logger);
    if link.level == crate::link::LinkLevel::Unstable {
        bail!("{}\n{}", link.message, UNTOUCHED);
    }
    let (wrong, missing) = size_diff(&table, |name| partition_size(session, name));
    if !wrong.is_empty() || !missing.is_empty() {
        let list = |names: &[String]| names.join("、");
        session.logger.write(&format!("布局核对未通过。大小不同：{}；手机上没有或读不到：{}", list(&wrong), list(&missing)));
        return Ok(RestoreOutcome {
            status: RestoreStatus::NeedsUpgrade,
            message: format!("手机现在是另一版分区布局，有 {} 个分区的位置或大小不同。目前什么都没有写入。", wrong.len() + missing.len()),
        });
    }
    let before = TailSizes::read(|name| partition_size(session, name));
    let total = before.total();
    if before.sup == table.bytes_of("super") && before.ext == table.bytes_of("super_ext") {
        session.logger.write("手机的 super 已经是官方大小，没有写入分区表");
        mark(session, STEPS.len());
        return Ok(RestoreOutcome { status: RestoreStatus::Unchanged, message: "手机的 Super 已经是官方大小，分区和数据都没有改动。".to_string() });
    }

    mark(session, 4);
    let dir = profile.work_dir.join("gpt-official");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(GPT_BOTH);
    std::fs::write(&file, &data)?;
    let arg = file.display().to_string();
    let written = session.run_fastboot(&["flash", "partition:0", &arg], Some("写入官方分区表 partition:0"), false);
    let _ = std::fs::remove_dir_all(&dir);
    written.map_err(|e| anyhow!("写入官方分区表失败。先不要重启或关机，保持连接后重试一次。\n{:#}", e))?;

    mark(session, 5);
    let check = |session: &DeviceSession| check_written(TailSizes::read(|name| partition_size(session, name)), &table, total);
    if let Err(first) = check(session) {
        // 有的 Bootloader 要重启后才会重新读取分区表
        session.logger.write(&format!("分区大小还没有更新（{}），重启 Bootloader 后再核对", first));
        session.run_fastboot(&["reboot", "bootloader"], Some("重启 bootloader 重新读取分区表"), false)?;
        std::thread::sleep(Duration::from_secs(2));
        session.wait_for_mode(false, 90)?;
        check(session).map_err(|e| anyhow!("写入后核对没有通过：{}。\n不要重启进系统，保持在 Fastboot 画面后重试，或用扩容前的备份恢复。", e))?;
    }
    session.logger.write("官方分区表已写入，分区大小核对通过");

    mark(session, 6);
    // 分区位置变了，旧数据已经作废；擦除失败也不影响，接下来的完整线刷会再清一次
    let ext = table.find("super_ext").map(|_| "super_ext");
    for part in ext.into_iter().chain(["metadata", "userdata"]) {
        session.run_fastboot(&["erase", part], Some(&format!("擦除 {}", part)), true)?;
    }
    mark(session, STEPS.len());
    Ok(RestoreOutcome { status: RestoreStatus::Restored, message: "官方分区表已写入并核对通过，手机停在 Fastboot 画面。".to_string() })
}

/// 换布局时要连数据一起搬的一个分区（单位：扇区）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub name: String,
    pub from: u64,
    pub to: u64,
    pub sectors: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutPlan {
    pub moves: Vec<Move>,
    /// 新布局里新增的分区 (名称, 起始, 扇区数)：清零，不留下旧分区的残余内容
    pub blank: Vec<(String, u64, u64)>,
}

/// 比较手机现有布局和官方表，得出哪些分区要搬。手机上有内容、官方表却放不下的，一律拒绝。
pub fn plan_layout(phone: &[GptPart], official: &GptTable) -> Result<LayoutPlan> {
    let head = |parts: &[GptPart]| -> Vec<GptPart> {
        let start = super_first(parts);
        parts.iter().filter(|p| !is_tail(p, start)).cloned().collect()
    };
    let (old, new) = (head(phone), head(&official.parts));
    if !["super", "userdata"].iter().all(|n| phone.iter().any(|p| p.name == *n)) {
        bail!("手机现在的分区表不完整（缺少 super 或 userdata），不能自动升级布局");
    }
    for list in [&old, &new] {
        let mut names: Vec<_> = list.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            bail!("分区表里有重名的分区，不能自动升级布局");
        }
    }
    let mut plan = LayoutPlan::default();
    // 旧分区原地拆成 _a / _b（例如 countrycode）：内容还在原位，不用搬，也不能清零
    let mut kept: Vec<&GptPart> = Vec::new();
    for part in old.iter().filter(|p| !is_disposable(&p.name)) {
        match new.iter().find(|n| n.name == part.name) {
            Some(target) if target.sectors() < part.sectors() => {
                bail!("新布局里的 {} 比手机现在的小，内容放不下。这份分区表可能比手机的更旧，请换用更新的官方包", part.name)
            }
            Some(target) if target.first == part.first => kept.push(part),
            Some(target) => plan.moves.push(Move { name: part.name.clone(), from: part.first, to: target.first, sectors: part.sectors() }),
            None if new.iter().any(|n| n.name == format!("{}_a", part.name) && n.first == part.first) => kept.push(part),
            None => bail!("手机上的 {} 在这份分区表里没有。这份分区表可能比手机的更旧，请换用更新的官方包", part.name),
        }
    }
    for part in new.iter().filter(|p| p.sectors() > 0 && !is_disposable(&p.name)) {
        let known = old.iter().any(|o| o.name == part.name);
        if !known && !kept.iter().any(|k| part.first <= k.last && k.first <= part.last) {
            plan.blank.push((part.name.clone(), part.first, part.sectors()));
        }
    }
    Ok(plan)
}

/// 用官方表的分区项替换手机 `sgdisk --backup` 文件里的分区项，userdata 撑满到最后可用扇区。
/// 表头（磁盘 GUID、可用范围、备份表位置）保留手机自己的，得到的文件交给 `sgdisk --load-backup`。
pub fn rebuild_backup(phone_backup: &[u8], gpt_both: &[u8]) -> Result<Vec<u8>> {
    let official = parse_gpt_both(gpt_both)?;
    let main = read_header(phone_backup, 512)?;
    read_header(phone_backup, 1024)?;
    read_entries(phone_backup, 1536, &main)?;
    let (first_usable, last_usable) = (u64_at(phone_backup, 512 + 40), u64_at(phone_backup, 512 + 48));
    if official.parts.iter().any(|p| p.first < first_usable || p.number as usize > main.count) {
        bail!("官方分区表超出手机磁盘的可用范围");
    }
    let userdata = official.find("userdata").ok_or_else(|| anyhow!("官方分区表没有 userdata"))?;
    // 至少给 userdata 留 8 GiB，防止把大容量机型的表写到放不下的磁盘上
    if userdata.first + (8 << 30) / official.sector_bytes > last_usable {
        bail!("手机的存储空间放不下这份官方分区表");
    }
    let mut out = phone_backup.to_vec();
    let entries = &mut out[1536..1536 + main.count * 128];
    entries.fill(0);
    let source = official.sector_bytes as usize * 2;
    for part in &official.parts {
        let at = (part.number as usize - 1) * 128;
        entries[at..at + 128].copy_from_slice(&gpt_both[source + at..source + at + 128]);
    }
    let at = (userdata.number as usize - 1) * 128 + 40;
    entries[at..at + 8].copy_from_slice(&last_usable.to_le_bytes());
    let entries_crc = crc32(entries);
    for at in [512, 1024] {
        let size = u32_at(&out, at + 12) as usize;
        out[at + 88..at + 92].copy_from_slice(&entries_crc.to_le_bytes());
        out[at + 16..at + 20].fill(0);
        let crc = crc32(&out[at..at + size]);
        out[at + 16..at + 20].copy_from_slice(&crc.to_le_bytes());
    }
    parse_sgdisk_backup(&out, official.sector_bytes)?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const HOUJI: &[u8] = BUILTIN[0].1;

    /// 小米 14 Pro 出厂布局（真机 sgdisk --print），与内置的 houji 新布局不同。
    pub(crate) const OLD_LAYOUT: &str = include_str!("../tests/fixtures/shennong-factory-sgdisk-print.txt");

    /// 改写 gpt_both 里的分区项并重算校验，模拟别的官方分区表。
    fn edit_gpt(edit: impl Fn(&mut [u8])) -> Vec<u8> {
        let mut data = HOUJI.to_vec();
        let backup = (8192..data.len()).step_by(4096).find(|at| data[*at..].starts_with(SIGNATURE)).unwrap();
        let count = u32_at(&data, 4096 + 80) as usize * 128;
        let mut entries = data[8192..8192 + count].to_vec();
        edit(&mut entries);
        data[8192..8192 + count].copy_from_slice(&entries);
        let crc = crc32(&entries);
        for at in [4096, backup] {
            data[at + 88..at + 92].copy_from_slice(&crc.to_le_bytes());
            data[at + 16..at + 20].fill(0);
            let header = crc32(&data[at..at + 92]);
            data[at + 16..at + 20].copy_from_slice(&header.to_le_bytes());
        }
        data
    }

    fn put_entry(entries: &mut [u8], number: usize, name: &str, first: u64, last: u64) {
        let at = (number - 1) * 128;
        let template: [u8; 32] = entries[32 * 128..32 * 128 + 32].try_into().unwrap();
        let e = &mut entries[at..at + 128];
        e.fill(0);
        e[..32].copy_from_slice(&template);
        e[32..40].copy_from_slice(&first.to_le_bytes());
        e[40..48].copy_from_slice(&last.to_le_bytes());
        for (i, c) in name.encode_utf16().enumerate() {
            e[56 + i * 2..58 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
    }

    /// 带 super_ext 的分区表：排在 super 和 userdata 之间，4 GiB。
    fn with_super_ext() -> Vec<u8> {
        edit_gpt(|e| {
            put_entry(e, 34, "super_ext", 3124736, 3124736 + (1 << 20) - 1);
            put_entry(e, 35, "userdata", 3124736 + (1 << 20), 3124736 + (1 << 20) - 1);
        })
    }

    pub(crate) fn sgdisk_backup(gpt_both: &[u8]) -> Vec<u8> {
        let backup = (8192..gpt_both.len()).step_by(4096).find(|at| gpt_both[*at..].starts_with(SIGNATURE)).unwrap();
        let mut file = gpt_both[..512].to_vec();
        file.extend_from_slice(&gpt_both[4096..4608]);
        file.extend_from_slice(&gpt_both[backup..backup + 512]);
        file.extend_from_slice(&gpt_both[8192..8192 + u32_at(gpt_both, 4096 + 80) as usize * 128]);
        file
    }

    #[test]
    fn super_ext_between_super_and_userdata_is_accepted() {
        let table = parse_gpt_both(&with_super_ext()).unwrap();
        assert_eq!(table.bytes_of("super_ext"), Some(4 << 30));
        // 其余分区一致、只是没有 super_ext 的手机：不算布局不同，可以直接写入
        let phone = parse_gpt_both(HOUJI).unwrap();
        assert_eq!(size_diff(&table, |n| phone.bytes_of(n)), (vec![], vec![]));
        assert_eq!(plan_layout(&phone.parts, &table).unwrap(), LayoutPlan::default());
        assert!(layout_diff(&phone.parts, &table.parts).is_empty());
        // 写入后 super_ext 也要核对
        let gib = 1u64 << 30;
        let now = |ext| TailSizes { sup: Some(11 * gib), ext, userdata: Some(485 * gib) };
        assert!(check_written(now(Some(4 * gib)), &table, Some(500 * gib)).is_ok());
        assert!(check_written(now(None), &table, Some(500 * gib)).is_err());
    }

    #[test]
    fn overlapping_partitions_are_rejected() {
        let bad = edit_gpt(|e| put_entry(e, 34, "super_ext", 3000000, 3124735));
        assert!(parse_gpt_both(&bad).is_err());
    }

    #[test]
    fn old_layout_upgrade_moves_devinfo() {
        let old = parse_sgdisk_print(OLD_LAYOUT);
        assert_eq!(old.len(), 33);
        let table = parse_gpt_both(HOUJI).unwrap();
        let plan = plan_layout(&old, &table).unwrap();
        let moved: Vec<_> = plan.moves.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(moved, ["devinfo", "vbmeta_system_a", "vbmeta_system_b", "opconfig", "mbnconfig", "rescue", "vm-bootsys_a", "vm-bootsys_b", "vm-persist"]);
        assert_eq!(plan.moves[0], Move { name: "devinfo".into(), from: 8192, to: 32768, sectors: 2 });
        // countrycode 原地拆成 a/b，内容不能清掉；secinfo 是新增的
        assert_eq!(plan.blank, vec![("secinfo".to_string(), 32, 32)]);
        // 目标范围互不重叠，且都在新 super 之前
        let mut ranges: Vec<_> = plan.moves.iter().map(|m| (m.to, m.to + m.sectors)).collect();
        ranges.sort_unstable();
        assert!(ranges.windows(2).all(|w| w[0].1 <= w[1].0) && ranges.last().unwrap().1 <= 241152);
        // 反过来（新布局的手机选了更旧的表）会丢 secinfo 等，拒绝
        let older = GptTable { sector_bytes: 4096, parts: old };
        assert!(plan_layout(&table.parts, &older).unwrap_err().to_string().contains("更旧"));
    }

    #[test]
    fn rebuilt_backup_fills_userdata_and_keeps_headers() {
        let mut phone = sgdisk_backup(HOUJI);
        let last = 128626682u64;
        for at in [512, 1024] {
            phone[at + 48..at + 56].copy_from_slice(&last.to_le_bytes());
            phone[at + 16..at + 20].fill(0);
            let crc = crc32(&phone[at..at + 92]);
            phone[at + 16..at + 20].copy_from_slice(&crc.to_le_bytes());
        }
        let out = rebuild_backup(&phone, &with_super_ext()).unwrap();
        assert_eq!(out.len(), phone.len());
        assert_eq!(out[512 + 56..512 + 72], phone[512 + 56..512 + 72], "磁盘 GUID 不变");
        let table = parse_sgdisk_backup(&out, 4096).unwrap();
        assert_eq!(table.find("userdata").unwrap().last, last);
        assert_eq!(table.bytes_of("super_ext"), Some(4 << 30));
        assert!(rebuild_backup(&phone[..1000], HOUJI).is_err());
    }

    #[test]
    fn wrong_file_from_the_same_set_falls_back_to_gpt_both0() {
        let dir = tempfile::tempdir().unwrap();
        let other = edit_gpt(|e| {
            put_entry(e, 1, "xbl_a", 6, 7);
            e[128..].fill(0);
        });
        let picked = dir.path().join("gpt_both1.bin");
        std::fs::write(&picked, &other).unwrap();
        let houji = vec!["houji".to_string()];
        let alone = inspect(&picked.display().to_string(), &houji);
        assert!(!alone.supported && alone.problems[0].contains("xbl_a"), "{:?}", alone.problems);
        std::fs::write(dir.path().join(GPT_BOTH), HOUJI).unwrap();
        std::fs::write(dir.path().join("gpt_main0.bin"), &HOUJI[..4096 * 6]).unwrap();
        for name in ["gpt_both1.bin", "gpt_main0.bin"] {
            let info = inspect(&dir.path().join(name).display().to_string(), &houji);
            assert!(info.supported && info.source.ends_with(GPT_BOTH) && info.warnings[0].contains(name), "{:?}", info);
        }
    }

    #[test]
    fn crc_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn parses_builtin_houji_table() {
        let table = parse_gpt_both(HOUJI).unwrap();
        assert_eq!(table.parts.len(), 34);
        let sup = table.find("super").unwrap();
        assert_eq!((sup.number, sup.first, sup.last), (33, 241152, 3124735));
        assert_eq!(table.bytes_of("super"), Some(11 << 30));
        // 官方表里的 userdata 是空的，由 Bootloader 撑满剩余空间
        assert_eq!(table.find("userdata").unwrap().sectors(), 0);
    }

    #[test]
    fn rejects_damaged_or_wrong_files() {
        let mut bad = HOUJI.to_vec();
        bad[4096 * 2 + 40] ^= 1;
        assert!(parse_gpt_both(&bad).is_err(), "分区项被改动");
        let mut bad = HOUJI.to_vec();
        bad[4096 + 48] ^= 1;
        assert!(parse_gpt_both(&bad).is_err(), "表头被改动");
        assert!(parse_gpt_both(&HOUJI[..4096 * 6]).unwrap_err().to_string().contains(GPT_BOTH), "只有主表");
        assert!(parse_gpt_both(&[0u8; 8192]).is_err());
        assert!(parse_gpt_both(b"").is_err());
    }

    #[test]
    fn layout_must_match_before_writing() {
        let table = parse_gpt_both(HOUJI).unwrap();
        let sizes = |t: &GptTable, name: &str| t.bytes_of(name);
        // 扩容只改 super / userdata，其余一致：允许
        assert_eq!(size_diff(&table, |n| if n == "super" { Some(16 << 30) } else { sizes(&table, n) }), (vec![], vec![]));
        // 旧布局的手机：没有 secinfo，countrycode 不分 a/b，mbnconfig 大小也不同
        let (wrong, missing) = size_diff(&table, |n| match n {
            "secinfo" | "countrycode_a" | "countrycode_b" => None,
            "metadata" => Some(1),
            _ => sizes(&table, n),
        });
        assert_eq!(wrong, vec!["metadata"]);
        assert_eq!(missing, vec!["secinfo", "countrycode_a", "countrycode_b"]);
    }

    #[test]
    fn sgdisk_print_rows_and_diff() {
        let old = parse_sgdisk_print(OLD_LAYOUT);
        assert_eq!((old[31].number, old[31].name.as_str(), old[31].last), (32, "super", 2260479));
        let mut expanded = old.clone();
        expanded[31].last = 4423167;
        expanded[32].first = 4423168;
        assert!(layout_diff(&old, &expanded).is_empty());
        let new = parse_gpt_both(HOUJI).unwrap();
        let diff = layout_diff(&old, &new.parts);
        assert!(diff.contains(&"devinfo".to_string()) && diff.contains(&"bk02".to_string()) && !diff.contains(&"switch".to_string()));
    }

    #[test]
    fn parses_sgdisk_backup_file() {
        // sgdisk --backup：保护 MBR、两个表头各占 512 字节，后面紧跟分区项
        let file = sgdisk_backup(HOUJI);
        assert_eq!(parse_sgdisk_backup(&file, 4096).unwrap().parts, parse_gpt_both(HOUJI).unwrap().parts);
    }

    #[test]
    fn written_sizes_are_verified() {
        let gib = 1u64 << 30;
        let table = parse_gpt_both(HOUJI).unwrap();
        let check = |sup: u64, data: u64| {
            check_written(TailSizes { sup: Some(sup * gib), ext: None, userdata: Some(data * gib) }, &table, Some(500 * gib))
        };
        assert!(check(11, 489).is_ok());
        assert!(check(16, 484).is_err());
        assert!(check(11, 0).is_err());
        assert!(check(11, 100).is_err());
    }

    #[test]
    fn inspects_files_dirs_and_zips() {
        let dir = tempfile::tempdir().unwrap();
        let images = dir.path().join("images");
        std::fs::create_dir(&images).unwrap();
        std::fs::write(images.join(GPT_BOTH), HOUJI).unwrap();
        std::fs::write(dir.path().join("misc.txt"), "device=houji_global\n").unwrap();
        let houji = vec!["houji".to_string()];
        let info = inspect(&dir.path().display().to_string(), &houji);
        assert!(info.supported, "{:?}", info.problems);
        assert_eq!(info.super_bytes, Some(11 << 30));
        assert!(!inspect(&dir.path().display().to_string(), &["shennong".to_string()]).supported);

        let zip_path = dir.path().join("houji_partition_new.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file(GPT_BOTH, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, HOUJI).unwrap();
        zip.finish().unwrap();
        let info = inspect(&zip_path.display().to_string(), &houji);
        assert!(info.supported && info.device.is_none() && info.warnings.len() == 1);
        assert!(!inspect(&dir.path().join("none.bin").display().to_string(), &houji).supported);
    }
}
