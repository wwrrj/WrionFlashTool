use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use anyhow::{anyhow, bail, Context, Result};

pub fn parse_ranges(text: &str) -> Result<Vec<(u64, u64)>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<u64> = trimmed
        .split(',')
        .map(|s| s.trim().parse::<u64>().map_err(|e| anyhow!("无效整数: {:?}: {}", s, e)))
        .collect::<Result<Vec<_>>>()?;

    if parts.is_empty() {
        return Ok(Vec::new());
    }

    let n = parts[0] as usize;
    let rest = &parts[1..];
    if n != rest.len() {
        if parts.len() % 2 == 0 {
            let mut pairs = Vec::new();
            for chunk in parts.chunks_exact(2) {
                pairs.push((chunk[0], chunk[1]));
            }
            return Ok(pairs);
        }
        bail!("range 数量不匹配：声明 {}，得到 {} 个数值：{:?}", n, rest.len(), text);
    }
    if rest.len() % 2 != 0 {
        bail!("range 数量为奇数：{:?}", text);
    }
    let mut pairs = Vec::new();
    for chunk in rest.chunks_exact(2) {
        pairs.push((chunk[0], chunk[1]));
    }
    Ok(pairs)
}

/// transfer.list 里与全量包相关的内容：镜像总块数，以及按出现顺序排列的 `new` 区间
/// （new.dat 依次存放这些区间的数据）。`erase` / `zero` 等命令不写数据，原始镜像里那部分是全零。
pub struct TransferList {
    pub total_blocks: u64,
    pub new_ranges: Vec<(u64, u64)>,
}

pub fn parse_transfer_list(transfer_list: &Path) -> Result<TransferList> {
    let tf = File::open(transfer_list)
        .with_context(|| format!("无法打开 transfer.list：{:?}", transfer_list))?;
    let lines: Vec<String> = BufReader::new(tf).lines().collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("读取 transfer.list 失败：{:?}", transfer_list))?;
    if lines.len() < 4 {
        bail!("transfer.list 过短：{:?}", transfer_list);
    }
    let version: u32 = lines[0].trim().parse()
        .map_err(|_| anyhow!("bad transfer.list version: {:?}", lines[0]))?;
    if !(1..=4).contains(&version) {
        bail!("unsupported transfer.list version {}", version);
    }
    let total_blocks: u64 = lines[1].trim().parse()
        .map_err(|_| anyhow!("bad total blocks: {:?}", lines[1]))?;
    let cmd_start = if version == 1 { 2 } else { 4 };
    let mut new_ranges = Vec::new();
    for raw in &lines[cmd_start..] {
        let mut parts = raw.trim().splitn(2, ' ');
        if parts.next() == Some("new") {
            for (start, end) in parse_ranges(parts.next().unwrap_or(""))? {
                if end < start {
                    bail!("bad range {}-{}", start, end);
                }
                new_ranges.push((start, end));
            }
        }
    }
    Ok(TransferList { total_blocks, new_ranges })
}

/// 不落地原始镜像：按 transfer.list 把 new.dat 当成一个“虚拟原始镜像”顺序读出。
/// 读到的字节与 [`sdat2img`] 写出的文件完全相同（长度可以比原镜像长，多出来的部分是零，
/// 相当于补零后的镜像）。new.dat 里各区间的位置是事先算好的，乱序的区间也能按块号顺序读出。
pub struct DatImageReader {
    dat: File,
    /// (起始字节, 结束字节, 在 new.dat 里的位置)，按起始字节排序、互不重叠
    segments: Vec<(u64, u64, u64)>,
    len: u64,
    pos: u64,
    /// new.dat 当前的读取位置，避免每次读都 seek
    dat_pos: u64,
    next: usize,
}

