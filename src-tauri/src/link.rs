//! 数据线自检：用 `fastboot stage` 往手机内存里传几份数据，看会不会断、速度是否正常。
//!
//! `stage` 只执行 fastboot 协议的 `download`，数据停在手机内存里，不写任何分区，
//! 下一次 download 会覆盖它。它和 `flash` 的传输方式完全相同：这一步会断，刷入时也会断。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::device::{run_process_with, RunOptions};
use crate::logger::Logger;

const MB: f64 = 1024.0 * 1024.0;
/// 先传一小份：线很差时不必等完整的测试。
const PROBE_BYTES: usize = 4 << 20;
const ROUND_BYTES: usize = 32 << 20;
const ROUNDS: usize = 3;
/// USB 2.0 正常有 30 MB/s 左右；低于这个速度多半是接触不良、线太差或接了扩展坞。
const SLOW_MB_PER_S: f64 = 8.0;
/// 几轮之间最快和最慢相差这么多倍，说明传输时断时续。
const UNEVEN_RATIO: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkLevel {
    Good,
    /// 没有断，但明显偏慢或忽快忽慢
    Slow,
    /// 传输途中断开
    Unstable,
    /// 手机不支持这个测试，没有结论
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkReport {
    pub level: LinkLevel,
    pub mb_per_s: Option<f64>,
    pub message: String,
}

/// 一轮传输的结果。
#[derive(Debug, Clone, PartialEq)]
pub enum Round {
    /// 传完了，速度（MB/s）
    Sent(f64),
    /// 手机回应了，但拒绝这个命令
    Refused,
    /// 没有传完
    Broken,
}

/// fastboot 的输出 `Sending '…' (32768 KB)   OKAY [  0.912s]` 里的用时，不含启动程序的时间。
fn sent_secs(text: &str) -> Option<f64> {
    let re = Regex::new(r"OKAY \[\s*([\d.]+)s\]").unwrap();
    re.captures(text)?[1].parse().ok().filter(|s: &f64| *s > 0.0)
}

pub fn classify(code: i32, text: &str, bytes: usize, elapsed: Duration) -> Round {
    let lower = text.to_lowercase();
    if code == 0 {
        let secs = sent_secs(text).unwrap_or(elapsed.as_secs_f64()).max(0.001);
        Round::Sent(bytes as f64 / MB / secs)
    } else if lower.contains("remote:") || lower.contains("usage:") || lower.contains("unknown command") {
        Round::Refused
    } else {
        Round::Broken
    }
}

/// `rounds` 按顺序排列，第一轮是小份的探测。
pub fn judge(rounds: &[Round]) -> LinkReport {
    let report = |level, mb_per_s: Option<f64>, message: String| LinkReport { level, mb_per_s, message };
    if rounds.contains(&Round::Broken) {
        return report(LinkLevel::Unstable, None, "数据线连接不稳定：试传数据时中途断开了。请换一根数据线，或换一个 USB 口（不要用扩展坞），插紧后再试。".into());
    }
    let speeds: Vec<f64> = rounds.iter().filter_map(|r| if let Round::Sent(s) = r { Some(*s) } else { None }).collect();
    if speeds.is_empty() || rounds.contains(&Round::Refused) {
        return report(LinkLevel::Unknown, None, "这台手机不支持数据线检测".into());
    }
    // 探测那一轮数据太少，速度不准；有完整的几轮时只看它们
    let full = if speeds.len() > 1 { &speeds[1..] } else { &speeds[..] };
    let min = full.iter().copied().fold(f64::INFINITY, f64::min);
    let max = full.iter().copied().fold(0.0, f64::max);
    if min < SLOW_MB_PER_S {
        report(LinkLevel::Slow, Some(min), format!("数据线传输很慢（{:.1} MB/s，正常在 30 MB/s 左右），可能接触不良。建议换一根线或换一个 USB 口（不要用扩展坞）。", min))
    } else if max / min > UNEVEN_RATIO {
        report(LinkLevel::Slow, Some(min), format!("数据线传输忽快忽慢（{:.0}～{:.0} MB/s），可能接触不良。建议换一根线或换一个 USB 口（不要用扩展坞）。", min, max))
    } else {
        report(LinkLevel::Good, Some(min), format!("数据线正常（{:.0} MB/s）", min))
    }
}

fn send(fastboot: &Path, serial: Option<&str>, logger: &Logger, file: &Path, bytes: usize) -> Round {
    let path = crate::device::ascii_path_arg(&file.display().to_string());
    let mut args = serial.map_or_else(Vec::new, |s| vec!["-s", s]);
    args.extend(["stage", &path]);
    let start = Instant::now();
    let options = RunOptions { timeout: Some(Duration::from_secs(45)), device_wait: Some(Duration::from_secs(5)), ..Default::default() };
    match run_process_with(fastboot, &args, Some(logger), options) {
        Ok(res) => classify(res.code, &res.text, bytes, start.elapsed()),
        // fastboot 本身没能运行，和数据线无关
        Err(_) => Round::Refused,
    }
}

/// 测试用的临时文件，用完即删。
struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_sample(bytes: usize) -> Result<Sample> {
    let sample = Sample(std::env::temp_dir().join(format!("wrion-link-{}-{}.bin", std::process::id(), bytes)));
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let data: Vec<u8> = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    })
    .take(bytes / 8)
    .flatten()
    .collect();
    std::fs::write(&sample.0, &data)?;
    Ok(sample)
}

