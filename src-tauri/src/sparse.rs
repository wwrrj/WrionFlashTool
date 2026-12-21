use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use anyhow::{anyhow, bail, Context, Result};
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};

pub const SPARSE_MAGIC: u32 = 0xED26FF3A;
pub const CHUNK_RAW: u16 = 0xCAC1;
pub const CHUNK_FILL: u16 = 0xCAC2;
pub const CHUNK_DONT_CARE: u16 = 0xCAC3;
pub const CHUNK_CRC32: u16 = 0xCAC4;
const LP_GEOMETRY_MAGIC: &[u8] = b"gDla";
const LP_METADATA_MAGIC: &[u8] = b"0PLA";
const LP_GEOMETRY_SIZE: usize = 4096;

pub fn is_android_sparse(path: &Path) -> bool {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut buf = [0u8; 4];
    if file.read_exact(&mut buf).is_err() {
        return false;
    }
    u32::from_le_bytes(buf) == SPARSE_MAGIC
}

pub fn extract_sparse_prefix(sparse_path: &Path, out_path: &Path, max_bytes: usize) -> Result<usize> {
    let mut fh = File::open(sparse_path)
        .with_context(|| format!("无法打开 sparse 文件：{:?}", sparse_path))?;

    let magic = fh.read_u32::<LittleEndian>()?;
    if magic != SPARSE_MAGIC {
        bail!("not an Android sparse image: {:?}", sparse_path);
    }
    let _major = fh.read_u16::<LittleEndian>()?;
    let _minor = fh.read_u16::<LittleEndian>()?;
    let file_hdr_sz = fh.read_u16::<LittleEndian>()? as usize;
    let chunk_hdr_sz = fh.read_u16::<LittleEndian>()? as usize;
    let blk_sz = fh.read_u32::<LittleEndian>()? as usize;
    let _total_blks = fh.read_u32::<LittleEndian>()?;
    let total_chunks = fh.read_u32::<LittleEndian>()? as usize;
    let _crc = fh.read_u32::<LittleEndian>()?;

    if file_hdr_sz > 28 {
        let mut skip = vec![0u8; file_hdr_sz - 28];
        fh.read_exact(&mut skip)?;
    }

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = File::create(out_path)?;
    let mut written = 0usize;

    for _ in 0..total_chunks {
        if written >= max_bytes {
            break;
        }
        let chunk_type = fh.read_u16::<LittleEndian>()?;
        let _reserved = fh.read_u16::<LittleEndian>()?;
        let chunk_sz = fh.read_u32::<LittleEndian>()? as usize;
        let total_sz = fh.read_u32::<LittleEndian>()? as usize;

        if chunk_hdr_sz > 12 {
            let mut skip = vec![0u8; chunk_hdr_sz - 12];
            fh.read_exact(&mut skip)?;
        }

        let data_size = total_sz.saturating_sub(chunk_hdr_sz);
        let unsparsed_chunk = chunk_sz * blk_sz;
        let need = unsparsed_chunk.min(max_bytes - written);

        match chunk_type {
            CHUNK_RAW => {
                let mut payload = vec![0u8; data_size];
                fh.read_exact(&mut payload)?;
                out.write_all(&payload[..need])?;
                written += need;
            }
            CHUNK_FILL => {
                let mut fill = [0u8; 4];
                fh.read_exact(&mut fill)?;
                if data_size > 4 {
                    let mut rest = vec![0u8; data_size - 4];
                    fh.read_exact(&mut rest)?;
                }
                let mut chunk_buf = Vec::with_capacity(need);
                for i in 0..need {
                    chunk_buf.push(fill[i % 4]);
                }
                out.write_all(&chunk_buf)?;
                written += need;
            }
            CHUNK_DONT_CARE => {
                if data_size > 0 {
                    let mut skip = vec![0u8; data_size];
                    fh.read_exact(&mut skip)?;
                }
                let zeros = vec![0u8; need];
                out.write_all(&zeros)?;
                written += need;
            }
            CHUNK_CRC32 => {
                let mut skip = vec![0u8; data_size];
                fh.read_exact(&mut skip)?;
            }
            _ => {
                bail!("unknown sparse chunk type 0x{:x}", chunk_type);
            }
        }
    }

    Ok(written)
}

