use crate::logger::Logger;
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessResult {
    pub code: i32,
    pub text: String,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(windows)]
fn normalize_external_path(value: &str) -> String {
    const EXTENDED_UNC_PREFIX: &str = "\\\\?\\UNC\\";
    const EXTENDED_PREFIX: &str = "\\\\?\\";

    if let Some(rest) = value.strip_prefix(EXTENDED_UNC_PREFIX) {
        format!("\\\\{}", rest)
    } else if let Some(rest) = value.strip_prefix(EXTENDED_PREFIX) {
        rest.to_string()
    } else {
        value.to_string()
    }
}

#[cfg(not(windows))]
fn normalize_external_path(value: &str) -> String {
    value.to_string()
}

/// Windows 上把含中文等非 ASCII 字符的路径换成 8.3 短路径（如 `E:\XIAOMI~1\...`）。
///
/// 刷机包里的 img2simg（cygwin）以及部分命令行工具按 ANSI 代码页解析参数，
/// 路径里有中文时会找不到文件。短路径只含 ASCII，可以绕开这个问题。
/// 文件还不存在时（输出文件）只转换它所在的目录；卷上关闭了 8.3 短名时保持原样。
#[cfg(windows)]
pub fn ascii_path_arg(value: &str) -> String {
    if value.is_ascii() || !(value.contains('\\') || value.contains('/')) {
        return value.to_string();
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        return value.to_string();
    }
    if path.exists() {
        return short_path(path).unwrap_or_else(|| value.to_string());
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if parent.exists() && name.to_string_lossy().is_ascii() => short_path(parent)
            .map(|p| Path::new(&p).join(name).display().to_string())
            .unwrap_or_else(|| value.to_string()),
        _ => value.to_string(),
    }
}

#[cfg(not(windows))]
pub fn ascii_path_arg(value: &str) -> String {
    value.to_string()
}

/// GetShortPathNameW；结果仍含非 ASCII（短名被关闭）时返回 None。
#[cfg(windows)]
fn short_path(path: &Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let short = std::ffi::OsString::from_wide(&buf[..n]).to_string_lossy().into_owned();
    short.is_ascii().then_some(short)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdbDevice {
    pub serial: String,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvReport {
    pub serial: String,
    pub product: String,
    pub super_bytes: u64,
    /// 刷机包要求的最小 super 容量（[requirements].minimum_super_bytes）。
    pub super_required: u64,
    pub super_ready: bool,
    pub is_userspace: bool,
    pub anti: Option<String>,
    /// 刷机包的防回滚版本；包内没有 anti 文件时为空。
    pub anti_package: Option<u32>,
    /// 设备防回滚版本不高于刷机包（可以刷入）。
    pub anti_ok: bool,
    /// Bootloader 是否已解锁（`getvar unlocked`）；手机不支持这个变量时为空。
    pub unlocked: Option<bool>,
    /// 数据线自检结果；没有检测时为空。
    pub link: Option<crate::link::LinkReport>,
}

pub fn parse_size(value: &str) -> Result<u64> {
    let trimmed = value.trim();
    if trimmed.to_lowercase().starts_with("0x") {
        let hex_str = &trimmed[2..];
        u64::from_str_radix(hex_str, 16)
            .map_err(|e| anyhow!("无效十六进制大小: {:?}: {}", trimmed, e))
    } else {
        trimmed
            .parse::<u64>()
            .map_err(|e| anyhow!("无效十进制大小: {:?}: {}", trimmed, e))
    }
}

/// 构造不弹出控制台窗口的命令，并按需把命令行写入日志。
fn build_command_with_log_args(
    file_path: &Path,
    args: &[&str],
    logger: Option<&Logger>,
    log_args: Option<&[&str]>,
) -> Command {
    let command_path = PathBuf::from(normalize_external_path(&file_path.to_string_lossy()));
    let normalized_args: Vec<String> = args
        .iter()
        .map(|arg| normalize_external_path(arg))
        .collect();

    if let Some(lg) = logger {
        let shown = log_args
            .map(|items| items.iter().map(|s| normalize_external_path(s)).collect::<Vec<_>>())
            .unwrap_or_else(|| normalized_args.clone());
        let cmd_str = format!("{} {}", command_path.display(), shown.join(" "));
        lg.write(&cmd_str);
    }

    // 日志里保留原路径；实际传给程序的路径在 Windows 上换成不含中文的短路径
    let command_path = PathBuf::from(ascii_path_arg(&command_path.to_string_lossy()));
    let normalized_args: Vec<String> = normalized_args.iter().map(|arg| ascii_path_arg(arg)).collect();

    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let mut c = Command::new(&command_path);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };

    #[cfg(not(windows))]
    let mut cmd = Command::new(&command_path);

    cmd.args(&normalized_args);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd
}

/// 退出码：命令超时被结束。
pub const TIMEOUT_CODE: i32 = -2;

/// 退出码：fastboot 一直在等待设备（输出 `< waiting for ... >`），已被结束。
pub const NO_DEVICE_CODE: i32 = -3;

/// 运行外部程序时的可选项。
#[derive(Default)]
pub struct RunOptions<'a> {
    /// 写入日志时使用的参数（代替真实参数，用于隐藏 SuperKey 等）。
    pub log_args: Option<&'a [&'a str]>,
    pub current_dir: Option<&'a Path>,
    /// 额外的环境变量。
    pub envs: Vec<(String, std::ffi::OsString)>,
    /// 超过这个时间就结束进程，返回 TIMEOUT_CODE。
    pub timeout: Option<Duration>,
    /// fastboot 输出 `< waiting for ... >`（找不到手机）后最多再等多久，
    /// 超过就结束进程并返回 NO_DEVICE_CODE；为空表示一直等。
    pub device_wait: Option<Duration>,
    /// 每收到一行输出（包括还没换行的片段）时调用，用于解析实时进度。
    pub on_output: Option<&'a dyn Fn(&str)>,
}

/// 按行切分子进程的输出；同时保留完整内容用于返回结果。
#[derive(Default)]
struct LineBuffer {
    all: Vec<u8>,
    pending: Vec<u8>,
}

impl LineBuffer {
    /// 追加一段输出，返回其中已经完整的行（空行不返回）。
    fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.all.extend_from_slice(chunk);
        self.pending.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(pos) = self.pending.iter().position(|b| *b == b'\n' || *b == b'\r') {
            let line: Vec<u8> = self.pending.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&line[..line.len() - 1]).trim_end().to_string();
            if !text.trim().is_empty() {
                lines.push(text);
            }
        }
        lines
    }

    /// 还没有换行的片段（fastboot 会先打印 “Sending …”，完成后才在同一行补上 OKAY）。
    fn partial(&self) -> String {
        String::from_utf8_lossy(&self.pending).trim_end().to_string()
    }
}

pub fn is_waiting_for_device(line: &str) -> bool {
    line.contains("< waiting for ")
}