/// 测试数据线，手机必须已在 Fastboot（或 Fastbootd）。正常的线大约 4 秒。
pub fn test(fastboot: &Path, serial: Option<&str>, logger: &Logger) -> LinkReport {
    logger.write("[数据线] 正在试传数据（只传到手机内存，不写入任何分区）…");
    let mut rounds = Vec::new();
    for (bytes, times) in [(PROBE_BYTES, 1), (ROUND_BYTES, ROUNDS)] {
        let Ok(sample) = write_sample(bytes) else {
            logger.write("[数据线] 无法创建测试文件，跳过检测");
            rounds.push(Round::Refused);
            break;
        };
        for _ in 0..times {
            rounds.push(send(fastboot, serial, logger, &sample.0, bytes));
            if !matches!(rounds.last(), Some(Round::Sent(speed)) if *speed >= SLOW_MB_PER_S / 2.0) {
                break;
            }
        }
        if !matches!(rounds.last(), Some(Round::Sent(speed)) if *speed >= SLOW_MB_PER_S / 2.0) {
            break;
        }
    }
    let report = judge(&rounds);
    logger.write(&format!("[数据线] {}", report.message));
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_fastboot_results() {
        let secs = Duration::from_secs(9);
        let ok = "Sending 'x.bin' (32768 KB)                         OKAY [  1.000s]\nFinished. Total time: 1.010s";
        assert_eq!(classify(0, ok, ROUND_BYTES, secs), Round::Sent(32.0));
        assert_eq!(classify(1, "Sending 'x' (4096 KB) FAILED (remote: 'unknown command')", 1, secs), Round::Refused);
        for text in ["FAILED (Write to device failed (Unknown error))", "FAILED (Status read failed (Too many links))", "< waiting for any device >"] {
            assert_eq!(classify(1, text, 1, secs), Round::Broken, "{text}");
        }
    }

    #[test]
    fn judges_the_cable() {
        let sent = |list: &[f64]| judge(&list.iter().map(|s| Round::Sent(*s)).collect::<Vec<_>>()).level;
        assert_eq!(sent(&[12.0, 34.0, 36.0, 35.0]), LinkLevel::Good);
        assert_eq!(sent(&[1.0]), LinkLevel::Slow);
        assert_eq!(sent(&[30.0, 35.0, 6.0]), LinkLevel::Slow);
        assert_eq!(sent(&[30.0, 40.0, 11.0, 40.0]), LinkLevel::Slow);
        assert_eq!(judge(&[Round::Sent(30.0), Round::Sent(30.0), Round::Broken]).level, LinkLevel::Unstable);
        assert_eq!(judge(&[Round::Refused]).level, LinkLevel::Unknown);
    }
}