fn magic_at(data: &[u8], offset: usize, magic: &[u8]) -> bool {
    data.get(offset..offset.saturating_add(magic.len())) == Some(magic)
}

fn normalize_wipe_super_payload(data: &[u8]) -> Result<Vec<u8>> {
    let min_len = LP_GEOMETRY_SIZE * 3 + LP_METADATA_MAGIC.len();
    if data.len() < min_len {
        bail!("空 super 元数据过短，无法重组 wipe-super 镜像");
    }

    // A host wipe-super image starts with primary geometry, backup geometry,
    // then the metadata header. A DAT restored from a physical super image
    // has an additional 4 KiB reserved region before those structures.
    if magic_at(data, 0, LP_GEOMETRY_MAGIC)
        && magic_at(data, LP_GEOMETRY_SIZE, LP_GEOMETRY_MAGIC)
        && magic_at(data, LP_GEOMETRY_SIZE * 2, LP_METADATA_MAGIC)
    {
        return Ok(data.to_vec());
    }

    if magic_at(data, LP_GEOMETRY_SIZE, LP_GEOMETRY_MAGIC)
        && magic_at(data, LP_GEOMETRY_SIZE * 2, LP_GEOMETRY_MAGIC)
        && magic_at(data, LP_GEOMETRY_SIZE * 3, LP_METADATA_MAGIC)
    {
        let geometry = &data[LP_GEOMETRY_SIZE..LP_GEOMETRY_SIZE * 2];
        let mut rebuilt = Vec::with_capacity(data.len() - LP_GEOMETRY_SIZE);
        rebuilt.extend_from_slice(geometry);
        rebuilt.extend_from_slice(geometry);
        rebuilt.extend_from_slice(&data[LP_GEOMETRY_SIZE * 3..]);
        return Ok(rebuilt);
    }

    bail!("空 super 元数据中未找到有效的 LP geometry/metadata 布局")
}

pub fn build_wipe_super_image(source: &Path, out_path: &Path, max_bytes: usize) -> Result<PathBuf> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let prefix = out_path.with_extension("prefix.bin");
    if is_android_sparse(source) {
        extract_sparse_prefix(source, &prefix, max_bytes)?;
    } else {
        let mut src_fh = File::open(source)
            .with_context(|| format!("无法打开源 super 文件：{:?}", source))?;
        let mut buf = vec![0u8; max_bytes];
        let n = src_fh.read(&mut buf)?;
        let mut p_fh = File::create(&prefix)?;
        p_fh.write_all(&buf[..n])?;
    }

    let data = std::fs::read(&prefix)?;
    let rebuilt = normalize_wipe_super_payload(&data)
        .map_err(|error| anyhow!("无法规范化 {:?} 的 wipe-super 元数据：{}", source, error))?;

    std::fs::write(out_path, &rebuilt)?;
    let _ = std::fs::remove_file(&prefix);

    Ok(out_path.to_path_buf())
}

