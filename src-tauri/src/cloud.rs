//! 云端刷机方案：给已经发出去的刷机包补文件、换刷机方案，不必重新打包。
//!
//! 网站上的 `flash-profiles/index.json` 列出条目，每条用刷机包原始 `flash_profile.toml`
//! 的 SHA-256 精确匹配一个包；`index.sig` 是 Ed25519 签名（base64），公钥编译进程序，
//! 网站被篡改也下发不了内容。条目可以：
//! - `files`：补齐/替换包内 `images/` 下的文件（例如漏打的空 super 布局）；
//! - `profile`：下发新的刷机方案，保存为 `flash_profile.cloud.toml`，原文件不动。
//!
//! 应用结果记在 `flash_profile.cloud.json`。加载时只有回执里的原始方案哈希与当前
//! `flash_profile.toml` 一致、云端方案哈希也一致，才使用云端方案；离线时沿用已下载的结果。

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::DEFAULT_PROFILE_REL;

pub const INDEX_URL: &str = "https://flash.wwrrj.cn/flash-profiles/index.json";
pub const SIG_URL: &str = "https://flash.wwrrj.cn/flash-profiles/index.sig";
/// 只接受这个前缀下的下载地址，避免签名清单之外的主机也能出现在刷机流程里。
pub const URL_PREFIX: &str = "https://flash.wwrrj.cn/flash-profiles/";
pub const CLOUD_PROFILE_REL: &str = "META-INF/com/android/flash_profile.cloud.toml";
pub const RECEIPT_REL: &str = "META-INF/com/android/flash_profile.cloud.json";

const PUBLIC_KEY_B64: &str = include_str!("../keys/flash-profile.pub");
const MAX_INDEX: u64 = 256 * 1024;
const MAX_PROFILE: u64 = 256 * 1024;
const MAX_FILE: u64 = 4 << 30;