/// 执行程序并实时处理输出：每一行立即写入日志（界面上能马上看到），
/// 而不是等程序结束后一次性输出。支持超时，以及 fastboot 找不到手机时提前结束。
pub fn run_process_with(
    file_path: &Path,
    args: &[&str],
    logger: Option<&Logger>,
    opts: RunOptions,
) -> Result<ProcessResult> {
    use std::io::Read;
    use std::sync::mpsc;

    let mut cmd = build_command_with_log_args(file_path, args, logger, opts.log_args);
    if let Some(dir) = opts.current_dir {
        cmd.current_dir(dir);
    }
    for (key, value) in &opts.envs {
        cmd.env(key, value);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("执行程序失败 {:?}: {}", file_path, e))?;

    // 输出在后台线程读取，避免管道写满导致子进程卡住
    let (tx, rx) = mpsc::channel::<(bool, Vec<u8>)>();
    let spawn_reader = |pipe: Option<Box<dyn Read + Send>>, is_stderr: bool, tx: mpsc::Sender<(bool, Vec<u8>)>| {
        thread::spawn(move || {
            let Some(mut pipe) = pipe else { return };
            let mut buf = [0u8; 4096];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send((is_stderr, buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    };
    spawn_reader(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), false, tx.clone());
    spawn_reader(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>), true, tx);

    let start = Instant::now();
    let mut stdout = LineBuffer::default();
    let mut stderr = LineBuffer::default();
    // (退出码, 退出时间)；被结束的进程也记在这里
    let mut exited: Option<(i32, Instant)> = None;
    let mut waiting_since: Option<Instant> = None;
    let mut pipes_open = true;

    loop {
        if pipes_open {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok((is_stderr, chunk)) => {
                    let buf = if is_stderr { &mut stderr } else { &mut stdout };
                    let lines = buf.push(&chunk);
                    let partial = buf.partial();
                    // 进度记录总是整行输出；还没收完的半行不能拿去解析
                    let partial = if is_progress_fragment(&partial) { String::new() } else { partial };
                    for line in lines.iter().chain(std::iter::once(&partial)) {
                        if line.trim().is_empty() {
                            continue;
                        }
                        if is_waiting_for_device(line) {
                            waiting_since.get_or_insert_with(Instant::now);
                        } else {
                            waiting_since = None;
                        }
                        if let Some(callback) = opts.on_output {
                            callback(line);
                        }
                    }
                    if let Some(lg) = logger {
                        for line in lines.iter().filter(|l| !is_progress_record(l)) {
                            lg.write(line);
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => pipes_open = false,
            }
        } else {
            thread::sleep(Duration::from_millis(100));
        }

        match exited {
            None => {
                if let Some(status) = child.try_wait()? {
                    exited = Some((status.code().unwrap_or(-1), Instant::now()));
                } else {
                    let stop = if opts.timeout.is_some_and(|t| start.elapsed() >= t) {
                        Some(TIMEOUT_CODE)
                    } else if opts.device_wait.zip(waiting_since).is_some_and(|(grace, since)| since.elapsed() >= grace) {
                        Some(NO_DEVICE_CODE)
                    } else {
                        None
                    };
                    if let Some(code) = stop {
                        let _ = child.kill();
                        let _ = child.wait();
                        exited = Some((code, Instant::now()));
                    }
                }
            }
            // 进程已退出：输出读完就结束；若有后台进程继承了管道，最多再等 2 秒
            Some((_, at)) => {
                if !pipes_open || at.elapsed() >= Duration::from_secs(2) {
                    break;
                }
            }
        }
    }

    let code = exited.map_or(-1, |(code, _)| code);
    if let Some(lg) = logger {
        for rest in [stdout.partial(), stderr.partial()] {
            if !rest.trim().is_empty() && !is_progress_fragment(&rest) {
                lg.write(&rest);
            }
        }
    }

    let mut result = make_result(code, &stdout.all, &stderr.all);
    if code == TIMEOUT_CODE {
        let note = format!("（{} 秒内没有完成，已结束）", opts.timeout.unwrap_or_default().as_secs());
        if let Some(lg) = logger {
            lg.write(&note);
        }
        result.text = if result.text.is_empty() { note } else { format!("{}\n{}", result.text, note) };
    }
    Ok(result)
}

pub fn run_process(
    file_path: &Path,
    args: &[&str],
    logger: Option<&Logger>,
) -> Result<ProcessResult> {
    run_process_with(file_path, args, logger, RunOptions::default())
}

/// 执行程序，但使用 `log_args` 写入日志。用于 SuperKey 等不能进入日志的参数。
pub fn run_process_redacted(
    file_path: &Path,
    args: &[&str],
    log_args: &[&str],
    logger: Option<&Logger>,
) -> Result<ProcessResult> {
    run_process_with(file_path, args, logger, RunOptions { log_args: Some(log_args), ..Default::default() })
}

/// 在指定工作目录中执行程序，并用脱敏参数写日志。
pub fn run_process_in_dir_redacted(
    file_path: &Path,
    args: &[&str],
    log_args: &[&str],
    current_dir: &Path,
    logger: Option<&Logger>,
) -> Result<ProcessResult> {
    run_process_with(
        file_path,
        args,
        logger,
        RunOptions { log_args: Some(log_args), current_dir: Some(current_dir), ..Default::default() },
    )
}

/// 与 run_process 相同，但超过 `timeout` 会结束进程并返回 TIMEOUT_CODE
/// （例如手机上的 Root 授权弹窗没人点，`adb shell su` 会一直等下去）。
pub fn run_process_timeout(
    file_path: &Path,
    args: &[&str],
    logger: Option<&Logger>,
    timeout: Duration,
) -> Result<ProcessResult> {
    run_process_with(file_path, args, logger, RunOptions { timeout: Some(timeout), ..Default::default() })
}

fn make_result(code: i32, stdout: &[u8], stderr: &[u8]) -> ProcessResult {
    let stdout = strip_progress_records(&String::from_utf8_lossy(stdout));
    let stderr = String::from_utf8_lossy(stderr).to_string();

    let mut text_parts = Vec::new();
    if !stdout.trim().is_empty() {
        text_parts.push(stdout.trim());
    }
    if !stderr.trim().is_empty() {
        text_parts.push(stderr.trim());
    }
    let text = text_parts.join("\n");

    ProcessResult {
        code,
        text,
        stdout,
        stderr,
    }
}

/// 改版 fastboot（tools/fastboot）在环境变量 FASTBOOT_PROGRESS=1 时，发送数据期间往 stdout
/// 写逐字节进度：`FASTBOOT_PROGRESS <已发送字节> <本次总字节> <已用毫秒>`。
/// 官方 fastboot 不认识这个变量，什么也不输出，App 退回按分块估算进度。
pub const PROGRESS_ENV: &str = "FASTBOOT_PROGRESS";
/// 改版 img2simg 的进度开关：`IMG2SIMG_PROGRESS <scan|write> <已处理字节> <总字节> <已用毫秒>`，
/// scan 是扫描原始镜像，write 是写出 sparse 镜像（只计需要复制的数据）。
pub const IMG2SIMG_PROGRESS_ENV: &str = "IMG2SIMG_PROGRESS";
const PROGRESS_TAG: &str = "FASTBOOT_PROGRESS";
const IMG2SIMG_TAG: &str = "IMG2SIMG_PROGRESS";
/// 所有改版工具的进度记录前缀：这些行只用于界面进度，不进日志和错误信息。
const PROGRESS_TAGS: [&str; 2] = [PROGRESS_TAG, IMG2SIMG_TAG];

/// 一条逐字节进度记录（对应一次 download，即 sparse 的一块或一个普通镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferRecord {
    pub sent: u64,
    pub total: u64,
    pub elapsed_ms: u64,
}

/// 解析 `<已处理> <总量> <已用毫秒>` 三个数字；总量为 0 或数字不合理时返回空。
fn parse_record_fields(rest: &str) -> Option<TransferRecord> {
    let mut fields = rest.split_ascii_whitespace();
    let mut next = || fields.next()?.parse::<u64>().ok();
    let record = TransferRecord { sent: next()?, total: next()?, elapsed_ms: next()? };
    (fields.next().is_none() && record.total > 0 && record.sent <= record.total).then_some(record)
}

pub fn parse_progress_record(line: &str) -> Option<TransferRecord> {
    parse_record_fields(line.trim().strip_prefix(PROGRESS_TAG)?.strip_prefix(' ')?)
}

/// 解析改版 img2simg 的进度记录：扫描原始镜像（Scan）或写出 sparse 镜像（Pack）。
pub fn parse_img2simg_record(line: &str) -> Option<(DetailKind, TransferRecord)> {
    let (phase, rest) = line.trim().strip_prefix(IMG2SIMG_TAG)?.strip_prefix(' ')?.split_once(' ')?;
    let kind = match phase {
        "scan" => DetailKind::Scan,
        "write" => DetailKind::Pack,
        _ => return None,
    };
    Some((kind, parse_record_fields(rest)?))
}

pub fn is_progress_record(line: &str) -> bool {
    let line = line.trim_start();
    PROGRESS_TAGS.iter().any(|tag| line.starts_with(tag))
}

/// 进度记录，或者它还没收完整的开头（例如 "FASTBOOT_PRO"）。
fn is_progress_fragment(text: &str) -> bool {
    let text = text.trim_start();
    !text.is_empty() && PROGRESS_TAGS.iter().any(|tag| text.starts_with(tag) || tag.starts_with(text))
}

/// 去掉输出里的进度记录，免得它们混进日志和错误信息。
fn strip_progress_records(text: &str) -> String {
    if !PROGRESS_TAGS.iter().any(|tag| text.contains(tag)) {
        return text.to_string();
    }
    text.split_inclusive('\n').filter(|line| !is_progress_record(line)).collect()
}

/// 根据最近几秒的进度记录计算传输速度（字节/秒）。
#[derive(Debug, Default)]
pub struct SpeedMeter {
    /// (已用毫秒, 已发送字节)
    samples: std::collections::VecDeque<(u64, u64)>,
    last: Option<f64>,
}

impl SpeedMeter {
    /// 用最近这么长时间内的数据算速度：太短会跳动，太长反应慢。
    const WINDOW_MS: u64 = 3000;
    /// 样本跨度不足这么久时不更新速度（沿用上一个值）。
    const MIN_SPAN_MS: u64 = 400;

    pub fn update(&mut self, record: &TransferRecord) -> Option<f64> {
        let restarted = self
            .samples
            .back()
            .is_some_and(|&(t, sent)| record.elapsed_ms < t || record.sent < sent);
        if record.sent == 0 || restarted {
            // 新的一块：上一块之后手机还在写入，不能把那段时间算进速度
            self.samples.clear();
        }
        self.samples.push_back((record.elapsed_ms, record.sent));
        while self.samples.len() > 2 && record.elapsed_ms - self.samples[1].0 >= Self::WINDOW_MS {
            self.samples.pop_front();
        }
        let &(t0, s0) = self.samples.front()?;
        let span = record.elapsed_ms - t0;
        if span >= Self::MIN_SPAN_MS && record.sent > s0 {
            self.last = Some((record.sent - s0) as f64 * 1000.0 / span as f64);
        }
        self.last
    }
}

/// 进度明细的种类：当前这一项工作正处在哪个阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailKind {
    /// sdat2img：把 new.dat 还原成原始镜像
    Restore,
    /// 按 transfer.list 把 new.dat 直接转换成 sparse 镜像
    Convert,
    /// img2simg：扫描原始镜像
    Scan,
    /// img2simg 或内置转换：写出 sparse 镜像
    Pack,
    /// 刷入前完整读一遍 sparse 镜像
    Verify,
    /// fastboot 发送数据（改版 fastboot 才有字节进度）
    Send,
    /// 手机写入刚收到的数据：没有字节进度，只能按之前的写入速度预计用时
    Write,
}

/// 推送给前端的进度明细：大分区处理时界面展开第二行，显示字节数、速度和剩余时间。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DetailProgress {
    pub kind: DetailKind,
    /// 这一阶段已处理 / 总字节数
    pub done: u64,
    pub total: u64,
    /// 当前速度（字节/秒）；刚开始还没测出来时为空
    pub speed: Option<f64>,
    /// 这一阶段预计还要多少秒
    pub eta_secs: Option<f64>,
    /// sparse 分块：(第几块, 共几块)；只有一块时为空
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunk: Option<(u32, u32)>,
}

impl DetailProgress {
    pub fn from_record(kind: DetailKind, record: &TransferRecord, speed: Option<f64>) -> Self {
        let eta_secs = speed.filter(|s| *s > 0.0).map(|s| (record.total - record.sent) as f64 / s);
        Self { kind, done: record.sent, total: record.total, speed, eta_secs, chunk: None }
    }
}

/// 预计约 `secs` 秒后整体进度到达 `percent`。手机写入期间 fastboot 没有任何输出，
/// 界面据此让进度条继续平滑前进，而不是停住等写完再跳。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Expectation {
    pub percent: Option<f64>,
    pub secs: f64,
}