/// Build a physical-super sparse image from the metadata prefix of a raw
/// super image. The remaining blocks are DONT_CARE, so a 16 GiB super image
/// does not need to be materialized on the host disk.
pub fn build_android_sparse_from_raw(
    raw_path: &Path,
    total_bytes: u64,
    out_path: &Path,
    max_prefix_bytes: usize,
) -> Result<PathBuf> {
    const BLOCK_SIZE: u64 = 4096;
    if total_bytes == 0 || total_bytes % BLOCK_SIZE != 0 {
        bail!("空 super 逻辑大小必须是 4096 的整数倍：{}", total_bytes);
    }

    let prefix_limit = (total_bytes as usize).min(max_prefix_bytes);
    let raw = File::open(raw_path)
        .with_context(|| format!("无法打开 raw super：{:?}", raw_path))?;
    let mut prefix = Vec::with_capacity(prefix_limit);
    raw.take(prefix_limit as u64).read_to_end(&mut prefix)?;
    if prefix.is_empty() {
        bail!("raw super 元数据为空：{:?}", raw_path);
    }

    let padded_prefix_bytes = ((prefix.len() as u64 + BLOCK_SIZE - 1) / BLOCK_SIZE) * BLOCK_SIZE;
    let total_blocks = total_bytes / BLOCK_SIZE;
    let raw_blocks = (padded_prefix_bytes / BLOCK_SIZE).min(total_blocks);
    prefix.resize((raw_blocks * BLOCK_SIZE) as usize, 0);
    let rest_blocks = total_blocks - raw_blocks;

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = File::create(out_path)
        .with_context(|| format!("无法创建 sparse super：{:?}", out_path))?;
    out.write_u32::<LittleEndian>(SPARSE_MAGIC)?;
    out.write_u16::<LittleEndian>(1)?;
    out.write_u16::<LittleEndian>(0)?;
    out.write_u16::<LittleEndian>(28)?;
    out.write_u16::<LittleEndian>(12)?;
    out.write_u32::<LittleEndian>(BLOCK_SIZE as u32)?;
    out.write_u32::<LittleEndian>(total_blocks as u32)?;
    out.write_u32::<LittleEndian>(if rest_blocks > 0 { 2 } else { 1 })?;
    out.write_u32::<LittleEndian>(0)?;

    out.write_u16::<LittleEndian>(CHUNK_RAW)?;
    out.write_u16::<LittleEndian>(0)?;
    out.write_u32::<LittleEndian>(raw_blocks as u32)?;
    out.write_u32::<LittleEndian>((12 + prefix.len()) as u32)?;
    out.write_all(&prefix)?;

    if rest_blocks > 0 {
        out.write_u16::<LittleEndian>(CHUNK_DONT_CARE)?;
        out.write_u16::<LittleEndian>(0)?;
        out.write_u32::<LittleEndian>(rest_blocks as u32)?;
        out.write_u32::<LittleEndian>(12)?;
    }
    Ok(out_path.to_path_buf())
}