#[derive(Debug, Clone, Deserialize)]
pub struct Index {
    pub schema: u32,
    #[serde(default)]
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub id: String,
    /// 刷机包里原始 flash_profile.toml 的 SHA-256（小写十六进制）。
    pub match_profile_sha256: String,
    pub title: String,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub profile: Option<Remote>,
    #[serde(default)]
    pub files: Vec<RemoteFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Remote {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteFile {
    /// 相对刷机包根目录，只能在 images/ 下，例如 images/super_empty_16g.img。
    pub path: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// 给界面看的应用结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudApplied {
    pub id: String,
    pub title: String,
    pub notes: Vec<String>,
    pub profile_replaced: bool,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Receipt {
    id: String,
    title: String,
    notes: Vec<String>,
    base_profile_sha256: String,
    profile_sha256: Option<String>,
    files: Vec<(String, String)>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("无法读取 {:?}", path))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn verifying_key() -> Result<VerifyingKey> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(PUBLIC_KEY_B64.trim())
        .context("内置公钥格式错误")?;
    let raw: [u8; 32] = raw.try_into().map_err(|_| anyhow!("内置公钥长度错误"))?;
    VerifyingKey::from_bytes(&raw).context("内置公钥无效")
}

/// 验签并解析清单。签名覆盖 index.json 的原始字节。
pub fn verify_index(index: &[u8], signature_b64: &str) -> Result<Index> {
    let sig = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .context("云端方案签名格式错误")?;
    let sig = Signature::from_slice(&sig).context("云端方案签名长度错误")?;
    verifying_key()?
        .verify(index, &sig)
        .map_err(|_| anyhow!("云端方案签名校验失败"))?;
    let parsed: Index = serde_json::from_slice(index).context("云端方案清单格式错误")?;
    ensure!(parsed.schema == 1, "不支持的云端方案版本：{}", parsed.schema);
    Ok(parsed)
}

/// 下发文件只能写到 images/ 下，路径分段只允许常见文件名字符。
fn validate_file_path(path: &str) -> Result<()> {
    let segments: Vec<&str> = path.split('/').collect();
    ensure!(
        segments.len() >= 2 && segments[0] == "images",
        "云端文件只能放在 images/ 下：{path:?}"
    );
    for seg in &segments {
        ensure!(
            !seg.is_empty()
                && *seg != "."
                && *seg != ".."
                && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "云端文件路径不合法：{path:?}"
        );
    }
    Ok(())
}

fn validate_entry(entry: &Entry) -> Result<()> {
    ensure!(
        !entry.id.is_empty()
            && entry.id.len() <= 64
            && entry.id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "云端方案 id 不合法：{:?}",
        entry.id
    );
    ensure!(is_sha256(&entry.match_profile_sha256), "云端方案 {} 的匹配哈希不合法", entry.id);
    ensure!(entry.profile.is_some() || !entry.files.is_empty(), "云端方案 {} 没有内容", entry.id);
    let check_remote = |url: &str, size: u64, sha: &str, max: u64| -> Result<()> {
        ensure!(url.starts_with(URL_PREFIX), "云端方案 {} 的下载地址不在允许范围：{url}", entry.id);
        ensure!(size > 0 && size <= max, "云端方案 {} 的文件大小不合法", entry.id);
        ensure!(is_sha256(sha), "云端方案 {} 的文件哈希不合法", entry.id);
        Ok(())
    };
    if let Some(p) = &entry.profile {
        check_remote(&p.url, p.size, &p.sha256, MAX_PROFILE)?;
    }
    let mut seen = HashSet::new();
    for f in &entry.files {
        validate_file_path(&f.path)?;
        ensure!(seen.insert(f.path.to_lowercase()), "云端方案 {} 重复列出 {}", entry.id, f.path);
        check_remote(&f.url, f.size, &f.sha256, MAX_FILE)?;
    }
    Ok(())
}

/// 下载器：把 url 的内容写进 out，返回写入字节数。测试里替换成本地读取。
pub trait Fetcher {
    fn fetch(&self, url: &str, max: u64, out: &mut dyn Write) -> Result<u64>;
}

pub struct HttpFetcher {
    agent: ureq::Agent,
}

impl HttpFetcher {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(30))
            .user_agent(&format!("WrionFlashTool/{}", crate::update::CURRENT_VERSION))
            .build();
        Self { agent }
    }
}

impl Default for HttpFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, url: &str, max: u64, out: &mut dyn Write) -> Result<u64> {
        let response = self.agent.get(url).call().with_context(|| format!("下载失败：{url}"))?;
        let mut reader = response.into_reader().take(max + 1);
        let n = std::io::copy(&mut reader, out)?;
        ensure!(n <= max, "下载内容超过上限：{url}");
        Ok(n)
    }
}

fn fetch_bytes(fetcher: &dyn Fetcher, url: &str, max: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    fetcher.fetch(url, max, &mut buf)?;
    Ok(buf)
}