/// 给只报告“已处理 / 总量”的步骤（还原、压缩、校验）计时测速。
pub struct ProgressMeter {
    kind: DetailKind,
    started: Instant,
    meter: SpeedMeter,
}

impl ProgressMeter {
    pub fn new(kind: DetailKind) -> Self {
        Self { kind, started: Instant::now(), meter: SpeedMeter::default() }
    }

    pub fn sample(&mut self, done: u64, total: u64) -> DetailProgress {
        let total = total.max(1);
        let record = TransferRecord {
            sent: done.min(total),
            total,
            elapsed_ms: self.started.elapsed().as_millis() as u64,
        };
        let speed = self.meter.update(&record);
        DetailProgress::from_record(self.kind, &record, speed)
    }
}

/// 只用写入量不小于这么多的块来估计手机写入速度：小块的固定开销会把速度算低。
const WRITE_STATS_MIN_BYTES: u64 = 8 * 1024 * 1024;
/// 同一个动作的明细最快这么久推送一次（每一阶段完成的那一下总会推送）。
const DETAIL_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// 发送约占每一块耗时的 60%，手机写入约占 40%。
const SEND_SHARE: f64 = 0.6;

/// 正在发送第 `chunk` 块时，按已发送字节算出这条命令的完成比例。
pub fn transfer_fraction(chunk: Option<(u32, u32)>, record: &TransferRecord) -> f64 {
    let (index, total) = chunk.filter(|(i, n)| *n > 0 && *i >= 1 && i <= n).unwrap_or((1, 1));
    let sent = record.sent as f64 / record.total as f64;
    (f64::from(index - 1) + SEND_SHARE * sent) / f64::from(total)
}

