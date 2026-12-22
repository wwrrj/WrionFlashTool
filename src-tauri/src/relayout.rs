//! 把手机从旧版分区布局升级到新版官方分区表（例如小米 14 早期机型 → 带 super_ext 的新表）。
//!
//! 新旧布局里 devinfo（可能保存着解锁状态）、vm-persist、mbnconfig 等分区的位置不同，只在 Fastboot 下
//! 刷分区表会让它们读到别处的内容。这里在有 root 的 Recovery 里进行：
//! 1. 把要换位置的分区读到手机内存，并校验着备份到电脑；
//! 2. 一个脚本在手机上一次做完“写分区表 → 写回数据 → 读回校验”，中途拔线也不影响它；
//! 3. 脚本里任何一步失败，自动写回原来的分区表和数据。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use regex::Regex;

use crate::expand::{ExpandSession, RecoveryChoice};
use crate::gpt::{self, LayoutPlan, TailSizes};

pub const UPGRADE_STEPS: &[&str] = &[
    "检查分区表文件", "连接手机", "准备 Recovery", "进入 Recovery", "核对机型与权限", "准备分区工具",
    "核对分区布局", "备份到电脑", "升级分区布局", "重启并核对", "清除数据",
];

const UNTOUCHED: &str = "已停止，分区没有被修改。";
const KEEP_ON: &str = "不要重启或关机，保持连接，把日志发给作者。";
/// 脚本在手机上最多跑这么久（正常不到一分钟）。
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(300);