/// 像 fastboot 一样把 sparse 镜像从头到尾读一遍：核对文件头和每个 chunk，并真正读出全部数据。
///
/// 刷入前用它确认电脑能完整读出这个文件。读不出来时错误里带出出错的字节位置，
/// 这样能区分"电脑读文件出错"（硬盘坏道、杀毒软件或网盘客户端占用文件）和手机端的问题。
/// `progress(已读字节, 文件总字节)`；返回镜像展开后的块数。
pub fn verify_sparse_image(path: &Path, mut progress: impl FnMut(u64, u64)) -> Result<u64> {
    use std::io::BufReader;

    let file = File::open(path).with_context(|| format!("无法打开 sparse 镜像：{:?}", path))?;
    let file_len = file.metadata()?.len();
    let mut reader = BufReader::with_capacity(4 * 1024 * 1024, file);
    let mut offset = 0u64;
    let read_at = |reader: &mut BufReader<File>, buf: &mut [u8], offset: &mut u64| -> Result<()> {
        reader
            .read_exact(buf)
            .map_err(|e| anyhow!("在第 {} 字节处读取 {:?} 失败：{}", *offset, path.file_name().unwrap_or_default(), e))?;
        *offset += buf.len() as u64;
        Ok(())
    };

    let mut header = [0u8; 28];
    read_at(&mut reader, &mut header, &mut offset)?;
    let mut h = &header[..];
    let magic = h.read_u32::<LittleEndian>()?;
    let major = h.read_u16::<LittleEndian>()?;
    let _minor = h.read_u16::<LittleEndian>()?;
    let file_hdr_sz = h.read_u16::<LittleEndian>()? as usize;
    let chunk_hdr_sz = h.read_u16::<LittleEndian>()? as usize;
    let blk_sz = h.read_u32::<LittleEndian>()? as u64;
    let total_blks = h.read_u32::<LittleEndian>()? as u64;
    let total_chunks = h.read_u32::<LittleEndian>()?;
    if magic != SPARSE_MAGIC {
        bail!("{:?} 不是 sparse 镜像", path.file_name().unwrap_or_default());
    }
    if major != 1 || file_hdr_sz < 28 || chunk_hdr_sz < 12 || blk_sz == 0 || blk_sz % 4 != 0 {
        bail!("sparse 文件头无效（版本 {}，头 {}/{}，块大小 {}）", major, file_hdr_sz, chunk_hdr_sz, blk_sz);
    }
    let mut skip = vec![0u8; file_hdr_sz - 28];
    read_at(&mut reader, &mut skip, &mut offset)?;

    let mut chunk_header = vec![0u8; chunk_hdr_sz];
    let mut buf = vec![0u8; 1024 * 1024];
    let mut blocks = 0u64;
    let mut last_report = 0u64;
    progress(0, file_len);
    for index in 0..total_chunks {
        let chunk_at = offset;
        read_at(&mut reader, &mut chunk_header, &mut offset)?;
        let mut c = &chunk_header[..];
        let chunk_type = c.read_u16::<LittleEndian>()?;
        let _reserved = c.read_u16::<LittleEndian>()?;
        let chunk_blocks = c.read_u32::<LittleEndian>()? as u64;
        let total_sz = c.read_u32::<LittleEndian>()? as u64;
        if total_sz < chunk_hdr_sz as u64 {
            bail!("sparse 第 {} 个 chunk（第 {} 字节处）大小无效", index + 1, chunk_at);
        }
        let data = total_sz - chunk_hdr_sz as u64;
        let expected = match chunk_type {
            CHUNK_RAW => chunk_blocks * blk_sz,
            CHUNK_FILL | CHUNK_CRC32 => 4,
            CHUNK_DONT_CARE => 0,
            other => bail!("sparse 第 {} 个 chunk（第 {} 字节处）类型无效：{:#06x}", index + 1, chunk_at, other),
        };
        if data != expected {
            bail!("sparse 第 {} 个 chunk（第 {} 字节处）数据长度 {} 与声明的 {} 不符", index + 1, chunk_at, data, expected);
        }
        let mut left = data;
        while left > 0 {
            let n = left.min(buf.len() as u64) as usize;
            read_at(&mut reader, &mut buf[..n], &mut offset)?;
            left -= n as u64;
            if offset - last_report >= 64 * 1024 * 1024 {
                last_report = offset;
                progress(offset, file_len);
            }
        }
        if chunk_type != CHUNK_CRC32 {
            blocks += chunk_blocks;
        }
    }
    if blocks != total_blks {
        bail!("sparse 各 chunk 合计 {} 块，与文件头声明的 {} 块不符", blocks, total_blks);
    }
    if offset != file_len {
        bail!("sparse 镜像读到第 {} 字节就结束了，但文件有 {} 字节", offset, file_len);
    }
    progress(file_len, file_len);
    Ok(blocks)
}

/// 把 raw 镜像转换成 Android sparse 镜像，效果与 platform-tools 的 img2simg 相同：
/// 内容相同的 4 字节重复块（包括全零块）写成 FILL，其他写成 RAW。
/// 不依赖外部程序，macOS / Linux 上用它代替刷机包里 Windows 版的 img2simg.exe。
///
/// `progress(已处理字节, 总字节)`；返回 sparse 文件大小。
pub fn raw_to_sparse(raw_path: &Path, out_path: &Path, mut progress: impl FnMut(u64, u64)) -> Result<u64> {
    let raw = File::open(raw_path).with_context(|| format!("无法打开 raw 镜像：{:?}", raw_path))?;
    let raw_len = raw.metadata()?.len();
    write_sparse(raw, raw_len, out_path, |done, total| {
        progress(done, total);
        Ok(())
    })
}