/// 从 fastboot 的一行输出里解析出的当前动作。
#[derive(Debug, Clone, PartialEq)]
pub struct FastbootActivity {
    /// 给用户看的说明，例如 “正在发送 super（第 3/12 块，256 MB）”
    pub text: String,
    /// 当前命令的完成比例（0–1）；无法估计时为空
    pub fraction: Option<f64>,
    /// fastboot 正在等待手机出现
    pub waiting: bool,
}

/// 解析 fastboot 的输出行。`chunk` 记录当前 sparse 分块（第几块, 共几块），
/// 用来给随后的 “Writing” 行计算进度。
pub fn parse_fastboot_activity(line: &str, chunk: &mut Option<(u32, u32)>) -> Option<FastbootActivity> {
    let done = line.contains("OKAY");
    let quoted = |prefix: &str| -> Option<String> {
        let rest = line.trim_start().strip_prefix(prefix)?.strip_prefix('\'')?;
        rest.split_once('\'').map(|(name, _)| name.to_string())
    };
    let megabytes = || -> Option<u64> {
        let (before, _) = line.split_once(" KB)")?;
        let digits = before.rsplit('(').next()?;
        digits.trim().parse::<u64>().ok().map(|kb| (kb / 1024).max(1))
    };
    let activity = |text: String, fraction: Option<f64>| Some(FastbootActivity { text, fraction, waiting: false });

    if is_waiting_for_device(line) {
        return Some(FastbootActivity { text: "正在等待手机连接…".to_string(), fraction: None, waiting: true });
    }
    if let Some(name) = quoted("Sending sparse ") {
        // Sending sparse 'super' 3/12 (262140 KB)
        let counts = line.split_once("' ").and_then(|(_, rest)| {
            let (index, rest) = rest.split_once('/')?;
            let total = rest.split_whitespace().next()?;
            Some((index.trim().parse::<u32>().ok()?, total.parse::<u32>().ok()?))
        });
        let (index, total) = counts.filter(|(i, n)| *n > 0 && *i >= 1 && i <= n).unwrap_or((1, 1));
        *chunk = Some((index, total));
        let fraction = (f64::from(index - 1) + if done { SEND_SHARE } else { 0.0 }) / f64::from(total);
        let size = megabytes().map(|mb| format!("，{} MB", mb)).unwrap_or_default();
        return activity(format!("正在发送 {}（第 {}/{} 块{}）", name, index, total, size), Some(fraction));
    }
    if let Some(name) = quoted("Sending ") {
        *chunk = Some((1, 1));
        let size = megabytes().map(|mb| format!("（{} MB）", mb)).unwrap_or_default();
        return activity(format!("正在发送 {}{}", name, size), Some(if done { SEND_SHARE } else { 0.0 }));
    }
    if let Some(name) = quoted("Writing ") {
        let (index, total) = chunk.unwrap_or((1, 1));
        let fraction = (f64::from(index - 1) + if done { 1.0 } else { SEND_SHARE }) / f64::from(total);
        let part = if total > 1 { format!("（第 {}/{} 块）", index, total) } else { String::new() };
        return activity(format!("手机正在写入 {}{}", name, part), Some(fraction));
    }
    if let Some(name) = quoted("Erasing ") {
        return activity(format!("正在擦除 {}", name), None);
    }
    if let Some(name) = quoted("Deleting ") {
        return activity(format!("正在删除逻辑分区 {}", name), None);
    }
    if let Some(name) = quoted("Creating ") {
        return activity(format!("正在创建逻辑分区 {}", name), None);
    }
    if let Some(name) = quoted("Resizing ") {
        return activity(format!("正在调整 {} 的大小", name), None);
    }
    if line.trim_start().starts_with("Rebooting") {
        return activity("手机正在重启…".to_string(), None);
    }
    None
}

/// 推送给前端的 `flash_activity` 事件：当前正在做什么，以及整体进度。
#[derive(Debug, Clone, Serialize)]
pub struct ActivityEvent {
    pub text: String,
    /// 整体进度（0–100）；这条动作不对应进度时为空
    pub percent: Option<f64>,
    /// 正在等待手机出现（重启、切换模式）
    pub waiting: bool,
    /// 当前这一项工作（一个分区或一条命令）的编号；换到下一项时改变，界面据此收起进度明细
    pub unit: u64,
    /// 当前阶段的字节进度、速度和剩余时间
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<DetailProgress>,
    /// 手机写入期间的预计完成时间
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect: Option<Expectation>,
}

/// 推送给前端的 `driver_missing` 事件：等待手机时发现它已连接但缺少 USB 驱动。
/// 驱动装好、手机被识别后会再推送一次 null。
#[derive(Debug, Clone, Serialize)]
pub struct DriverMissingEvent {
    /// 正在等待的模式："fastbootd" 或 "fastboot"
    pub mode: &'static str,
    pub devices: Vec<String>,
}

/// 一次 fastboot 调用的可选项。
#[derive(Default)]
pub struct FastbootRun<'a> {
    pub label: Option<&'a str>,
    pub allow_failure: bool,
    /// 不写日志、不上报进度（轮询用）
    pub quiet: bool,
    /// 换用另一份 fastboot（清除数据时使用路径安全的副本）
    pub program: Option<&'a Path>,
    pub envs: Vec<(String, std::ffi::OsString)>,
    /// 覆盖默认的超时
    pub timeout: Option<Duration>,
    /// 覆盖“找不到手机时最多等多久”
    pub device_wait: Option<Duration>,
}

/// 普通命令找不到手机时最多等这么久（手机重新枚举通常只要几秒）。
const DEVICE_WAIT: Duration = Duration::from_secs(40);
/// 只读取信息的命令（getvar / devices）正常都是立即返回的。
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// 进入 fastbootd 的等待时间：手机要完整启动一次 Recovery 内核，比回到 bootloader 慢。
pub const FASTBOOTD_WAIT_SECS: u64 = 120;
/// 发现缺少 USB 驱动后，最多再等用户这么久去安装。
const DRIVER_WAIT_SECS: u64 = 600;