/// 在手机上执行的升级脚本。`dir` 里要有 gpt-new.bin、gpt-old.bin 和每个分区的 `<名称>.img`；
/// `sums` 与 `plan.moves` 一一对应。结果以 WRION_ 开头的行输出。
pub fn build_script(dir: &str, disk: &str, sgdisk: &str, sector: u64, plan: &LayoutPlan, sums: &[String]) -> String {
    let each = |line: &dyn Fn(&gpt::Move, &str) -> String| {
        plan.moves.iter().zip(sums).map(|(m, sum)| line(m, sum)).collect::<Vec<_>>().join("\n")
    };
    let restore = each(&|m, _| format!("  put {} {} || ok=0", m.name, m.from));
    let restored = each(&|m, sum| format!("  same {} {} {} || ok=0", m.from, m.sectors, sum));
    let write = each(&|m, _| format!("put {n} {to} || rollback {n}", n = m.name, to = m.to));
    let verify = each(&|m, sum| format!("same {} {} {} || rollback verify-{}", m.to, m.sectors, sum, m.name));
    let blank = plan
        .blank
        .iter()
        .map(|(name, first, count)| {
            format!("dd if=/dev/zero of=$DISK bs={sector} seek={first} count={count} conv=notrunc 2>/dev/null || rollback {name}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "#!/system/bin/sh
D={dir}
DISK={disk}
mkdir $D/started 2>/dev/null || exit 0
put() {{ dd if=$D/$1.img of=$DISK bs={sector} seek=$2 conv=notrunc 2>/dev/null; }}
settle() {{ sync; echo 3 > /proc/sys/vm/drop_caches 2>/dev/null; true; }}
same() {{ [ \"$(dd if=$DISK bs={sector} skip=$1 count=$2 2>/dev/null | sha256sum | cut -c1-64)\" = \"$3\" ]; }}
rollback() {{
  echo \"WRION_FAILED $1\"
  ok=1
{restore}
  {sgdisk} --load-backup=$D/gpt-old.bin $DISK || ok=0
  settle
{restored}
  if [ $ok = 1 ]; then echo WRION_ROLLED_BACK; else echo WRION_BROKEN; fi
  exit 1
}}
echo WRION_BEGIN
{sgdisk} --load-backup=$D/gpt-new.bin $DISK || rollback gpt
{write}
{blank}
settle
{verify}
echo WRION_OK
"
    )
}

/// `df -k <目录>` 的可用空间（字节）。文件系统名很长时数字会换到下一行。
fn df_available(text: &str) -> Option<u64> {
    let body = text.trim().split_once('\n')?.1;
    let numbers: Vec<u64> = body.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    numbers.get(2).map(|kb| kb * 1024)
}

fn sha_in(text: &str) -> Option<String> {
    text.split_whitespace().find(|w| w.len() == 64 && w.bytes().all(|b| b.is_ascii_hexdigit())).map(|s| s.to_lowercase())
}

impl ExpandSession {
    fn remote_sha(&self, path: &str) -> Result<String> {
        let out = self.adb_shell(&format!("sha256sum {}", path), false)?;
        sha_in(&out).ok_or_else(|| anyhow!("无法在手机上计算校验值：{}。{}", out.trim(), UNTOUCHED))
    }

    fn push_checked(&self, local: &Path, remote: &str) -> Result<()> {
        self.adb_run(&["push", &local.display().to_string(), remote], false)?;
        if self.remote_sha(remote)? != crate::cloud::sha256_file(local)? {
            bail!("{} 传到手机后内容不一致，可能是数据线接触不良。{}", remote, UNTOUCHED);
        }
        Ok(())
    }

    fn pull_checked(&self, remote: &str, local: &Path) -> Result<String> {
        self.adb_run(&["pull", remote, &local.display().to_string()], false)?;
        let sum = self.remote_sha(remote)?;
        if crate::cloud::sha256_file(local)? != sum {
            bail!("{} 备份到电脑后内容不一致，可能是数据线接触不良。{}", remote, UNTOUCHED);
        }
        Ok(sum)
    }

    /// 升级分区布局。完成后手机停在 Bootloader，必须接着完整刷入官方线刷包。返回电脑上的备份目录。
    pub fn upgrade_layout(&mut self, source: &str, recovery: &RecoveryChoice) -> Result<PathBuf> {
        self.mark("检查分区表文件");
        let (data, device) = gpt::load(source)?;
        let table = gpt::parse_gpt_both(&data)?;

        self.ensure_recovery(recovery, false)?;
        if let Some(d) = device.as_deref().filter(|d| !self.is_device(d)) {
            bail!("机型不匹配：这份分区表属于 {}，手机是 {}。{}", d, self.device, UNTOUCHED);
        }
        self.init_sgdisk()?;

        self.mark("核对分区布局");
        let disk = self.cfg.disk.clone();
        let print = self.adb_shell(&format!("{} --print {}", self.sgdisk_cmd, disk), false)?;
        let sector = Regex::new(r"Sector size \(logical/physical\):\s*(\d+)")?
            .captures(&print)
            .and_then(|c| c[1].parse::<u64>().ok());
        if sector != Some(table.sector_bytes) {
            bail!("手机的扇区大小（{:?}）和官方分区表（{}）不同。{}", sector, table.sector_bytes, UNTOUCHED);
        }
        let sector = table.sector_bytes;
        let plan = gpt::plan_layout(&gpt::parse_sgdisk_print(&print), &table).map_err(|e| anyhow!("{}。{}", e, UNTOUCHED))?;
        for m in &plan.moves {
            self.logger.write(&format!("  搬移 {}：{} → {}（{} 扇区）", m.name, m.from, m.to, m.sectors));
        }

        self.mark("备份到电脑");
        let _ = self.adb_shell("umount -l /data; umount -l /metadata; umount -l /cache; sync", true);
        // 只能放在内存里：/data、/sdcard 在这次要重新划分的 userdata 上
        let tmp = self.remote_tmp_dir();
        if tmp != "/tmp" && tmp != "/dev" {
            bail!("这个 Recovery 没有可用的内存临时目录（/tmp），不能安全地升级布局。请换一个第三方 Recovery。{}", UNTOUCHED);
        }
        let dir = format!("{}/wrion-layout", tmp);
        self.adb_shell(&format!("rm -rf {d}; mkdir -p {d}", d = dir), false)?;
        let need = plan.moves.iter().map(|m| m.sectors * sector).sum::<u64>() + (16 << 20);
        let free = df_available(&self.adb_shell(&format!("df -k {}", dir), true)?);
        if free.is_none_or(|f| f < need) {
            bail!("手机的临时空间不够：需要 {} MB，可用 {:?} MB。{}", need >> 20, free.map(|f| f >> 20), UNTOUCHED);
        }

        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let backup = self.cfg.backup_dir.join(format!("{}-layout-upgrade-{}", self.device, stamp));
        std::fs::create_dir_all(&backup)?;
        self.export_gpt(&format!("{}/gpt-old.bin", dir), &disk)?;
        let old_gpt = backup.join("gpt-old.bin");
        self.pull_checked(&format!("{}/gpt-old.bin", dir), &old_gpt)?;
        let new_gpt = backup.join("gpt-new.bin");
        std::fs::write(&new_gpt, gpt::rebuild_backup(&std::fs::read(&old_gpt)?, &data).map_err(|e| anyhow!("{}。{}", e, UNTOUCHED))?)?;
        self.push_checked(&new_gpt, &format!("{}/gpt-new.bin", dir))?;

        let mut sums = Vec::new();
        for (i, m) in plan.moves.iter().enumerate() {
            self.detail(format!("备份 {}（{}/{}）", m.name, i + 1, plan.moves.len()));
            let remote = format!("{}/{}.img", dir, m.name);
            self.adb_shell(&format!("dd if={} of={} bs={} skip={} count={}", disk, remote, sector, m.from, m.sectors), false)?;
            let local = backup.join(format!("{}.img", m.name));
            sums.push(self.pull_checked(&remote, &local)?);
            if std::fs::metadata(&local)?.len() != m.sectors * sector {
                bail!("{} 没有完整读出。{}", m.name, UNTOUCHED);
            }
        }
        self.logger.write(&format!("要搬移的分区已备份到 {:?}，校验一致", backup));

        let script = backup.join("upgrade.sh");
        std::fs::write(&script, build_script(&dir, &disk, &self.sgdisk_cmd, sector, &plan, &sums))?;
        self.push_checked(&script, &format!("{}/run.sh", dir))?;

        self.mark("升级分区布局");
        self.run_script(&dir, &backup)?;

        let rows = gpt::parse_sgdisk_print(&self.adb_shell(&format!("{} --print {}", self.sgdisk_cmd, disk), false)?);
        let wrong: Vec<_> = table
            .parts
            .iter()
            .filter(|p| !rows.iter().any(|r| r.name == p.name && r.first == p.first && (r.last == p.last || p.name == "userdata")))
            .map(|p| p.name.as_str())
            .collect();
        if !wrong.is_empty() {
            bail!("分区表写入后核对不一致：{}。{}备份在 {}", wrong.join("、"), KEEP_ON, backup.display());
        }
        self.logger.write("新分区布局已写入，搬移的分区读回校验一致");

        self.mark("重启并核对");
        let after = |e: anyhow::Error| anyhow!("新布局已经写入并核对过，但重启到 Bootloader 后出了问题：{}\n让手机停在 Fastboot，不要重启进系统。备份在 {}", e, backup.display());
        self.enter_bootloader().map_err(after)?;
        if self.fb_var("unlocked").as_deref().and_then(crate::device::parse_unlocked) == Some(false) {
            bail!("升级布局后手机报告 Bootloader 已锁定。先不要刷入任何内容，也不要重启，把日志发给作者。备份在 {}", backup.display());
        }
        let size = |name: &str| self.fb_var(&format!("partition-size:{}", name)).and_then(|v| crate::device::parse_size(&v).ok()).filter(|v| *v > 0);
        gpt::check_written(TailSizes::read(size), &table, None).map_err(after)?;

        self.mark("清除数据");
        let ext = table.find("super_ext").map(|_| "super_ext");
        for part in ext.into_iter().chain(["metadata", "userdata"]) {
            let _ = self.fb_run(&["erase", part], true);
        }
        Ok(backup)
    }

    /// 在手机后台运行升级脚本并等结果。脚本不依赖 ADB 连接，断线重连后仍能读到结果。
    fn run_script(&self, dir: &str, backup: &Path) -> Result<()> {
        let start = format!(
            "cd {d}; if command -v setsid >/dev/null 2>&1; then setsid sh run.sh >run.log 2>&1 </dev/null & else sh run.sh >run.log 2>&1 </dev/null & fi; echo STARTED",
            d = dir
        );
        // 启动命令本身可能因为断线而报错，脚本是否在跑以日志为准
        let _ = self.adb_shell(&start, true);
        let began = Instant::now();
        let mut log = String::new();
        while began.elapsed() < SCRIPT_TIMEOUT {
            std::thread::sleep(Duration::from_secs(1));
            if let Ok(text) = self.adb_shell(&format!("cat {}/run.log", dir), true) {
                if text.contains("WRION_") {
                    log = text;
                }
            }
            if log.contains("WRION_OK") {
                return Ok(());
            }
            if log.contains("WRION_ROLLED_BACK") {
                bail!("升级布局没有成功，已自动退回原来的分区表，搬动过的分区也已还原。请完整刷入一次系统再开机，不要连续重试。\n{}", log.trim());
            }
            if log.contains("WRION_BROKEN") {
                bail!("升级布局失败，自动退回也没有全部成功。{}原来的分区表和数据备份在 {}\n{}", KEEP_ON, backup.display(), log.trim());
            }
            self.detail(format!("手机正在写入，已用 {} 秒，不要拔线", began.elapsed().as_secs()));
        }
        if log.is_empty() {
            bail!("没有读到升级脚本的结果，无法确认是否已经写入。{}备份在 {}", KEEP_ON, backup.display())
        }
        bail!("升级脚本超时。{}备份在 {}\n{}", KEEP_ON, backup.display(), log.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_shell_output() {
        let df = "Filesystem     1K-blocks  Used Available Use% Mounted on\ntmpfs            5800000 12000   5788000   1% /tmp\n";
        assert_eq!(df_available(df), Some(5788000 * 1024));
        assert_eq!(df_available("df: not found"), None);
        let sum = "a".repeat(64);
        assert_eq!(sha_in(&format!("{}  /tmp/x.img\n", sum)), Some(sum));
        assert_eq!(sha_in("sha256sum: not found"), None);
    }

    /// 生成在 Linux 上实跑脚本用的文件：`WRION_SCRIPT_OUT=<目录> cargo test --lib export_upgrade -- --ignored`
    #[test]
    #[ignore]
    fn export_upgrade_script() {
        let out = PathBuf::from(std::env::var("WRION_SCRIPT_OUT").unwrap());
        let old_backup = std::fs::read(out.join("gpt-old.bin")).unwrap();
        let table = gpt::parse_gpt_both(gpt::tests::HOUJI).unwrap();
        let old = gpt::parse_sgdisk_print(gpt::tests::OLD_LAYOUT);
        let plan = gpt::plan_layout(&old, &table).unwrap();
        std::fs::write(out.join("gpt-new.bin"), gpt::rebuild_backup(&old_backup, gpt::tests::HOUJI).unwrap()).unwrap();
        let sums: Vec<String> = plan.moves.iter().map(|m| crate::cloud::sha256_file(&out.join(format!("{}.img", m.name))).unwrap()).collect();
        std::fs::write(out.join("run.sh"), build_script("$PWD", "$PWD/disk.img", "sgdisk", 4096, &plan, &sums)).unwrap();
    }
}