impl DatImageReader {
    /// `image_len` 至少是 transfer.list 声明的镜像大小；更长时多出的部分读出为零。
    pub fn open(list: &TransferList, new_data: &Path, block_size: u64, image_len: u64) -> Result<Self> {
        let dat = File::open(new_data).with_context(|| format!("无法打开 new.dat：{:?}", new_data))?;
        let dat_len = dat.metadata()?.len();
        let mut offset = 0u64;
        let mut segments = Vec::with_capacity(list.new_ranges.len());
        for &(start, end) in &list.new_ranges {
            if end > start {
                segments.push((start * block_size, end * block_size, offset));
                offset += (end - start) * block_size;
            }
        }
        if offset > dat_len {
            bail!("new.dat 数据意外截断：transfer.list 需要 {} 字节，文件只有 {} 字节", offset, dat_len);
        }
        segments.sort_by_key(|s| s.0);
        if segments.windows(2).any(|w| w[1].0 < w[0].1) {
            bail!("transfer.list 的 new 区间互相重叠，不能按顺序直接转换");
        }
        let image_bytes = list.total_blocks * block_size;
        if segments.last().is_some_and(|s| s.1 > image_bytes) {
            bail!("transfer.list 的 new 区间超出镜像总大小");
        }
        if image_len < image_bytes {
            bail!("目标长度 {} 小于镜像大小 {}", image_len, image_bytes);
        }
        Ok(Self { dat, segments, len: image_len, pos: 0, dat_pos: 0, next: 0 })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Read for DatImageReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        while self.next < self.segments.len() && self.segments[self.next].1 <= self.pos {
            self.next += 1;
        }
        let want = (buf.len() as u64).min(self.len - self.pos);
        let n = match self.segments.get(self.next) {
            Some(&(start, end, dat_at)) if start <= self.pos => {
                let n = want.min(end - self.pos) as usize;
                let at = dat_at + (self.pos - start);
                if at != self.dat_pos {
                    self.dat.seek(SeekFrom::Start(at))?;
                    self.dat_pos = at;
                }
                self.dat.read_exact(&mut buf[..n])?;
                self.dat_pos += n as u64;
                n
            }
            next => {
                // 区间之间（以及镜像末尾）没有数据：原始镜像里是零
                let gap_end = next.map_or(self.len, |s| s.0.min(self.len));
                let n = want.min(gap_end - self.pos) as usize;
                buf[..n].fill(0);
                n
            }
        };
        self.pos += n as u64;
        Ok(n)
    }
}

pub fn sdat2img<F>(
    transfer_list: &Path,
    new_data: &Path,
    output_img: &Path,
    block_size: u64,
    mut progress: F,
) -> Result<u64>
where
    F: FnMut(u64, u64),
{
    let list = parse_transfer_list(transfer_list)?;
    let total_blocks = list.total_blocks;

    if let Some(parent) = output_img.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let out_size = total_blocks * block_size;
    let mut out_fh = File::create(output_img)
        .with_context(|| format!("无法创建输出镜像：{:?}", output_img))?;
    let mut dat_fh = File::open(new_data)
        .with_context(|| format!("无法打开 new.dat：{:?}", new_data))?;

    if out_size > 0 {
        out_fh.seek(SeekFrom::Start(out_size - 1))?;
        out_fh.write_all(&[0])?;
        out_fh.seek(SeekFrom::Start(0))?;
    }

    let dat_total = dat_fh.metadata()?.len().max(1);
    let mut dat_pos = 0u64;
    let mut last_report_pct: i32 = -1;

    progress(0, dat_total);

    let mut buf = vec![0u8; 1024 * 1024]; // 1MB buffer

    for (start, end) in list.new_ranges {
        let mut remaining_bytes = (end - start) * block_size;
        out_fh.seek(SeekFrom::Start(start * block_size))?;
        while remaining_bytes > 0 {
            let to_read = (remaining_bytes as usize).min(buf.len());
            dat_fh.read_exact(&mut buf[..to_read])
                .with_context(|| format!("new.dat 数据意外截断，预期读取 {} 字节", to_read))?;
            out_fh.write_all(&buf[..to_read])?;
            dat_pos += to_read as u64;
            remaining_bytes -= to_read as u64;

            let pct = ((dat_pos * 100) / dat_total).min(100) as i32;
            if pct != last_report_pct || dat_pos >= dat_total {
                last_report_pct = pct;
                progress(dat_pos, dat_total);
            }
        }
    }

    progress(dat_total, dat_total);
    Ok(out_size)
}