pub struct DeviceSession {
    pub fastboot: PathBuf,
    pub adb: PathBuf,
    pub logger: Logger,
    pub serial: Option<String>,
    pub dry_run: bool,
    /// 当前命令在整体进度里的位置：(起点百分比, 跨度百分比)
    scope: std::cell::Cell<Option<(f64, f64)>>,
    /// 最近一次上报的动作，避免重复推送同样的内容
    last_activity: std::cell::RefCell<String>,
    last_text: std::cell::RefCell<String>,
    last_emit: std::cell::Cell<Option<Instant>>,
    /// 当前工作项编号，见 [`ActivityEvent::unit`]
    unit: std::cell::Cell<u64>,
    /// 本次刷机里手机写入大块数据的总用时（秒）和字节数，用来预计下一块要写多久
    write_stats: std::cell::Cell<(f64, u64)>,
    /// 最近一次推给界面的是“正在等待手机”。手机连上后必须再推一条普通动作，
    /// 否则界面会一直以为还在等，计时到了就误报缺驱动。
    waiting_shown: std::cell::Cell<bool>,
    /// 加在当前范围上的额外进度（百分比）：动态分区在后台准备镜像时，准备好的部分随时计入整体进度
    percent_bonus: std::cell::RefCell<Option<Box<dyn Fn() -> f64 + Send>>>,
}

/// [`DeviceSession::narrow_scope`] 返回的守卫：离开作用域时恢复原来的进度范围。
pub struct ScopeGuard<'a> {
    session: &'a DeviceSession,
    previous: Option<(f64, f64)>,
}

impl Drop for ScopeGuard<'_> {
    fn drop(&mut self) {
        self.session.scope.set(self.previous);
    }
}

impl DeviceSession {
    pub fn new(fastboot: PathBuf, adb: PathBuf, logger: Logger, dry_run: bool) -> Self {
        Self {
            fastboot,
            adb,
            logger,
            serial: None,
            dry_run,
            scope: std::cell::Cell::new(None),
            last_activity: std::cell::RefCell::new(String::new()),
            last_text: std::cell::RefCell::new(String::new()),
            last_emit: std::cell::Cell::new(None),
            unit: std::cell::Cell::new(0),
            write_stats: std::cell::Cell::new((0.0, 0)),
            waiting_shown: std::cell::Cell::new(false),
            percent_bonus: std::cell::RefCell::new(None),
        }
    }

    /// 之后执行的 fastboot 命令占整体进度的 `[base, base + span]`（百分比）。
    pub fn set_scope(&self, base: f64, span: f64) {
        self.scope.set(Some((base, span.max(0.0))));
    }

    /// 结束当前范围，也意味着当前这一项工作结束了。
    pub fn clear_scope(&self) {
        self.scope.set(None);
        self.begin_unit();
    }

    /// 开始新的一项工作（一个分区、一条命令）。界面换到下一项时会收起上一项的进度明细。
    pub fn begin_unit(&self) {
        self.unit.set(self.unit.get() + 1);
    }

