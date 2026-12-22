//! 解析 GPT 分区表：官方线刷包里的 `gpt_both0.bin`、`sgdisk --backup` 的备份，以及 `sgdisk --print` 的输出。

use anyhow::{anyhow, bail, Result};
use regex::Regex;

pub const GPT_BOTH: &str = "gpt_both0.bin";
const SIGNATURE: &[u8] = b"EFI PART";
/// 磁盘尾部、恢复时会重新划分的分区。新版官方分区表多了 super_ext，旧布局的手机上没有它。
const TAIL: [&str; 3] = ["super", "super_ext", "userdata"];
/// 是否属于会重新划分的尾部。super_ext 只有排在 super 之后才算。
fn is_tail(part: &GptPart, super_first: u64) -> bool {
    TAIL.contains(&part.name.as_str()) && part.first >= super_first
}

fn super_first(parts: &[GptPart]) -> u64 {
    parts.iter().find(|p| p.name == "super").map_or(u64::MAX, |p| p.first)
}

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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const HOUJI: &[u8] = include_bytes!("../resources/gpt/houji/gpt_both0.bin");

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
        // 其余分区一致、只是没有 super_ext 的手机：不算布局不同
        let phone = parse_gpt_both(HOUJI).unwrap();
        assert!(layout_diff(&phone.parts, &table.parts).is_empty());
    }

    #[test]
    fn overlapping_partitions_are_rejected() {
        let bad = edit_gpt(|e| put_entry(e, 34, "super_ext", 3000000, 3124735));
        assert!(parse_gpt_both(&bad).is_err());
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
}
