//! 编译进程序的工具（platform-tools、Root 修补工具、sgdisk、USB 驱动）。
//!
//! 由 build.rs 按组用 brotli 压缩，文件清单也在那里；只有需要释放时才解压。

use std::io::Read;

use anyhow::{ensure, Context, Result};

/// 一组压缩在一起的文件。
pub struct Archive {
    /// (相对路径, 解压后的大小)，与压缩数据中的先后顺序一致。
    pub files: &'static [(&'static str, usize)],
    packed: &'static [u8],
}

impl Archive {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// 解压后的总大小。
    pub fn total_size(&self) -> usize {
        self.files.iter().map(|(_, size)| size).sum()
    }

    /// 解压全部文件，顺序与 `files` 一致。
    pub fn unpack(&self) -> Result<Vec<(&'static str, Vec<u8>)>> {
        let mut raw = Vec::with_capacity(self.total_size());
        brotli_decompressor::Decompressor::new(self.packed, 64 * 1024)
            .read_to_end(&mut raw)
            .context("内置工具解压失败，程序文件可能已损坏，请重新下载")?;
        ensure!(raw.len() == self.total_size(), "内置工具不完整，程序文件可能已损坏，请重新下载");
        let mut rest = raw.as_slice();
        Ok(self
            .files
            .iter()
            .map(|(name, size)| {
                let (data, tail) = rest.split_at(*size);
                rest = tail;
                (*name, data.to_vec())
            })
            .collect())
    }
}

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