    /// 把当前范围的 `[from, to]` 部分设为新的当前范围（例如一个分区里的“还原”只占前 70%），
    /// 返回的守卫离开作用域时恢复。没有设置范围时什么也不做。
    pub fn narrow_scope(&self, from: f64, to: f64) -> ScopeGuard<'_> {
        let previous = self.scope.get();
        if let Some((base, span)) = previous {
            self.scope.set(Some((base + span * from, span * (to - from).max(0.0))));
        }
        ScopeGuard { session: self, previous }
    }

    /// 当前范围内完成比例 `fraction` 对应的整体百分比。
    fn percent_of(&self, fraction: f64) -> Option<f64> {
        let bonus = self.percent_bonus.borrow().as_ref().map_or(0.0, |f| f());
        self.scope.get().map(|(base, span)| (base + span * fraction.clamp(0.0, 1.0) + bonus).clamp(0.0, 100.0))
    }

    /// 设置（或取消）加在当前范围上的额外进度，见 `percent_bonus` 字段。
    pub fn set_percent_bonus(&self, bonus: Option<Box<dyn Fn() -> f64 + Send>>) {
        self.percent_bonus.replace(bonus);
    }

    /// 上报当前动作。`fraction` 是当前范围（见 set_scope）内的完成比例。
    pub fn activity(&self, text: &str, fraction: Option<f64>) {
        self.activity_detail(text, fraction, None);
    }

    /// 上报当前动作及其进度明细（字节数、速度、剩余时间）。
    pub fn activity_detail(&self, text: &str, fraction: Option<f64>, detail: Option<DetailProgress>) {
        let percent = fraction.and_then(|f| self.percent_of(f));
        self.emit(text, percent, false, detail, None);
    }

    /// 等到手机后调用：界面正显示“等待手机”时换成普通动作。
    fn end_waiting(&self) {
        if self.waiting_shown.get() {
            self.emit_activity("手机已连接", None, false);
        }
    }

    fn emit_activity(&self, text: &str, percent: Option<f64>, waiting: bool) {
        self.emit(text, percent, waiting, None, None);
    }

    fn emit(
        &self,
        text: &str,
        percent: Option<f64>,
        waiting: bool,
        detail: Option<DetailProgress>,
        expect: Option<Expectation>,
    ) {
        let unit = self.unit.get();
        let key = format!(
            "{}|{}|{:?}|{:?}|{}",
            unit,
            text,
            percent.map(|p| (p * 10.0).round()),
            detail.as_ref().map(|d| (d.kind, d.done)),
            expect.is_some()
        );
        if *self.last_activity.borrow() == key {
            return;
        }
        let same_text = *self.last_text.borrow() == text;
        let unfinished = detail.as_ref().is_some_and(|d| d.done < d.total);
        if same_text && unfinished && self.last_emit.get().is_some_and(|at| at.elapsed() < DETAIL_MIN_INTERVAL) {
            return;
        }
        self.last_activity.replace(key);
        self.last_text.replace(text.to_string());
        self.last_emit.set(Some(Instant::now()));
        self.waiting_shown.set(waiting);
        self.logger.emit("flash_activity", ActivityEvent { text: text.to_string(), percent, waiting, unit, detail, expect });
    }

    /// 按本次刷机里之前大块数据的写入速度，预计手机写入 `bytes` 字节要多少秒。
    fn expected_write_secs(&self, bytes: u64) -> Option<f64> {
        let (secs, total) = self.write_stats.get();
        (total >= WRITE_STATS_MIN_BYTES && secs > 0.0).then(|| secs / total as f64 * bytes as f64)
    }

    fn record_write(&self, bytes: u64, secs: f64) {
        if bytes >= WRITE_STATS_MIN_BYTES {
            let (s, b) = self.write_stats.get();
            self.write_stats.set((s + secs, b + bytes));
        }
    }

    fn with_serial<'a>(&'a self, args: &'a [&'a str]) -> Vec<&'a str> {
        let mut out = Vec::new();
        if let Some(ref s) = self.serial {
            out.push("-s");
            out.push(s.as_str());
        }
        out.extend_from_slice(args);
        out
    }

    pub fn run_fastboot(
        &self,
        args: &[&str],
        label: Option<&str>,
        allow_failure: bool,
    ) -> Result<ProcessResult> {
        self.run_fastboot_with(args, FastbootRun { label, allow_failure, ..Default::default() })
    }

    pub fn run_fastboot_with(&self, args: &[&str], run: FastbootRun) -> Result<ProcessResult> {
        if self.scope.get().is_none() {
            // 没有设置进度范围的流程（工具页）里，每条命令算一项工作
            self.begin_unit();
        }
        let verb = args.first().copied().unwrap_or("");
        let query = matches!(verb, "devices" | "getvar");
        if self.dry_run && !query {
            let mutating = matches!(
                verb,
                "-w" | "flash"
                    | "erase"
                    | "reboot"
                    | "wipe-super"
                    | "set_active"
                    | "boot"
                    | "flashing"
                    | "oem"
                    | "snapshot-update"
                    | "delete-logical-partition"
                    | "create-logical-partition"
                    | "resize-logical-partition"
            ) || verb.starts_with("format");
            if mutating {
                let msg = format!("[dry-run] fastboot {}", self.with_serial(args).join(" "));
                self.logger.write(&msg);
                return Ok(ProcessResult {
                    code: 0,
                    text: msg.clone(),
                    stdout: msg,
                    stderr: String::new(),
                });
            }
        }

        let logger = (!run.quiet).then_some(&self.logger);
        if let (Some(lbl), Some(lg)) = (run.label, logger) {
            lg.write(&format!("  ├─ {}", lbl));
        }

        let chunk = std::cell::Cell::new(None::<(u32, u32)>);
        // 最近一条“正在发送 …”说明，逐字节进度沿用它，界面上的文字保持不变
        let sending_text = std::cell::RefCell::new(String::new());
        let meter = std::cell::RefCell::new(SpeedMeter::default());
        // 刚发送完的那一块有多少字节，以及手机从什么时候开始写入它
        let last_sent = std::cell::Cell::new(0u64);
        let writing_since = std::cell::Cell::new(None::<Instant>);
        let shown_chunk = || chunk.get().filter(|&(_, n)| n > 1);
        let report = |line: &str| {
            if let Some(record) = parse_progress_record(line) {
                let speed = meter.borrow_mut().update(&record);
                last_sent.set(record.total);
                let text = sending_text.borrow().clone();
                if !text.is_empty() {
                    let mut detail = DetailProgress::from_record(DetailKind::Send, &record, speed);
                    detail.chunk = shown_chunk();
                    self.activity_detail(&text, Some(transfer_fraction(chunk.get(), &record)), Some(detail));
                }
                return;
            }
            let mut current = chunk.get();
            let Some(found) = parse_fastboot_activity(line, &mut current) else { return };
            chunk.set(current);
            if found.waiting {
                self.emit_activity(&found.text, None, true);
                return;
            }
            if found.text.starts_with("正在发送") {
                sending_text.replace(found.text.clone());
            }
            let bytes = last_sent.get();
            if found.text.starts_with("手机正在写入") && bytes > 0 {
                // 手机写入：没有字节进度。按之前的写入速度给出预计用时，界面据此平滑推进
                let percent = found.fraction.and_then(|f| self.percent_of(f));
                let mut detail = DetailProgress {
                    kind: DetailKind::Write,
                    done: 0,
                    total: bytes,
                    speed: None,
                    eta_secs: None,
                    chunk: shown_chunk(),
                };
                if line.contains("OKAY") {
                    if let Some(since) = writing_since.take() {
                        let secs = since.elapsed().as_secs_f64();
                        self.record_write(bytes, secs);
                        detail.speed = (secs > 0.0).then(|| bytes as f64 / secs);
                    }
                    detail.done = bytes;
                    last_sent.set(0);
                    self.emit(&found.text, percent, false, Some(detail), None);
                } else {
                    if writing_since.get().is_none() {
                        writing_since.set(Some(Instant::now()));
                    }
                    let (index, count) = chunk.get().filter(|(i, n)| *n > 0 && *i >= 1 && i <= n).unwrap_or((1, 1));
                    let expected = self.expected_write_secs(bytes);
                    detail.eta_secs = expected;
                    let expect = expected.map(|secs| Expectation {
                        percent: self.percent_of(f64::from(index) / f64::from(count)),
                        secs,
                    });
                    self.emit(&found.text, percent, false, Some(detail), expect);
                }
                return;
            }
            self.activity(&found.text, found.fraction);
        };

        let mut envs = run.envs;
        envs.push((PROGRESS_ENV.to_string(), "1".into()));
        let full_args = self.with_serial(args);
        let res = run_process_with(
            run.program.unwrap_or(&self.fastboot),
            &full_args,
            logger,
            RunOptions {
                envs,
                timeout: run.timeout.or(query.then_some(QUERY_TIMEOUT)),
                device_wait: Some(run.device_wait.unwrap_or(DEVICE_WAIT)),
                on_output: if run.quiet { None } else { Some(&report) },
                ..Default::default()
            },
        )?;
        if !run.quiet && self.waiting_shown.get() && res.code != NO_DEVICE_CODE {
            // 命令期间 fastboot 等过手机（“< waiting for …>”），现在手机已回应：结束界面上的等待状态
            self.emit_activity(run.label.unwrap_or("手机已连接，继续刷入…"), None, false);
        }
        if res.code != 0 && !run.allow_failure {
            let name = run.label.unwrap_or("fastboot");
            if res.code == NO_DEVICE_CODE {
                bail!("{} 失败：电脑找不到手机（fastboot {}）。\n{}", name, args.join(" "), no_device_hint());
            }
            bail!("{} 失败（{}）：fastboot {}\n{}", name, res.code, args.join(" "), res.text);
        }
        Ok(res)
    }

    pub fn run_adb(
        &self,
        args: &[&str],
        label: Option<&str>,
        allow_failure: bool,
    ) -> Result<ProcessResult> {
        if let Some(lbl) = label {
            self.logger.write(&format!("  ├─ {}", lbl));
        }
        let full_args = self.with_serial(args);
        let res = run_process(&self.adb, &full_args, Some(&self.logger))?;
        if res.code != 0 && !allow_failure {
            bail!(
                "{} 失败（{}）：adb {}\n{}",
                label.unwrap_or("adb"),
                res.code,
                args.join(" "),
                res.text
            );
        }
        Ok(res)
    }

    pub fn getvar(&self, name: &str, allow_missing: bool) -> Result<Option<String>> {
        let res = self.run_fastboot(&["getvar", name], None, true)?;
        let re = Regex::new(&format!(r"{}:\s*(\S+)", regex::escape(name)))?;
        if let Some(caps) = re.captures(&res.text) {
            Ok(Some(caps[1].to_string()))
        } else if allow_missing {
            Ok(None)
        } else if res.code == NO_DEVICE_CODE {
            bail!("无法读取 fastboot 变量 {}：电脑找不到手机。\n{}", name, no_device_hint());
        } else {
            bail!("无法读取 fastboot 变量：{}\n{}", name, res.text);
        }
    }

    /// 处于 fastboot / fastbootd 的手机序列号。轮询时频繁调用，不写日志。
    pub fn list_fastboot_serials(&self) -> Result<Vec<String>> {
        let res = run_process_with(
            &self.fastboot,
            &["devices"],
            None,
            RunOptions { timeout: Some(QUERY_TIMEOUT), ..Default::default() },
        )?;
        Ok(parse_fastboot_devices(&res.text))
    }

    pub fn list_adb_devices(&self) -> Result<Vec<AdbDevice>> {
        if !self.adb.is_file() {
            return Ok(Vec::new());
        }
        // 第一次调用会启动 adb 服务，给它留够时间
        let res = run_process_with(
            &self.adb,
            &["devices"],
            None,
            RunOptions { timeout: Some(Duration::from_secs(40)), ..Default::default() },
        )?;
        let mut devices = Vec::new();
        let re = Regex::new(r"^(\S+)\s+(device|recovery|sideload)$")?;
        for line in res.text.lines() {
            if let Some(caps) = re.captures(line.trim()) {
                devices.push(AdbDevice {
                    serial: caps[1].to_string(),
                    state: caps[2].to_string(),
                });
            }
        }
        Ok(devices)
    }

    pub fn wait_for_any_fastboot(&self, timeout_secs: u64) -> Result<Vec<String>> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(timeout_secs) {
            let devs = self.list_fastboot_serials()?;
            if !devs.is_empty() {
                self.end_waiting();
                return Ok(devs);
            }
            self.emit_activity(&format!("等待手机进入 Fastboot… 已等待 {} 秒", start.elapsed().as_secs()), None, true);
            thread::sleep(Duration::from_secs(1));
        }
        bail!("等待设备进入 fastboot 超时。\n{}", no_device_hint());
    }

    pub fn wait_for_fastboot_serial(
        &self,
        chosen_serial: &str,
        timeout_secs: u64,
    ) -> Result<String> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(timeout_secs) {
            let devices = self.list_fastboot_serials()?;
            if devices.iter().any(|serial| serial == chosen_serial) {
                self.end_waiting();
                return Ok(chosen_serial.to_string());
            }
            self.emit_activity(&format!("等待手机进入 Fastboot… 已等待 {} 秒", start.elapsed().as_secs()), None, true);
            thread::sleep(Duration::from_secs(1));
        }
        bail!("等待设备 {} 进入 fastboot 超时。\n{}", chosen_serial, no_device_hint());
    }

    /// 刷入结束后重启进系统。`enabled` 为用户的“刷入完成后自动重启”选项。
    /// 返回手机是否已收到重启命令；重启失败不会让刷入失败，但会写入日志。
    pub fn reboot_to_system(&self, enabled: bool) -> Result<bool> {
        if !enabled {
            self.logger.write("已关闭“刷入完成后自动重启”，手机保持在当前模式，请手动重启。");
            return Ok(false);
        }
        if self.dry_run {
            return Ok(false);
        }
        let res = self.run_fastboot(&["reboot"], Some("重启手机进入系统"), true)?;
        if res.code != 0 {
            self.logger.write(&format!("[警告] 重启命令失败（{}），请手动长按电源键重启手机。", res.code));
            return Ok(false);
        }
        Ok(true)
    }

    /// 手机当前的模式：Some(true) 为 fastbootd，Some(false) 为 bootloader，
    /// None 表示电脑暂时看不到手机（正在重启，或缺少驱动）。不写日志。
    pub fn probe_mode(&self) -> Option<bool> {
        let serials = self.list_fastboot_serials().ok()?;
        let visible = match self.serial {
            Some(ref serial) => serials.iter().any(|s| s == serial),
            None => !serials.is_empty(),
        };
        if !visible {
            return None;
        }
        let res = self
            .run_fastboot_with(
                &["getvar", "is-userspace"],
                FastbootRun {
                    allow_failure: true,
                    quiet: true,
                    timeout: Some(Duration::from_secs(15)),
                    device_wait: Some(Duration::from_secs(3)),
                    ..Default::default()
                },
            )
            .ok()?;
        mode_from_getvar(res.code, &res.text)
    }

    /// 等待手机进入 fastbootd（`want_userspace`）或 bootloader。
    ///
    /// 等待期间手机一直不出现时，会检查它是不是已经连上、只是电脑缺少 USB 驱动
    /// （fastbootd 和 bootloader 是两个不同的 USB 设备，前者常常需要另装驱动）。
    /// 发现后通知界面提示安装，并继续等待，装好后自动接着刷入。
    pub fn wait_for_mode(&self, want_userspace: bool, timeout_secs: u64) -> Result<()> {
        let mode_name = if want_userspace { "Fastbootd" } else { "Fastboot" };
        let mode_key = if want_userspace { "fastbootd" } else { "fastboot" };
        let start = Instant::now();
        let mut deadline = start + Duration::from_secs(timeout_secs);
        let mut driver_missing = false;
        let mut last_driver_check = Instant::now();

        let finish_driver_prompt = |driver_missing: bool| {
            if driver_missing {
                self.logger.emit("driver_missing", Option::<DriverMissingEvent>::None);
            }
        };

        loop {
            thread::sleep(Duration::from_secs(1));
            let mode = self.probe_mode();
            if mode == Some(want_userspace) {
                // 结束界面上的等待状态（等待提示、驱动提示的计时都以它为准）
                self.emit_activity(&format!("手机已进入 {}", mode_name), None, false);
                finish_driver_prompt(driver_missing);
                if driver_missing {
                    self.logger.write("  │  USB 驱动已生效，手机已识别，继续刷入");
                }
                return Ok(());
            }
            if mode.is_some() {
                if driver_missing {
                    // 手机已经能识别了，只是还没到目标模式
                    finish_driver_prompt(true);
                    driver_missing = false;
                }
            }

            let waited = start.elapsed().as_secs();
            self.emit_activity(&format!("等待手机进入 {}… 已等待 {} 秒", mode_name, waited), None, true);

            // 手机迟迟不出现：检查是不是缺少 USB 驱动（查询较慢，每隔几秒查一次）
            if mode.is_none() && waited >= 8 && last_driver_check.elapsed() >= Duration::from_secs(4) {
                last_driver_check = Instant::now();
                let devices = crate::usb_driver::missing_devices();
                if !devices.is_empty() {
                    if !driver_missing {
                        driver_missing = true;
                        self.logger.write(&format!(
                            "[驱动] 手机已进入 {}，但电脑缺少 USB 驱动（{}）。请在弹出的提示里点“安装驱动”，装好后会自动继续。",
                            mode_name,
                            devices.join("、")
                        ));
                        self.logger.emit("driver_missing", Some(DriverMissingEvent { mode: mode_key, devices }));
                        // 给用户留出安装驱动的时间
                        deadline = Instant::now() + Duration::from_secs(DRIVER_WAIT_SECS);
                    }
                } else if driver_missing {
                    // 驱动已装上，手机正在重新枚举
                    finish_driver_prompt(true);
                    driver_missing = false;
                    deadline = Instant::now() + Duration::from_secs(timeout_secs);
                }
            }

            if Instant::now() >= deadline {
                finish_driver_prompt(driver_missing);
                if driver_missing {
                    bail!(
                        "等待 {mode} 超时：手机已连接，但电脑缺少 USB 驱动，无法识别。\n\
                         请在“连接手机”页面安装 USB 驱动（或手动安装驱动）后重试；手机可以保持在当前界面。",
                        mode = mode_name
                    );
                }
                if want_userspace && mode == Some(false) {
                    bail!(
                        "等待 Fastbootd 超时：手机回到了 Bootloader，没有进入 Fastbootd。\n\
                         通常是刚写入的 boot / vendor_boot / recovery 与手机不匹配，或这台手机不支持 Fastbootd。"
                    );
                }
                bail!("等待 {} 超时（{} 秒）。\n{}", mode_name, start.elapsed().as_secs(), no_device_hint());
            }
        }
    }

    /// 从 bootloader 重启到 fastbootd 并等待就绪；已在 fastbootd 时直接返回。
    pub fn enter_fastbootd(&self) -> Result<()> {
        if self.dry_run {
            self.run_fastboot(&["reboot", "fastboot"], Some("进入 fastbootd"), false)?;
            return Ok(());
        }
        if self.probe_mode() == Some(true) {
            self.logger.write("  已在 fastbootd。");
            return Ok(());
        }
        // fastboot 发出重启命令后会自己一直等手机回来，而且等不到也不会退出。
        // 这里在它开始等待时就结束它，改由 wait_for_mode 等待：能显示进度，也能发现缺驱动。
        let res = self.run_fastboot_with(
            &["reboot", "fastboot"],
            FastbootRun {
                label: Some("进入 fastbootd"),
                allow_failure: true,
                device_wait: Some(Duration::ZERO),
                ..Default::default()
            },
        )?;
        if res.code == NO_DEVICE_CODE && !res.text.contains("Rebooting") {
            // 重启命令还没发出去 fastboot 就在等设备：手机此刻不在线
            bail!("进入 Fastbootd 失败：电脑找不到手机。\n{}", no_device_hint());
        }
        if res.code != 0 && res.code != NO_DEVICE_CODE {
            bail!(
                "无法重启到 Fastbootd（{}）：{}\n这台手机的 Bootloader 可能不支持 Fastbootd，或启动分区与手机不匹配。",
                res.code,
                res.text
            );
        }
        self.wait_for_mode(true, FASTBOOTD_WAIT_SECS)?;
        self.logger.write("  │  已进入 fastbootd");
        Ok(())
    }

    pub fn select_device(&mut self, chosen_serial: Option<&str>) -> Result<String> {
        if !self.fastboot.is_file() {
            bail!("缺少内置 fastboot: {:?}", self.fastboot);
        }

        if let Some(s) = chosen_serial {
            if self.dry_run {
                self.serial = Some(s.to_string());
                return Ok(s.to_string());
            }

            if self
                .list_fastboot_serials()?
                .iter()
                .any(|serial| serial == s)
            {
                self.serial = Some(s.to_string());
                return Ok(s.to_string());
            }

            let adb_device = self
                .list_adb_devices()?
                .into_iter()
                .find(|device| device.serial == s);
            if let Some(device) = adb_device {
                self.logger.write(&format!(
                    "[自动模式] 检测到 ADB/{}，正在切换到 bootloader fastboot...",
                    device.state
                ));
                let result = run_process(
                    &self.adb,
                    &["-s", &device.serial, "reboot", "bootloader"],
                    Some(&self.logger),
                )?;
                if result.code != 0 {
                    bail!("无法让设备 {} 重启到 bootloader：{}", s, result.text);
                }
                let serial = self.wait_for_fastboot_serial(s, 90)?;
                self.serial = Some(serial.clone());
                return Ok(serial);
            }

            bail!(
                "选中的设备 {} 未处于 fastboot、fastbootd 或可用的 ADB/Recovery 模式。\n{}",
                s,
                no_device_hint()
            );
        }

        self.serial = None;
        let mut devices = self.list_fastboot_serials()?;
        if devices.is_empty() {
            let adb_devs = self.list_adb_devices()?;
            if adb_devs.is_empty() {
                bail!("未发现设备。请连接处于 Android、Recovery、bootloader fastboot 或 fastbootd 的手机。");
            }
            let adb_dev = &adb_devs[0];
            if self.dry_run {
                bail!(
                    "Dry-run 需要设备已处于 fastboot/fastbootd。当前仅发现 ADB/{}（{}），不会自动重启设备。",
                    adb_dev.state, adb_dev.serial
                );
            }
            self.logger.write(&format!(
                "[自动模式] 检测到 ADB/{}，正在切换到 bootloader fastboot...",
                adb_dev.state
            ));
            let _ = run_process(
                &self.adb,
                &["-s", &adb_dev.serial, "reboot", "bootloader"],
                Some(&self.logger),
            );
            devices = self.wait_for_any_fastboot(90)?;
        }

        let serial = devices[0].clone();
        self.serial = Some(serial.clone());
        Ok(serial)
    }
}