/// 把任意顺序读出的原始镜像内容（共 `raw_len` 字节）写成 sparse 镜像，规则同 [`raw_to_sparse`]。
/// `progress` 返回错误时中止（用于取消后台转换）。返回 sparse 文件大小。
pub fn write_sparse(
    raw: impl Read,
    raw_len: u64,
    out_path: &Path,
    mut progress: impl FnMut(u64, u64) -> Result<()>,
) -> Result<u64> {
    use std::io::{BufReader, BufWriter, Seek, SeekFrom};
    const BLOCK: usize = 4096;
    /// 单个 RAW chunk 最多这么多块（64 MiB），和 libsparse 的习惯相近
    const MAX_RAW_BLOCKS: u32 = 16 * 1024;

    let total_blocks = raw_len.div_ceil(BLOCK as u64);
    let total_blocks_u32 = u32::try_from(total_blocks).map_err(|_| anyhow!("镜像过大，无法转换为 sparse：{} 字节", raw_len))?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = BufWriter::with_capacity(
        4 * 1024 * 1024,
        File::create(out_path).with_context(|| format!("无法创建 sparse 镜像：{:?}", out_path))?,
    );

    let write_header = |out: &mut BufWriter<File>, chunks: u32| -> Result<()> {
        out.write_u32::<LittleEndian>(SPARSE_MAGIC)?;
        out.write_u16::<LittleEndian>(1)?;
        out.write_u16::<LittleEndian>(0)?;
        out.write_u16::<LittleEndian>(28)?;
        out.write_u16::<LittleEndian>(12)?;
        out.write_u32::<LittleEndian>(BLOCK as u32)?;
        out.write_u32::<LittleEndian>(total_blocks_u32)?;
        out.write_u32::<LittleEndian>(chunks)?;
        out.write_u32::<LittleEndian>(0)?;
        Ok(())
    };
    // chunk 数要写完才知道，先占位，最后回头改
    write_header(&mut out, 0)?;

    /// 正在累积的 chunk
    enum Pending {
        None,
        Fill { value: [u8; 4], blocks: u32 },
        Raw { data: Vec<u8>, blocks: u32 },
    }
    let mut chunks = 0u32;
    let flush = |out: &mut BufWriter<File>, pending: &mut Pending, chunks: &mut u32| -> Result<()> {
        match std::mem::replace(pending, Pending::None) {
            Pending::None => return Ok(()),
            Pending::Fill { value, blocks } => {
                out.write_u16::<LittleEndian>(CHUNK_FILL)?;
                out.write_u16::<LittleEndian>(0)?;
                out.write_u32::<LittleEndian>(blocks)?;
                out.write_u32::<LittleEndian>(16)?;
                out.write_all(&value)?;
            }
            Pending::Raw { data, blocks } => {
                out.write_u16::<LittleEndian>(CHUNK_RAW)?;
                out.write_u16::<LittleEndian>(0)?;
                out.write_u32::<LittleEndian>(blocks)?;
                out.write_u32::<LittleEndian>(12 + data.len() as u32)?;
                out.write_all(&data)?;
            }
        }
        *chunks += 1;
        Ok(())
    };

    let mut reader = BufReader::with_capacity(4 * 1024 * 1024, raw);
    let mut pending = Pending::None;
    let mut block = [0u8; BLOCK];
    let mut done = 0u64;
    let mut last_report = 0u64;
    progress(0, raw_len)?;
    for _ in 0..total_blocks {
        // 最后一块不足 4096 字节时补零（调用方通常已按 4096 对齐）
        let mut filled = 0;
        while filled < BLOCK {
            let n = reader.read(&mut block[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        block[filled..].fill(0);
        done += filled as u64;

        let value = [block[0], block[1], block[2], block[3]];
        let uniform = block.chunks_exact(4).all(|w| w == value);
        pending = match (pending, uniform) {
            (Pending::Fill { value: v, blocks }, true) if v == value => Pending::Fill { value: v, blocks: blocks + 1 },
            (Pending::Raw { mut data, blocks }, false) if blocks < MAX_RAW_BLOCKS => {
                data.extend_from_slice(&block);
                Pending::Raw { data, blocks: blocks + 1 }
            }
            (mut previous, _) => {
                flush(&mut out, &mut previous, &mut chunks)?;
                if uniform {
                    Pending::Fill { value, blocks: 1 }
                } else {
                    Pending::Raw { data: block.to_vec(), blocks: 1 }
                }
            }
        };
        if done - last_report >= 32 * 1024 * 1024 {
            last_report = done;
            progress(done, raw_len)?;
        }
    }
    flush(&mut out, &mut pending, &mut chunks)?;
    out.seek(SeekFrom::Start(0))?;
    write_header(&mut out, chunks)?;
    out.flush()?;
    progress(raw_len, raw_len)?;
    Ok(std::fs::metadata(out_path)?.len())
}