/// 下载到同目录临时文件，核对大小和哈希后再改名覆盖。
fn download_verified(fetcher: &dyn Fetcher, url: &str, size: u64, sha: &str, dest: &Path) -> Result<()> {
    if dest.is_file() && fs::metadata(dest)?.len() == size && sha256_file(dest)? == sha {
        return Ok(());
    }
    let parent = dest.parent().ok_or_else(|| anyhow!("目标路径无效：{:?}", dest))?;
    fs::create_dir_all(parent)?;
    let tmp = dest.with_extension("cloud-part");
    let result = (|| -> Result<()> {
        struct HashWriter<'a> {
            file: &'a mut File,
            hasher: Sha256,
        }
        impl Write for HashWriter<'_> {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let n = self.file.write(buf)?;
                self.hasher.update(&buf[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.file.flush()
            }
        }
        let mut file = File::create(&tmp)?;
        let mut writer = HashWriter { file: &mut file, hasher: Sha256::new() };
        let n = fetcher.fetch(url, size, &mut writer)?;
        let digest = hex(&writer.hasher.finalize());
        ensure!(n == size, "{url} 大小不符：预期 {size}，实际 {n}");
        ensure!(digest == sha, "{url} 哈希不符");
        file.sync_all()?;
        drop(file);
        if dest.exists() {
            fs::remove_file(dest)?;
        }
        fs::rename(&tmp, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn base_profile(root: &Path) -> PathBuf {
    root.join(DEFAULT_PROFILE_REL)
}

/// 下载并应用一条已验签的条目。云端方案先在临时位置完整解析一遍，通过后才落盘。
pub fn apply_entry(root: &Path, entry: &Entry, base_sha: &str, fetcher: &dyn Fetcher) -> Result<CloudApplied> {
    validate_entry(entry)?;
    ensure!(entry.match_profile_sha256 == base_sha, "云端方案与刷机包不匹配");
    for f in &entry.files {
        download_verified(fetcher, &f.url, f.size, &f.sha256, &root.join(&f.path))
            .with_context(|| format!("云端方案 {} 补充 {} 失败", entry.id, f.path))?;
    }
    let mut profile_sha = None;
    let cloud_path = root.join(CLOUD_PROFILE_REL);
    if let Some(p) = &entry.profile {
        let staging = root.join("META-INF/com/android/flash_profile.cloud.toml.new");
        download_verified(fetcher, &p.url, p.size, &p.sha256, &staging)?;
        if let Err(err) = crate::config::load_profile(root, &staging) {
            let _ = fs::remove_file(&staging);
            return Err(err.context(format!("云端方案 {} 的刷机配置无效", entry.id)));
        }
        if cloud_path.exists() {
            fs::remove_file(&cloud_path)?;
        }
        fs::rename(&staging, &cloud_path)?;
        profile_sha = Some(p.sha256.clone());
    } else if cloud_path.exists() {
        // 新条目不再替换方案时，旧的云端方案必须失效。
        fs::remove_file(&cloud_path)?;
    }
    let receipt = Receipt {
        id: entry.id.clone(),
        title: entry.title.clone(),
        notes: entry.notes.clone(),
        base_profile_sha256: base_sha.to_string(),
        profile_sha256: profile_sha,
        files: entry.files.iter().map(|f| (f.path.clone(), f.sha256.clone())).collect(),
    };
    let receipt_path = root.join(RECEIPT_REL);
    let tmp = receipt_path.with_extension("json.new");
    fs::write(&tmp, serde_json::to_vec_pretty(&receipt)?)?;
    if receipt_path.exists() {
        fs::remove_file(&receipt_path)?;
    }
    fs::rename(&tmp, &receipt_path)?;
    Ok(applied_from(&receipt))
}

fn applied_from(receipt: &Receipt) -> CloudApplied {
    CloudApplied {
        id: receipt.id.clone(),
        title: receipt.title.clone(),
        notes: receipt.notes.clone(),
        profile_replaced: receipt.profile_sha256.is_some(),
        files: receipt.files.iter().map(|(p, _)| p.clone()).collect(),
    }
}

/// 拉取清单并应用与本包匹配的条目；没有匹配时返回 None。
pub fn sync_with(root: &Path, fetcher: &dyn Fetcher, index_url: &str, sig_url: &str) -> Result<Option<CloudApplied>> {
    let base = base_profile(root);
    if !base.is_file() {
        return Ok(None);
    }
    let base_sha = sha256_file(&base)?;
    let index = fetch_bytes(fetcher, index_url, MAX_INDEX).context("无法获取云端方案清单")?;
    let sig = fetch_bytes(fetcher, sig_url, 4096).context("无法获取云端方案签名")?;
    let parsed = verify_index(&index, &String::from_utf8_lossy(&sig))?;
    match parsed.entries.iter().find(|e| e.match_profile_sha256 == base_sha) {
        Some(entry) => apply_entry(root, entry, &base_sha, fetcher).map(Some),
        None => Ok(None),
    }
}

/// 每个刷机包目录在一次运行里只联网同步一次；失败只记录，不阻止使用本地内容。
pub fn ensure_synced(root: &Path) {
    static DONE: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
    let key = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    {
        let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        if !done.get_or_insert_with(HashSet::new).insert(key.clone()) {
            return;
        }
    }
    match sync_with(&key, &HttpFetcher::new(), INDEX_URL, SIG_URL) {
        Ok(Some(applied)) => eprintln!("[cloud] 已应用云端方案 {}：{}", applied.id, applied.title),
        Ok(None) => {}
        Err(err) => {
            eprintln!("[cloud] 云端方案同步失败：{err:#}");
            *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{err:#}"));
        }
    }
}

static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// 最近一次同步失败的原因（用于缺文件时提示联网）。
pub fn last_error() -> Option<String> {
    LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 本地已应用的结果：回执与当前包一致时，返回要加载的方案路径及应用信息。
pub fn effective(root: &Path) -> Result<Option<(PathBuf, CloudApplied)>> {
    let receipt_path = root.join(RECEIPT_REL);
    if !receipt_path.is_file() {
        return Ok(None);
    }
    let receipt: Receipt = serde_json::from_slice(&fs::read(&receipt_path)?).context("云端方案回执损坏")?;
    if sha256_file(&base_profile(root))? != receipt.base_profile_sha256 {
        // 用户换了包内容，旧回执不再适用。
        return Ok(None);
    }
    let path = match &receipt.profile_sha256 {
        Some(sha) => {
            let cloud = root.join(CLOUD_PROFILE_REL);
            if !cloud.is_file() || sha256_file(&cloud)? != *sha {
                bail!("云端刷机方案文件缺失或被修改，请联网后重新选择刷机包");
            }
            cloud
        }
        None => base_profile(root),
    };
    Ok(Some((path, applied_from(&receipt))))
}

/// 加载包内默认方案：先联网同步一次，再按回执决定用原方案还是云端方案。
pub fn load_profile_with_cloud(root: &Path) -> Result<crate::config::FlashProfile> {
    ensure_synced(root);
    match effective(root)? {
        Some((path, applied)) => {
            let mut profile = crate::config::load_profile(root, &path)?;
            profile.cloud = Some(applied);
            Ok(profile)
        }
        None => crate::config::load_profile(root, &base_profile(root)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MapFetcher(HashMap<String, Vec<u8>>);
    impl Fetcher for MapFetcher {
        fn fetch(&self, url: &str, max: u64, out: &mut dyn Write) -> Result<u64> {
            let data = self.0.get(url).ok_or_else(|| anyhow!("404 {url}"))?;
            ensure!(data.len() as u64 <= max, "too big");
            out.write_all(data)?;
            Ok(data.len() as u64)
        }
    }

    fn sha(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    #[test]
    fn rejects_paths_outside_images() {
        for bad in ["META-INF/x", "images", "images/../x", "images//x", "images/a b", "tools/fastboot.exe"] {
            assert!(validate_file_path(bad).is_err(), "{bad}");
        }
        validate_file_path("images/super_empty_16g.img").unwrap();
        validate_file_path("images/super/super_empty.new.dat").unwrap();
    }

    /// 核对发布脚本生成的 index.json / index.sig 能被内置公钥验过：
    /// `WRION_CLOUD_DIR=website/flash-profiles cargo test --lib published_index -- --ignored`
    #[test]
    #[ignore]
    fn published_index_verifies() {
        let dir = PathBuf::from(std::env::var("WRION_CLOUD_DIR").unwrap());
        let index = fs::read(dir.join("index.json")).unwrap();
        let sig = fs::read_to_string(dir.join("index.sig")).unwrap();
        let parsed = verify_index(&index, &sig).unwrap();
        for entry in &parsed.entries {
            validate_entry(entry).unwrap();
            for f in &entry.files {
                let local = dir.join(&entry.id).join(&f.path);
                assert_eq!(sha256_file(&local).unwrap(), f.sha256, "{}", f.path);
            }
        }
        // 改一个字节必须验不过
        let mut tampered = index.clone();
        tampered[0] ^= 1;
        assert!(verify_index(&tampered, &sig).is_err());
    }

    /// 联网核对线上清单：`WRION_CLOUD_LIVE_ROOT=<只含 flash_profile.toml 的目录> cargo test --lib live_sync -- --ignored`
    #[test]
    #[ignore]
    fn live_sync() {
        let root = PathBuf::from(std::env::var("WRION_CLOUD_LIVE_ROOT").unwrap());
        let applied = sync_with(&root, &HttpFetcher::new(), INDEX_URL, SIG_URL).unwrap().unwrap();
        println!("applied {:?}", applied);
        for f in &applied.files {
            assert!(root.join(f).is_file(), "{f}");
        }
        let (path, again) = effective(&root).unwrap().unwrap();
        assert_eq!(again, applied);
        println!("profile {}", path.display());
    }

    #[test]
    fn rejects_bad_signature() {
        let index = br#"{"schema":1,"entries":[]}"#;
        let sig = base64::engine::general_purpose::STANDARD.encode([0u8; 64]);
        assert!(verify_index(index, &sig).is_err());
    }

    #[test]
    fn applies_files_and_detects_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("META-INF/com/android")).unwrap();
        fs::write(root.join(DEFAULT_PROFILE_REL), b"base").unwrap();
        let base_sha = sha(b"base");
        let blob = b"empty super".to_vec();
        let url = format!("{URL_PREFIX}t/super_empty_16g.img");
        let entry = Entry {
            id: "t-1".into(),
            match_profile_sha256: base_sha.clone(),
            title: "补空 super".into(),
            notes: vec![],
            profile: None,
            files: vec![RemoteFile {
                path: "images/super_empty_16g.img".into(),
                url: url.clone(),
                size: blob.len() as u64,
                sha256: sha(&blob),
            }],
        };
        let fetcher = MapFetcher(HashMap::from([(url.clone(), blob.clone())]));
        let applied = apply_entry(root, &entry, &base_sha, &fetcher).unwrap();
        assert_eq!(applied.files, vec!["images/super_empty_16g.img".to_string()]);
        assert_eq!(fs::read(root.join("images/super_empty_16g.img")).unwrap(), blob);
        let (path, _) = effective(root).unwrap().unwrap();
        assert_eq!(path, root.join(DEFAULT_PROFILE_REL));

        // 内容被篡改的下载不得落盘
        let bad = MapFetcher(HashMap::from([(url, b"evil super!".to_vec())]));
        fs::remove_file(root.join("images/super_empty_16g.img")).unwrap();
        assert!(apply_entry(root, &entry, &base_sha, &bad).is_err());
        assert!(!root.join("images/super_empty_16g.img").exists());

        // 包里的原始方案变了，旧回执失效
        fs::write(root.join(DEFAULT_PROFILE_REL), b"other").unwrap();
        assert!(effective(root).unwrap().is_none());
    }

    #[test]
    fn rejects_foreign_urls_and_mismatch() {
        let mut entry = Entry {
            id: "t".into(),
            match_profile_sha256: "0".repeat(64),
            title: String::new(),
            notes: vec![],
            profile: None,
            files: vec![RemoteFile {
                path: "images/a.img".into(),
                url: "https://evil.example/a.img".into(),
                size: 1,
                sha256: "0".repeat(64),
            }],
        };
        assert!(validate_entry(&entry).is_err());
        entry.files[0].url = format!("{URL_PREFIX}a.img");
        validate_entry(&entry).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let none = MapFetcher(HashMap::new());
        assert!(apply_entry(dir.path(), &entry, &"1".repeat(64), &none).is_err());
    }
}
