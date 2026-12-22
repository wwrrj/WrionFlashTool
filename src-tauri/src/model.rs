//! 识别手机的真实机型。
//!
//! 刷了 ColorOS 等第三方系统后，`ro.product.device`、fastbootd 报告的 product 都可能变成别的机型
//! （fastbootd 运行在系统的 ramdisk 里，读的就是系统属性），不能据此判定“机型不匹配”。
//! 可信的来源只有 Bootloader：
//! - bootloader 模式下的 `getvar product`；
//! - 开机后由 Bootloader 传入的 `ro.boot.*hardware.sku`。

use anyhow::{anyhow, bail, Result};

use crate::device::DeviceSession;

/// Bootloader 传给系统的机型，第三方系统改不掉。
const BOOT_PROPS: &[&str] = &["ro.boot.hardware.sku", "ro.boot.product.hardware.sku"];

/// 系统镜像里的机型。第三方系统通常只改 system / product，odm、vendor 往往保留原厂值，
/// 但也有连 vendor 一起改的（例如 ColorOS 的 OP61BDL1），所以只作为补充。
const IMAGE_PROPS: &[&str] = &[
    "ro.product.odm.device",
    "ro.product.vendor_dlkm.device",
    "ro.product.vendor.device",
    "ro.product.board",
    "ro.product.device",
];

/// 一次读出所有机型属性的 shell 命令，每行 `属性名=值`。
pub fn probe_command() -> String {
    let props: Vec<&str> = BOOT_PROPS.iter().chain(IMAGE_PROPS).copied().collect();
    format!("for p in {}; do echo \"$p=$(getprop $p)\"; done", props.join(" "))
}

/// 从手机属性里得到的机型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropModel {
    /// 与刷机包支持的机型一致
    Match(String),
    /// 与刷机包对不上。可能是换了系统，也可能真的是别的手机，要到 Bootloader 里核对
    Unsure(String),
    /// 读不到任何机型属性
    Unknown,
}

impl PropModel {
    pub fn name(&self) -> Option<&str> {
        match self {
            PropModel::Match(s) | PropModel::Unsure(s) => Some(s),
            PropModel::Unknown => None,
        }
    }
}

/// 解析 [`probe_command`] 的输出。有 Bootloader 传入的机型时只看它，否则依次看系统镜像里的属性。
pub fn resolve_props(output: &str, codenames: &[String]) -> PropModel {
    let value_of = |prop: &str| {
        output.lines().find_map(|line| {
            let (key, value) = line.trim().split_once('=')?;
            (key == prop && !value.trim().is_empty()).then(|| value.trim().to_string())
        })
    };
    for group in [BOOT_PROPS, IMAGE_PROPS] {
        let values: Vec<String> = group.iter().filter_map(|p| value_of(p)).collect();
        if let Some(hit) = values.iter().find(|v| codenames.contains(v)) {
            return PropModel::Match(hit.clone());
        }
        if let Some(first) = values.into_iter().next() {
            return PropModel::Unsure(first);
        }
    }
    PropModel::Unknown
}

pub fn mismatch_message(product: &str, codenames: &[String]) -> String {
    format!("机型不匹配：手机的 Bootloader 报告机型为 {}，这个刷机包支持：{}", product, codenames.join(", "))
}

fn read_product(session: &DeviceSession) -> Result<String> {
    session.getvar("product", false)?.ok_or_else(|| anyhow!("无法读取机型 product 代号"))
}

/// 核对已选中的手机（fastboot 或 fastbootd）是否在 `codenames` 里，返回机型代号。
///
/// fastbootd 报告的机型会被第三方系统改掉：对不上时重启到 bootloader 再核对一次，以 bootloader 为准。
/// 因此返回后手机可能已经从 fastbootd 切换到 bootloader。
pub fn confirm_model(session: &DeviceSession, codenames: &[String]) -> Result<String> {
    let product = read_product(session)?;
    if codenames.contains(&product) {
        return Ok(product);
    }
    let userspace = session.getvar("is-userspace", true)?.is_some_and(|v| v.eq_ignore_ascii_case("yes"));
    if !userspace || session.dry_run {
        bail!("{}", mismatch_message(&product, codenames));
    }
    session.logger.write(&format!(
        "[机型] 当前系统的 Fastbootd 报告机型为 {}，与刷机包不一致；第三方系统会修改这个值，正在重启到 Bootloader 核对真实机型…",
        product
    ));
    session.run_fastboot(&["reboot", "bootloader"], Some("重启到 bootloader 核对机型"), false)?;
    session.wait_for_mode(false, 90)?;
    let real = read_product(session)?;
    if !codenames.contains(&real) {
        bail!("{}", mismatch_message(&real, codenames));
    }
    session.logger.write(&format!("[机型] Bootloader 确认机型为 {}，继续", real));
    Ok(real)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bootloader_model_wins_over_ported_system_props() {
        // 真机 ColorOS：system / vendor 都变成了 OPPO 的代号，sku 和 odm 仍是原厂
        let out = "ro.boot.hardware.sku=shennong\nro.boot.product.hardware.sku=shennong\nro.product.odm.device=shennong\nro.product.vendor_dlkm.device=shennong\nro.product.vendor.device=OP61BDL1\nro.product.board=pineapple\nro.product.device=PLK110\r\n";
        assert_eq!(resolve_props(out, &names(&["shennong", "shennongpro"])), PropModel::Match("shennong".into()));
        // 别的手机把系统属性改成包支持的代号，也不能算匹配
        let fake = "ro.boot.hardware.sku=houji\nro.product.odm.device=shennong\nro.product.device=shennong\n";
        assert_eq!(resolve_props(fake, &names(&["shennong"])), PropModel::Unsure("houji".into()));
    }

    #[test]
    fn falls_back_to_vendor_and_odm() {
        let out = "ro.boot.hardware.sku=\nro.boot.product.hardware.sku=\nro.product.odm.device=\nro.product.vendor.device=houji\nro.product.device=PJZ110\n";
        assert_eq!(resolve_props(out, &names(&["houji"])), PropModel::Match("houji".into()));
        assert_eq!(resolve_props("ro.product.device=PJZ110", &names(&["houji"])), PropModel::Unsure("PJZ110".into()));
        assert_eq!(resolve_props("", &names(&["houji"])), PropModel::Unknown);
    }
}