/// 解析 `fastboot devices` 的输出。
pub fn parse_fastboot_devices(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            (parts.next()? == "fastboot").then(|| serial.to_string())
        })
        .collect()
}

/// 根据 `getvar is-userspace` 的结果判断模式。
/// 旧 bootloader 不认识这个变量，会回复 remote 错误：手机确实在线，按 bootloader 处理。
/// 传输层出错（手机正在重启）时返回 None。
pub fn mode_from_getvar(code: i32, text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    if lower.contains("is-userspace: yes") {
        Some(true)
    } else if lower.contains("is-userspace: no") || (code != 0 && lower.contains("remote")) {
        Some(false)
    } else {
        None
    }
}

/// 解析 `getvar unlocked` 的值；认不出的内容按未知处理，不当成“未解锁”。
pub fn parse_unlocked(value: &str) -> Option<bool> {
    match value.trim().to_lowercase().as_str() {
        "yes" | "true" | "1" => Some(true),
        "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

/// 电脑找不到手机时给用户的排查提示；会检查是不是缺少 USB 驱动。
pub fn no_device_hint() -> String {
    if crate::usb_driver::missing_devices().is_empty() {
        "请检查数据线是否松动，换一个 USB 口（建议机箱后面的接口），并确认手机仍停留在 Fastboot 界面。".to_string()
    } else {
        "检测到手机已连接，但电脑缺少 USB 驱动。请到“连接手机”页面点“安装驱动”，装好后重试。".to_string()
    }
}
