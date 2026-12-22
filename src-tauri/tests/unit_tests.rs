use tempfile::tempdir;
use wrion_flash_tool_lib::config::load_profile;
use wrion_flash_tool_lib::flash::{is_host_read_error, is_overflow_flash_error, logical_flash_size, needs_logical_resize};
use wrion_flash_tool_lib::package::{collect_required_paths, is_preserved_data_partition};
use wrion_flash_tool_lib::sdat2img::{parse_ranges, sdat2img};
use wrion_flash_tool_lib::sparse::{
    build_android_sparse_from_raw, build_wipe_super_image, extract_sparse_prefix,
};

const TEST_PROFILE: &str = r#"
[package]
author = "Wrion Team"
qq_group = "123456"
build_date = "2026-08-20"

[device]
codenames = ["shennong"]
display_name = "Test ROM"

[requirements]
minimum_super_bytes = 1000

[paths]
images = "images"
super = "super"
work = "work"
logs = "logs"
tools = "tools"

[stages]
firmware = [{ action = "flash", partition = "boot_ab", file = "boot.img" }]
boot_chain = []
final_data = []

[dynamic]
partitions = []

[options]
enable_root_menu = false
post_flash_id = false
"#;

#[test]
fn test_config_load_and_fields() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    std::fs::write(&profile_p, TEST_PROFILE).unwrap();

    let profile = load_profile(root, &profile_p).unwrap();
    assert_eq!(profile.author, "Wrion Team");
    assert_eq!(profile.qq_group, "123456");
    assert_eq!(profile.build_date, "2026-08-20");
    assert_eq!(profile.codenames, vec!["shennong"]);
    assert_eq!(profile.minimum_super_bytes, 1000);
    assert_eq!(profile.wipe_super_image, Some("super_empty_16g.img".to_string()));
    assert_eq!(profile.wipe_super_dat, None);
    assert!(!profile.enable_root_menu);
    assert!(!profile.post_flash_id);
}

/// 把一份配置写进临时刷机包并解析。
fn parse_profile_text(text: &str) -> wrion_flash_tool_lib::config::FlashProfile {
    let dir = tempdir().unwrap();
    let path = dir.path().join("flash_profile.toml");
    std::fs::write(&path, text).unwrap();
    load_profile(dir.path(), &path).unwrap()
}

/// docs/ 里的示例必须一直能被程序解析，字段的含义也要和文档一致。
#[test]
fn test_documented_example_profile() {
    let profile = parse_profile_text(include_str!("../../docs/examples/flash_profile.toml"));
    assert_eq!(profile.codenames, vec!["houji", "houjiin"]);
    assert_eq!(profile.notes.len(), 2);
    assert_eq!(profile.minimum_super_bytes, 16 << 30);
    assert_eq!(profile.anti_version_file.as_deref(), Some("anti_version.txt"));
    assert_eq!((profile.firmware.len(), profile.boot_chain.len()), (2, 10));
    assert_eq!(profile.wipe_super_image.as_deref(), Some("super_empty.img"));
    assert_eq!(profile.set_active_slot.as_deref(), Some("a"));
    assert!(!profile.flash_crc_lists);

    let required = collect_required_paths(&profile, false);
    for rel in [
        "images/super_empty.img",
        "images/firmware/modem.img",
        "images/super/system.new.dat",
        "images/super/system.transfer.list",
        "images/super/product.img",
    ] {
        assert!(required.iter().any(|p| p.ends_with(rel)), "缺少 {rel}");
    }
    assert!(!required.iter().any(|p| p.ends_with("images/super/product.transfer.list")));
}

/// docs/flash-profile.md 里的最小配置可以直接使用，默认值也与文档的表格一致。
#[test]
fn test_documented_minimal_profile() {
    let doc = include_str!("../../docs/flash-profile.md").replace("\r\n", "\n");
    let section = doc.split("## 最小配置").nth(1).expect("文档缺少“最小配置”");
    let toml = section.split("```toml\n").nth(1).and_then(|s| s.split("```").next()).expect("最小配置缺少 toml 代码块");
    let profile = parse_profile_text(toml);
    assert_eq!(profile.boot_chain.len(), 2);
    assert!(profile.dynamic_partitions.is_empty());

    assert_eq!(profile.slot_suffix, "_a");
    assert_eq!(profile.wipe_super_image.as_deref(), Some("super_empty_16g.img"));
    assert_eq!(profile.crc_list_file, "crclist.txt");
    assert_eq!(profile.sparse_crc_list_file, "sparsecrclist.txt");
    assert_eq!(profile.set_active_slot, None);
    assert_eq!((profile.confirmation_word.as_str(), profile.update_confirmation_word.as_str()), ("WIPE", "UPDATE"));
    assert!(profile.post_flash_id && profile.reboot_after_success);
    for (dir, name) in [
        (&profile.images_dir, "images"),
        (&profile.super_dir, "super"),
        (&profile.work_dir, "work"),
        (&profile.logs_dir, "logs"),
        (&profile.tools_dir, "tools"),
    ] {
        assert!(dir.ends_with(name), "{dir:?} 应为 {name}");
    }

    let exp = profile.expansion.expect("扩容始终可用");
    assert_eq!((exp.disk.as_str(), exp.super_part, exp.userdata_part), ("/dev/block/sda", 32, 33));
    assert_eq!(exp.target_bytes, 16 << 30);
    assert!(exp.backup_dir.ends_with("backup") && exp.sgdisk_dir.ends_with("tools/sgdisk-arm64"));
    assert_eq!(exp.remote_sgdisk_dir, "/tmp/wrion-sgdisk");
    assert_eq!((exp.confirm_word.as_str(), exp.restore_confirm_word.as_str()), ("EXPAND", "RESTORE"));
}

#[test]
fn test_config_haotian_builtin_expansion_partitions() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    // 小米 15 Pro 没写 [expansion] 时用内置分区号 33/34，而不是 14 系列的 32/33
    let content = TEST_PROFILE.replace("codenames = [\"shennong\"]", "codenames = [\"haotian\", \"pma110\"]");
    std::fs::write(&profile_p, content).unwrap();
    let exp = load_profile(root, &profile_p).unwrap().expansion.expect("haotian 应内置扩容");
    assert_eq!(exp.target_bytes, 16 * 1024 * 1024 * 1024);
    assert_eq!((exp.super_part, exp.userdata_part), (33, 34));
}

#[test]
fn test_config_dynamic_partition_img_format() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    let content = TEST_PROFILE.replace(
        "partitions = []\n",
        "partitions = [{ name = \"system\", format = \"img\", dat_bytes = 4096 }, { name = \"odm\", dat_bytes = 8192 }]\n",
    );
    std::fs::write(&profile_p, content).unwrap();
    let profile = load_profile(root, &profile_p).unwrap();
    let parts = &profile.dynamic_partitions;
    assert!(parts[0].raw_image);
    assert!(parts[0].data_file(&profile.super_dir).ends_with("system.img"));
    assert!(!parts[1].raw_image);
    assert!(parts[1].data_file(&profile.super_dir).ends_with("odm.new.dat"));

    let bad = TEST_PROFILE.replace(
        "partitions = []\n",
        "partitions = [{ name = \"system\", format = \"zip\", dat_bytes = 1 }]\n",
    );
    std::fs::write(&profile_p, bad).unwrap();
    assert!(load_profile(root, &profile_p).is_err());
}

#[test]
#[ignore = "需要本机的 haotian 测试包目录"]
fn haotian_local_img_package_validates() {
    let root = std::path::Path::new(r"E:\123pan\Downloads\Xiaomi15Pro_MiApps_ColorOS_16.0.10.501_PMA110-Beta3_updated");
    let profile = load_profile(root, &root.join("META-INF/com/android/flash_profile.toml")).unwrap();
    assert_eq!(profile.dynamic_partitions.len(), 8);
    assert!(profile.dynamic_partitions.iter().all(|p| p.raw_image));
    let exp = profile.expansion.clone().unwrap();
    assert_eq!((exp.super_part, exp.userdata_part), (33, 34));
    wrion_flash_tool_lib::package::validate_package(&profile, false).unwrap();
}

#[test]
fn test_config_builtin_expansion_and_id_defaults() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    // 没有 [expansion]、也没写 post_flash_id 的 shennong 包
    let content = TEST_PROFILE.replace("post_flash_id = false\n", "");
    std::fs::write(&profile_p, content).unwrap();

    let profile = load_profile(root, &profile_p).unwrap();
    assert!(profile.post_flash_id);
    let exp = profile.expansion.expect("shennong 应默认启用扩容");
    assert_eq!(exp.target_bytes, 16 * 1024 * 1024 * 1024);
    assert_eq!(exp.disk, "/dev/block/sda");
    assert_eq!((exp.super_part, exp.userdata_part), (32, 33));
    assert_eq!(exp.codenames, vec!["shennong"]);

    // enabled = false 对内置机型同样无效
    let content = format!("{}\n[expansion]\nenabled = false\n", TEST_PROFILE);
    std::fs::write(&profile_p, content).unwrap();
    assert!(load_profile(root, &profile_p).unwrap().expansion.is_some());

    // 非内置机型没有 [expansion] 时同样启用，目标为 minimum_super_bytes
    let content = TEST_PROFILE.replace("codenames = [\"shennong\"]", "codenames = [\"aurora\"]");
    std::fs::write(&profile_p, content).unwrap();
    let p = load_profile(root, &profile_p).unwrap();
    let exp = p.expansion.expect("未配置 [expansion] 也应可扩容");
    assert_eq!(exp.target_bytes, p.minimum_super_bytes);
    assert_eq!(exp.codenames, vec!["aurora"]);
}

#[test]
fn test_config_dat_only_wipe_super() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    let content = TEST_PROFILE.replace("[dynamic]\n", "[dynamic]\nwipe_super_dat = \"super_empty\"\n");
    std::fs::write(&profile_p, content).unwrap();

    let profile = load_profile(root, &profile_p).unwrap();
    assert_eq!(profile.wipe_super_image, None);
    assert_eq!(profile.wipe_super_dat, Some("super_empty".to_string()));
}

#[test]
fn test_config_invalid_date_rejected() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    let content = TEST_PROFILE.replace("2026-08-20", "2026/08/20");
    std::fs::write(&profile_p, content).unwrap();

    assert!(load_profile(root, &profile_p).is_err());
}

#[test]
fn test_config_path_traversal_rejected() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let profile_p = root.join("flash_profile.toml");
    let content = TEST_PROFILE.replace("file = \"boot.img\"", "file = \"../boot.img\"");
    std::fs::write(&profile_p, content).unwrap();

    assert!(load_profile(root, &profile_p).is_err());
}

#[test]
fn test_preserved_data_partitions() {
    for name in &["userdata", "userdata_a", "userdata_b", "userdata_ab", "metadata", "metadata_a", "metadata_b", "metadata_ab"] {
        assert!(is_preserved_data_partition(name), "{} should be preserved", name);
    }
    for name in &["boot_ab", "system_a", "vendor_a", "mi_ext_a", "misc"] {
        assert!(!is_preserved_data_partition(name), "{} should NOT be preserved", name);
    }
}

#[test]
fn test_dynamic_partition_size_guard() {
    assert!(needs_logical_resize(None, 12 * 1024 * 1024));
    assert!(needs_logical_resize(Some(8 * 1024 * 1024), 12 * 1024 * 1024));
    assert!(!needs_logical_resize(Some(16 * 1024 * 1024), 12 * 1024 * 1024));
    assert_eq!(logical_flash_size(12 * 1024 * 1024 + 1, None), 12 * 1024 * 1024 + 4096);
}

#[test]
fn test_overflow_error_detection() {
    assert!(is_overflow_flash_error("FAILED (remote: Value too large for defined data type)"));
    assert!(is_overflow_flash_error("EOVERFLOW"));
    assert!(!is_overflow_flash_error("FAILED (remote: Not enough space)"));
}

#[test]
fn test_parse_ranges() {
    let pairs = parse_ranges("2,0,1").unwrap();
    assert_eq!(pairs, vec![(0, 1)]);

    let pairs2 = parse_ranges("4,0,1,2,3").unwrap();
    assert_eq!(pairs2, vec![(0, 1), (2, 3)]);
}

#[test]
fn test_sdat2img_and_wipe_super() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let tf = root.join("super_empty.transfer.list");
    let dat = root.join("super_empty.new.dat");
    let raw = root.join("super_empty.raw.img");
    let wipe = root.join("wipe.img");

    std::fs::write(&tf, "4\n4\n0\n0\nnew 2,0,4\n").unwrap();
    let mut payload = vec![0u8; 16384];
    payload[4096..4100].copy_from_slice(b"gDla");
    payload[8192..8196].copy_from_slice(b"gDla");
    payload[12288..12292].copy_from_slice(b"0PLA");
    std::fs::write(&dat, &payload).unwrap();

    let sz = sdat2img(&tf, &dat, &raw, 4096, |_, _| {}).unwrap();
    assert_eq!(sz, 16384);

    let built = build_wipe_super_image(&raw, &wipe, 16 * 1024 * 1024).unwrap();
    assert!(built.is_file());
    let wipe_data = std::fs::read(&wipe).unwrap();
    assert_eq!(&wipe_data[0..4], b"gDla");
    assert_eq!(&wipe_data[4096..4100], b"gDla");
    assert_eq!(&wipe_data[8192..8196], b"0PLA");
}

#[test]
fn test_build_physical_super_sparse_from_raw_prefix() {
    let dir = tempdir().unwrap();
    let raw = dir.path().join("super.raw.img");
    let sparse = dir.path().join("super.sparse.img");
    let prefix = dir.path().join("prefix.img");
    let mut data = vec![0u8; 8192];
    data[4096..4100].copy_from_slice(b"gDla");
    std::fs::write(&raw, &data).unwrap();

    build_android_sparse_from_raw(&raw, 16384, &sparse, 16 * 1024 * 1024).unwrap();
    extract_sparse_prefix(&sparse, &prefix, 16384).unwrap();
    let restored = std::fs::read(&prefix).unwrap();
    assert_eq!(restored.len(), 16384);
    assert_eq!(&restored[4096..4100], b"gDla");
}

fn write_rom_zip(path: &std::path::Path, prefix: &str) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{prefix}META-INF/com/android/flash_profile.toml"), opts).unwrap();
    zip.write_all(b"[package]\nname = \"Test ROM\"\n[device]\ndisplay_name = \"Test Phone\"\ncodenames = [\"alpha\", \"beta\"]\n").unwrap();
    zip.add_directory(format!("{prefix}images/"), opts).unwrap();
    zip.start_file(format!("{prefix}images/boot.img"), opts).unwrap();
    zip.write_all(&[7u8; 300_000]).unwrap();
    zip.finish().unwrap();
}

#[test]
fn test_rom_zip_inspect_and_extract() {
    use wrion_flash_tool_lib::rompkg::{default_dest, extract_package, inspect_package};
    let dir = tempdir().unwrap();
    for prefix in ["", "Wrapped/"] {
        let zip_path = dir.path().join(format!("rom{}.zip", prefix.len()));
        write_rom_zip(&zip_path, prefix);

        let info = inspect_package(&zip_path).unwrap();
        assert_eq!(info.package_name, "Test ROM");
        assert_eq!(info.codenames, vec!["alpha", "beta"]);
        assert_eq!(info.file_count, 2);
        assert!(!info.already_extracted);

        let dest = default_dest(&zip_path);
        let root = extract_package(&zip_path, &dest, &mut |_| {}).unwrap();
        assert_eq!(std::fs::metadata(root.join("images/boot.img")).unwrap().len(), 300_000);
        assert!(root.join("META-INF/com/android/flash_profile.toml").is_file());
        assert!(inspect_package(&zip_path).unwrap().already_extracted);
        // 已完整解压时直接复用
        extract_package(&zip_path, &dest, &mut |_| panic!("不应重新解压")).unwrap();
    }
}

#[test]
fn test_rom_zip_rejects_foreign_dir_and_non_rom() {
    use wrion_flash_tool_lib::rompkg::{extract_package, inspect_package};
    let dir = tempdir().unwrap();
    let zip_path = dir.path().join("rom.zip");
    write_rom_zip(&zip_path, "");

    let foreign = dir.path().join("foreign");
    std::fs::create_dir(&foreign).unwrap();
    std::fs::write(foreign.join("keep.txt"), "x").unwrap();
    assert!(extract_package(&zip_path, &foreign, &mut |_| {}).is_err());
    assert!(foreign.join("keep.txt").is_file());

    let other = dir.path().join("other.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&other).unwrap());
    zip.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
    zip.finish().unwrap();
    assert!(inspect_package(&other).is_err());
}

fn test_expansion_cfg(backup_dir: &std::path::Path) -> wrion_flash_tool_lib::config::ExpansionConfig {
    wrion_flash_tool_lib::config::ExpansionConfig {
        enabled: true,
        codenames: vec!["alpha".into()],
        target_bytes: 1 << 30,
        disk: "/dev/block/sda".into(),
        super_part: 32,
        userdata_part: 33,
        backup_dir: backup_dir.to_path_buf(),
        sgdisk_dir: backup_dir.to_path_buf(),
        remote_sgdisk_dir: "/tmp/sg".into(),
        confirm_word: "EXPAND".into(),
        restore_confirm_word: "RESTORE".into(),
    }
}

const TEST_PLAN: &str = "disk=/dev/block/sda\ndevice=alpha\nsector_bytes=4096\nsuper_old=100-199\nsuper_new=100-299\nuserdata_old=200-999\nuserdata_new=300-999\n";

fn fake_gpt() -> Vec<u8> {
    let mut gpt = vec![0u8; 4096 * 3];
    gpt[4096..4104].copy_from_slice(b"EFI PART");
    gpt
}

#[test]
fn test_gpt_backup_zip_roundtrip_and_listing() {
    use wrion_flash_tool_lib::backup::{inspect_backup, list_backups, read_backup, write_backup_zip};
    let dir = tempdir().unwrap();
    let cfg = test_expansion_cfg(dir.path());

    let zip_path = dir.path().join("alpha-super-expand-20260101-120000.zip");
    write_backup_zip(&zip_path, &fake_gpt(), TEST_PLAN).unwrap();
    let info = inspect_backup(&zip_path, &cfg);
    assert!(info.supported, "{:?}", info.problems);
    assert_eq!(info.device.as_deref(), Some("alpha"));
    assert_eq!(info.super_old_bytes, Some(100 * 4096));
    assert_eq!(info.super_new_bytes, Some(200 * 4096));
    assert_eq!(read_backup(&zip_path).unwrap().gpt, fake_gpt());

    // 旧版目录备份也能识别
    let legacy = dir.path().join("alpha-super-expand-old");
    std::fs::create_dir(&legacy).unwrap();
    std::fs::write(legacy.join("gpt-sda-before.bin"), fake_gpt()).unwrap();
    std::fs::write(legacy.join("plan.txt"), TEST_PLAN).unwrap();
    assert!(inspect_backup(&legacy, &cfg).supported);

    let listed = list_backups(&cfg);
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|b| b.supported));

    // 无效 GPT 不会写出备份
    assert!(write_backup_zip(&dir.path().join("bad.zip"), &[0u8; 64], TEST_PLAN).is_err());
    assert!(!dir.path().join("bad.zip").exists());
}

#[test]
fn test_save_backup_copy_verifies_and_rejects_package_dirs() {
    use wrion_flash_tool_lib::backup::{save_backup_copy, write_backup_zip};
    let dir = tempdir().unwrap();
    let rom = dir.path().join("rom");
    let backup_dir = rom.join("backup");
    let safe = dir.path().join("safe");
    std::fs::create_dir_all(&backup_dir).unwrap();
    std::fs::create_dir_all(rom.join("images")).unwrap();
    std::fs::create_dir_all(&safe).unwrap();

    let zip_path = backup_dir.join("alpha-super-expand-20260101-120000.zip");
    write_backup_zip(&zip_path, &fake_gpt(), TEST_PLAN).unwrap();
    let forbidden = [rom.as_path(), backup_dir.as_path()];

    let copy = save_backup_copy(&zip_path, &safe, &forbidden).unwrap();
    assert_eq!(copy.file_name(), zip_path.file_name());
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&zip_path).unwrap());
    // 再存一次同一位置不报错
    assert!(save_backup_copy(&zip_path, &safe, &forbidden).is_ok());

    // 刷机包目录及其子目录都不允许
    assert!(save_backup_copy(&zip_path, &backup_dir, &forbidden).is_err());
    assert!(save_backup_copy(&zip_path, &rom.join("images"), &forbidden).is_err());
    // 源文件不存在
    assert!(save_backup_copy(&rom.join("missing.zip"), &safe, &forbidden).is_err());
}

#[test]
fn test_gpt_backup_rejects_mismatch() {
    use wrion_flash_tool_lib::backup::{inspect_backup, write_backup_zip};
    let dir = tempdir().unwrap();
    let cfg = test_expansion_cfg(dir.path());

    let other_device = dir.path().join("other.zip");
    write_backup_zip(&other_device, &fake_gpt(), &TEST_PLAN.replace("device=alpha", "device=gamma")).unwrap();
    let info = inspect_backup(&other_device, &cfg);
    assert!(!info.supported);
    assert!(info.problems.iter().any(|p| p.contains("gamma")));

    let other_disk = dir.path().join("disk.zip");
    write_backup_zip(&other_disk, &fake_gpt(), &TEST_PLAN.replace("/dev/block/sda", "/dev/block/sdb")).unwrap();
    assert!(!inspect_backup(&other_disk, &cfg).supported);

    // 普通 zip（ROM 包等）不是备份
    let rom = dir.path().join("rom.zip");
    write_rom_zip(&rom, "");
    assert!(!inspect_backup(&rom, &cfg).supported);
}

fn official_fixture(device: &str, name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/official").join(device).join(name);
    String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned()
}

#[test]
fn test_official_flash_all_parses_to_whitelisted_ops() {
    use wrion_flash_tool_lib::official::{flatten, parse_bat, touches_user_data, ScriptOp};
    let root = std::path::Path::new("R:/pkg");
    let ops = parse_bat(&official_fixture("shennong", "flash_all.bat"), root).unwrap();

    assert_eq!(ops[0], ScriptOp::CheckProduct(vec!["shennong".into(), "shennongpro".into()]));
    assert_eq!(ops.iter().filter(|op| matches!(op, ScriptOp::CheckProduct(_))).count(), 1);
    assert_eq!(ops.iter().filter(|op| **op == ScriptOp::CheckAnti).count(), 1);
    // crc 条件块里刷入两个 crc 列表
    let crc = ops.iter().find_map(|op| match op {
        ScriptOp::IfVar { name, expect, body } if name == "crc" => Some((expect.clone(), body.len())),
        _ => None,
    });
    assert_eq!(crc, Some(("1".to_string(), 2)));
    assert!(ops.iter().any(|op| matches!(op, ScriptOp::IfVar { name, expect, .. } if name == "partition-type:opcust" && expect == "raw")));
    assert!(ops.contains(&ScriptOp::Flash { partition: "super".into(), file: root.join("images/super.img") }));
    assert!(ops.contains(&ScriptOp::Flash { partition: "misc".into(), file: root.join("images/misc.img") }));
    assert_eq!(&ops[ops.len() - 2..], &[ScriptOp::SetActive("a".into()), ScriptOp::Reboot]);
    assert!(touches_user_data(&ops));
    assert!(flatten(&ops).len() > 50);

    let houji = parse_bat(&official_fixture("houji", "flash_all.bat"), root).unwrap();
    assert_eq!(houji[0], ScriptOp::CheckProduct(vec!["houji".into()]));
}

#[test]
fn test_official_keep_data_script_and_lock_refusal() {
    use wrion_flash_tool_lib::official::{parse_bat, touches_user_data};
    let root = std::path::Path::new("R:/pkg");
    for device in ["shennong", "houji"] {
        let keep = parse_bat(&official_fixture(device, "flash_all_except_storage.bat"), root).unwrap();
        assert!(!touches_user_data(&keep), "{device} except_storage 不应改写用户数据");
        let lock = parse_bat(&official_fixture(device, "flash_all_lock.bat"), root).unwrap_err();
        assert!(format!("{lock:#}").contains("锁定 Bootloader"), "{lock:#}");
    }
}

#[test]
fn test_official_parser_rejects_unknown_and_unsafe_lines() {
    use wrion_flash_tool_lib::official::parse_bat;
    let root = std::path::Path::new("R:/pkg");
    let base = "fastboot %* getvar product 2>&1 | findstr /r /c:\"^product: *alpha\" || exit /B 1\n";
    let cases = [
        "del /q C:\\Windows\\foo",
        "fastboot %* flash boot_ab %~dp0..\\evil.img || exit 1",
        "fastboot %* flash boot_ab C:\\evil.img || exit 1",
        "fastboot %* flashing lock",
        "fastboot %* oem unlock-go",
        "fastboot %* reboot bootloader",
        "fastboot -w",
    ];
    for line in cases {
        assert!(parse_bat(&format!("{base}{line}\n"), root).is_err(), "应拒绝：{line}");
    }
    // 没有机型校验的脚本不执行
    assert!(parse_bat("fastboot %* reboot\n", root).is_err());
    assert!(parse_bat(&format!("{base}fastboot %* reboot\n"), root).is_ok());
}

#[test]
fn test_official_package_loads_as_profile() {
    use wrion_flash_tool_lib::official::{flatten, load_official, parse_bat, ScriptOp};
    let dir = tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("images")).unwrap();
    for name in ["flash_all.bat", "flash_all_except_storage.bat", "misc.txt"] {
        std::fs::write(root.join(name), official_fixture("shennong", name)).unwrap();
    }
    std::fs::write(root.join("images/anti_version.txt"), "1").unwrap();
    // 只创建脚本引用到的文件（内容不重要）
    let ops = parse_bat(&official_fixture("shennong", "flash_all.bat"), root).unwrap();
    for op in flatten(&ops) {
        if let ScriptOp::Flash { file, .. } = op {
            std::fs::write(file, b"x").unwrap();
        }
    }

    let profile = load_official(root).unwrap();
    assert!(profile.is_official());
    assert_eq!(profile.codenames, vec!["shennong", "shennongpro"]);
    assert!(profile.package_name.contains("OS2.0.221.0.VNBCNXM"));
    assert_eq!(profile.build_date, "2025-09-28");
    assert_eq!(profile.minimum_super_bytes, 0);
    let info = profile.official.clone().unwrap();
    assert_eq!(info.clean_script.as_deref(), Some("flash_all.bat"));
    assert_eq!(info.keep_data_script.as_deref(), Some("flash_all_except_storage.bat"));
    assert!(profile.fastboot().is_file(), "内置 fastboot 应已释放：{:?}", profile.fastboot());

    // 缺文件时拒绝加载
    std::fs::remove_file(root.join("images/super.img")).unwrap();
    assert!(format!("{:#}", load_official(root).unwrap_err()).contains("super.img"));
}

#[cfg(windows)]
#[test]
fn test_embedded_platform_tools_are_complete() {
    let dir = wrion_flash_tool_lib::platform_tools::tools_dir().unwrap();
    // fastboot -w 需要同目录的 make_f2fs / mke2fs 生成 userdata 镜像
    for name in ["fastboot.exe", "adb.exe", "AdbWinApi.dll", "AdbWinUsbApi.dll", "make_f2fs.exe", "mke2fs.exe", "mke2fs.conf"] {
        assert!(dir.join(name).is_file(), "缺少 {name}：{dir:?}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn test_embedded_platform_tools_are_complete() {
    use std::os::unix::fs::PermissionsExt;
    let dir = wrion_flash_tool_lib::platform_tools::tools_dir().unwrap();
    // 释放到 ~/Library/Caches，不含空格
    assert!(dir.to_string_lossy().contains("Library/Caches/WrionFlashTool"), "{dir:?}");
    // make_f2fs 通过 @loader_path/lib64 加载 libc++.dylib
    for name in ["fastboot", "adb", "make_f2fs", "mke2fs", "mke2fs.conf", "lib64/libc++.dylib"] {
        assert!(dir.join(name).is_file(), "缺少 {name}：{dir:?}");
    }
    for name in ["fastboot", "adb", "make_f2fs", "mke2fs"] {
        let mode = std::fs::metadata(dir.join(name)).unwrap().permissions().mode();
        assert_eq!(mode & 0o755, 0o755, "{name} 没有执行权限");
    }
    // 释放出来的程序能直接运行（签名完好、依赖齐全）
    for (name, args) in [("fastboot", &["--version"][..]), ("adb", &["version"][..]), ("make_f2fs", &["-h"][..])] {
        let out = std::process::Command::new(dir.join(name)).args(args).output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!text.contains("Library not loaded") && !text.is_empty(), "{name} 无法运行：{text}");
    }
    let fastboot = std::process::Command::new(dir.join("fastboot")).arg("--version").output().unwrap();
    assert!(fastboot.status.success() && String::from_utf8_lossy(&fastboot.stdout).contains("fastboot version"));
}

#[test]
fn test_platform_dirs_and_driver_status() {
    use wrion_flash_tool_lib::platform_tools::{app_data_dir, exe};
    assert!(app_data_dir().ends_with("WrionFlashTool"));
    let status = wrion_flash_tool_lib::usb_driver::status();
    if cfg!(windows) {
        assert_eq!(exe("adb"), "adb.exe");
        assert!(status.needed);
    } else {
        assert_eq!(exe("adb"), "adb");
        // macOS / Linux 不需要驱动：界面不应提示安装
        assert!(!status.needed && status.installed && status.missing_devices.is_empty());
        assert!(wrion_flash_tool_lib::usb_driver::extract().is_err());
    }
    if cfg!(target_os = "macos") {
        assert!(app_data_dir().to_string_lossy().contains("Library/Application Support"));
    }
}

#[test]
fn test_df_output_parsing() {
    use wrion_flash_tool_lib::rompkg::parse_df_available;
    let text = "Filesystem     1024-blocks      Used Available Capacity  Mounted on\n/dev/disk3s5    971350180 612345678 312345678    67%    /System/Volumes/Data\n";
    assert_eq!(parse_df_available(text), Some(312345678 * 1024));
    assert_eq!(parse_df_available(""), None);
    assert_eq!(parse_df_available("Filesystem 1024-blocks Used Available\n"), None);
}

#[test]
fn test_raw_to_sparse_roundtrip() {
    use wrion_flash_tool_lib::sparse::{extract_sparse_prefix, raw_to_sparse, CHUNK_FILL, CHUNK_RAW, SPARSE_MAGIC};
    let dir = tempdir().unwrap();
    let raw = dir.path().join("system.raw.img");
    let sparse = dir.path().join("system.img");
    let back = dir.path().join("back.img");

    // 数据块、全零块、重复图案块交错，最后一块不满 4096 字节
    let mut data = Vec::new();
    data.extend((0..3 * 4096).map(|i| (i * 7 % 251) as u8));
    data.extend(std::iter::repeat(0u8).take(20 * 4096));
    data.extend(std::iter::repeat([0xde, 0xad, 0xbe, 0xef]).take(5 * 1024).flatten());
    data.extend((0..4096).map(|i| (i % 13) as u8));
    data.extend(std::iter::repeat(0u8).take(4096));
    data.extend((0..1000).map(|i| (i % 17) as u8));
    std::fs::write(&raw, &data).unwrap();

    let mut reports = 0;
    let size = raw_to_sparse(&raw, &sparse, |done, total| {
        assert!(done <= total);
        reports += 1;
    })
    .unwrap();
    assert!(reports >= 2);
    let bytes = std::fs::read(&sparse).unwrap();
    assert_eq!(size, bytes.len() as u64);
    // 全零和重复图案压成 FILL，sparse 文件明显小于原始镜像
    assert!(bytes.len() < data.len() / 3, "{} vs {}", bytes.len(), data.len());
    assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), SPARSE_MAGIC);
    let total_blocks = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    let chunks = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
    assert_eq!(total_blocks as usize, data.len().div_ceil(4096));
    // RAW(3) FILL0(20) FILL(5) RAW(1) FILL0(1) RAW(1，补零)
    assert_eq!(chunks, 6);
    let first_type = u16::from_le_bytes(bytes[28..30].try_into().unwrap());
    assert_eq!(first_type, CHUNK_RAW);
    let second_offset = 28 + 12 + 3 * 4096;
    assert_eq!(u16::from_le_bytes(bytes[second_offset..second_offset + 2].try_into().unwrap()), CHUNK_FILL);

    // 还原后与原始内容一致（末尾补零到整块）
    let written = extract_sparse_prefix(&sparse, &back, usize::MAX).unwrap();
    let mut expected = data.clone();
    expected.resize(data.len().div_ceil(4096) * 4096, 0);
    assert_eq!(written, expected.len());
    assert_eq!(std::fs::read(&back).unwrap(), expected);
}

#[cfg(windows)]
#[test]
fn test_usb_driver_extracts_signed_package_intact() {
    use wrion_flash_tool_lib::usb_driver::extract;
    let inf = extract().unwrap();
    let dir = inf.parent().unwrap();
    for name in ["android_winusb.inf", "android_winusb.cat", "amd64/WdfCoInstaller01009.dll", "amd64/winusbcoinstaller2.dll"] {
        assert!(dir.join(name).is_file(), "缺少 {name}");
    }
    // .cat 签名覆盖 .inf 原始字节：必须保留 CRLF，且声明了按接口类型匹配的 ADB / Fastboot
    let text = std::fs::read(&inf).unwrap();
    assert!(text.windows(2).any(|w| w == b"\r\n"));
    let text = String::from_utf8_lossy(&text);
    assert!(text.contains(r"USB\Class_FF&SubClass_42&Prot_01"));
    assert!(text.contains(r"USB\Class_FF&SubClass_42&Prot_03"));
}

/// 压缩后放进程序的工具，解压出来必须和 resources 里的原文件逐字节一致。
#[test]
fn test_embedded_archives_match_sources() {
    use wrion_flash_tool_lib::embedded::{Archive, PLATFORM_TOOLS, ROOT_TOOLS, SGDISK, USB_DRIVER};
    let resources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
    let check = |archive: &Archive, dir: &str| {
        for (name, data) in archive.unpack().unwrap() {
            let source = std::fs::read(resources.join(dir).join(name)).unwrap();
            assert!(data == source, "{dir}/{name} 与原文件不一致");
        }
    };
    check(&SGDISK, "sgdisk-arm64");
    if cfg!(windows) {
        check(&PLATFORM_TOOLS, "platform-tools");
        check(&ROOT_TOOLS, "root-tools");
        check(&USB_DRIVER, "usb-driver");
        // 只有 64 位版：不带 32 位驱动
        assert!(USB_DRIVER.files.iter().any(|(name, _)| name.starts_with("amd64/")));
        assert!(!USB_DRIVER.files.iter().any(|(name, _)| name.starts_with("i386/")));
        // Root 修补工具必须内置，不联网也能用
        for name in ["kernelsu/ksud.exe", "apatch/kptools.exe", "apatch/kpimg-android"] {
            assert!(ROOT_TOOLS.files.iter().any(|(n, _)| *n == name), "没有内置 {name}");
        }
    } else {
        assert!(USB_DRIVER.is_empty());
    }
    if cfg!(target_os = "macos") {
        check(&PLATFORM_TOOLS, "platform-tools-macos");
    }
}

#[test]
fn test_update_version_compare() {
    use wrion_flash_tool_lib::update::{evaluate, parse_version, Manifest};

    assert_eq!(parse_version("2.10.3"), Some((2, 10, 3)));
    assert_eq!(parse_version("v2.0.0"), Some((2, 0, 0)));
    assert_eq!(parse_version("2.0"), None);
    assert_eq!(parse_version("2.0.0.1"), None);
    assert_eq!(parse_version(""), None);

    let manifest = |version: &str, min: &str, url: &str| Manifest {
        version: version.into(),
        date: "2026-10-27".into(),
        notes: vec!["新功能".into()],
        download_url: url.into(),
        macos_download_url: String::new(),
        min_version: min.into(),
    };
    let url = "https://example.123pan.cn/s/abc";

    let info = evaluate(manifest("2.10.0", "", url), "2.9.0").unwrap();
    assert!(info.available && !info.required);
    let info = evaluate(manifest("2.0.0", "", url), "2.0.0").unwrap();
    assert!(!info.available);
    let info = evaluate(manifest("2.1.0", "2.1.0", url), "2.0.0").unwrap();
    assert!(info.available && info.required);
    let info = evaluate(manifest("2.1.0", "2.0.0", url), "2.0.0").unwrap();
    assert!(!info.required);
    assert!(evaluate(manifest("2.1.0", "", "http://example.com"), "2.0.0").is_err());
    assert!(evaluate(manifest("latest", "", url), "2.0.0").is_err());

    // 平台专属下载链接：macOS 优先使用 macos_download_url，缺省回退到 download_url
    use wrion_flash_tool_lib::update::evaluate_for_os;
    let mut multi = manifest("2.4.0", "", "https://flash.wwrrj.cn/downloads/WrionFlashTool-2.4.0.exe");
    multi.macos_download_url = "https://flash.wwrrj.cn/downloads/WrionFlashTool-2.4.0.dmg".into();
    assert_eq!(evaluate_for_os(multi.clone(), "2.3.2", true).unwrap().download_url, multi.macos_download_url);
    assert_eq!(evaluate_for_os(multi.clone(), "2.3.2", false).unwrap().download_url, multi.download_url);
    multi.macos_download_url = "http://insecure.example/app.dmg".into();
    assert!(evaluate_for_os(multi, "2.3.2", true).is_err());
}

#[test]
fn test_fastboot_activity_parsing() {
    use wrion_flash_tool_lib::device::parse_fastboot_activity;
    let mut chunk = None;

    // sparse 分块：发送中、发送完成、写入中、写入完成，进度依次前进
    let sending = parse_fastboot_activity("Sending sparse 'super' 3/12 (262140 KB)", &mut chunk).unwrap();
    assert_eq!(chunk, Some((3, 12)));
    assert!(sending.text.contains("super") && sending.text.contains("3/12") && sending.text.contains("255 MB"));
    let sent = parse_fastboot_activity("Sending sparse 'super' 3/12 (262140 KB)    OKAY [  6.531s]", &mut chunk).unwrap();
    let writing = parse_fastboot_activity("Writing 'super'", &mut chunk).unwrap();
    let written = parse_fastboot_activity("Writing 'super'                                    OKAY [  2.100s]", &mut chunk).unwrap();
    let fractions = [sending.fraction.unwrap(), sent.fraction.unwrap(), writing.fraction.unwrap(), written.fraction.unwrap()];
    assert!((fractions[0] - 2.0 / 12.0).abs() < 1e-9);
    assert!(fractions[0] < fractions[1] && fractions[1] <= fractions[2] && fractions[2] < fractions[3]);
    assert!((fractions[3] - 3.0 / 12.0).abs() < 1e-9);

    // 普通镜像只有一块
    let mut chunk = None;
    let boot = parse_fastboot_activity("Sending 'boot_a' (98304 KB)", &mut chunk).unwrap();
    assert_eq!((boot.fraction, chunk), (Some(0.0), Some((1, 1))));
    assert!(boot.text.contains("boot_a") && boot.text.contains("96 MB"));
    assert_eq!(parse_fastboot_activity("Writing 'boot_a'    OKAY [  0.4s]", &mut chunk).unwrap().fraction, Some(1.0));

    let waiting = parse_fastboot_activity("< waiting for any device >", &mut chunk).unwrap();
    assert!(waiting.waiting && waiting.fraction.is_none());
    assert!(parse_fastboot_activity("Erasing 'userdata'", &mut chunk).unwrap().text.contains("userdata"));
    assert!(parse_fastboot_activity("Finished. Total time: 12.3s", &mut chunk).is_none());
    assert!(parse_fastboot_activity("is-userspace: no", &mut chunk).is_none());
}

#[test]
fn test_fastboot_mode_and_device_list_parsing() {
    use wrion_flash_tool_lib::device::{mode_from_getvar, parse_fastboot_devices, parse_unlocked};
    assert_eq!(parse_unlocked("yes"), Some(true));
    assert_eq!(parse_unlocked("No"), Some(false));
    // 认不出的值按未知处理，不能误报成“未解锁”
    assert_eq!(parse_unlocked("unknown"), None);
    assert_eq!(mode_from_getvar(0, "is-userspace: yes\nFinished. Total time: 0.001s"), Some(true));
    assert_eq!(mode_from_getvar(0, "is-userspace: no"), Some(false));
    // 旧 bootloader 不认识这个变量：手机在线，按 bootloader 处理
    assert_eq!(mode_from_getvar(1, "getvar:is-userspace FAILED (remote: 'GetVar Variable Not found')"), Some(false));
    // 手机正在重启，传输层出错：还不能下结论
    assert_eq!(mode_from_getvar(1, "getvar:is-userspace FAILED (Status read failed (Too many links))"), None);
    assert_eq!(mode_from_getvar(-3, "< waiting for any device >"), None);

    assert_eq!(parse_fastboot_devices("abc123\tfastboot\nxyz 789\n\ndef456    fastboot\n"), vec!["abc123", "def456"]);
    assert!(parse_fastboot_devices("").is_empty());
}

#[test]
fn test_wipe_detection_and_recovery_message() {
    use wrion_flash_tool_lib::flash::{fastboot_wiped, recovery_wipe_message};
    let ok = "Erasing 'userdata'                                 OKAY [  0.512s]\nErase successful, but not automatically formatting.";
    assert!(fastboot_wiped(ok, "userdata"));
    assert!(!fastboot_wiped(ok, "metadata"));
    // fastboot -w 读不到分区类型时什么都不做，但仍然返回成功
    assert!(!fastboot_wiped("wipe task partition not found: userdata\nFinished. Total time: 0.002s", "userdata"));
    assert!(!fastboot_wiped("Erasing 'userdata'    FAILED (remote: 'Check device console.')", "userdata"));

    // bootloader message：command 在 0，recovery 参数在 64，总长 2048
    let msg = recovery_wipe_message();
    assert_eq!(msg.len(), 2048);
    assert_eq!(&msg[..14], b"boot-recovery\0");
    assert!(msg[14..64].iter().all(|b| *b == 0));
    assert_eq!(&msg[64..86], b"recovery\n--wipe_data\n\0");
    assert!(msg[86..].iter().all(|b| *b == 0));
}

#[test]
fn test_plain_path_detection() {
    use std::path::Path;
    use wrion_flash_tool_lib::platform_tools::{format_env, is_plain_path};
    assert!(is_plain_path(Path::new(r"C:\ProgramData\WrionFlashTool\format-tools")));
    assert!(is_plain_path(Path::new(r"C:\Program-Files(x86)\tools")));
    assert!(!is_plain_path(Path::new(r"C:\Users\Zhang San\AppData\Local\WrionFlashTool")));
    assert!(!is_plain_path(Path::new(r"C:\Users\张三\AppData\Local\Temp")));
    assert!(!is_plain_path(Path::new("")));

    // 路径本来就安全时不做任何替换
    let fastboot = Path::new("/opt/tools/fastboot.exe");
    if is_plain_path(&std::env::temp_dir()) {
        assert_eq!(format_env(fastboot), (fastboot.to_path_buf(), None));
    }
}

#[test]
fn test_official_progress_weights_follow_file_size() {
    use wrion_flash_tool_lib::official::{flatten, op_weights, parse_bat};
    let dir = tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/boot.img"), vec![0u8; 1024]).unwrap();
    std::fs::write(root.join("images/super.img"), vec![0u8; 64 * 1024 * 1024]).unwrap();
    let script = "fastboot %* getvar product 2>&1 | findstr /r /c:\"^product: *houji\" || exit /B 1\n\
                  fastboot %* flash boot_ab %~dp0images/boot.img\n\
                  fastboot %* flash super %~dp0images/super.img\n\
                  fastboot %* reboot\n";
    let ops = parse_bat(script, root).unwrap();
    let weights = op_weights(&ops);
    assert_eq!(weights.len(), flatten(&ops).len());
    // super 一条命令的权重远大于其他命令之和
    let super_weight = weights[2];
    assert!(super_weight > weights[0] + weights[1] + weights[3]);
    assert_eq!(weights[0], weights[3]);
}

#[cfg(unix)]
#[test]
fn test_process_runner_streams_lines_and_stops_waiting() {
    use std::cell::RefCell;
    use std::path::Path;
    use std::time::{Duration, Instant};
    use wrion_flash_tool_lib::device::{run_process_with, RunOptions, NO_DEVICE_CODE, TIMEOUT_CODE};

    // 输出按行实时回调，还没换行的片段也能拿到
    let seen = RefCell::new(Vec::new());
    let record = |line: &str| seen.borrow_mut().push(line.to_string());
    let res = run_process_with(
        Path::new("sh"),
        &["-c", "echo one; printf 'Sending x' >&2; sleep 0.5; echo ' OKAY' >&2; exit 3"],
        None,
        RunOptions { on_output: Some(&record), ..Default::default() },
    )
    .unwrap();
    assert_eq!(res.code, 3);
    assert_eq!(res.text, "one\nSending x OKAY");
    let seen = seen.into_inner();
    assert!(seen.contains(&"one".to_string()));
    assert!(seen.contains(&"Sending x".to_string()), "{seen:?}");
    assert!(seen.contains(&"Sending x OKAY".to_string()), "{seen:?}");

    // fastboot 找不到手机时会一直等：到时间就结束它，而不是卡死
    let start = Instant::now();
    let res = run_process_with(
        Path::new("sh"),
        &["-c", "echo '< waiting for any device >' >&2; sleep 30"],
        None,
        RunOptions { device_wait: Some(Duration::from_millis(300)), ..Default::default() },
    )
    .unwrap();
    assert_eq!(res.code, NO_DEVICE_CODE);
    assert!(start.elapsed() < Duration::from_secs(10));

    // 手机出现后继续输出，就不再算等待
    let res = run_process_with(
        Path::new("sh"),
        &["-c", "echo '< waiting for any device >' >&2; echo 'Sending boot' >&2; sleep 1; echo done"],
        None,
        RunOptions { device_wait: Some(Duration::from_millis(300)), ..Default::default() },
    )
    .unwrap();
    assert_eq!(res.code, 0);

    let start = Instant::now();
    let res = run_process_with(
        Path::new("sh"),
        &["-c", "sleep 30"],
        None,
        RunOptions { timeout: Some(Duration::from_millis(400)), ..Default::default() },
    )
    .unwrap();
    assert_eq!(res.code, TIMEOUT_CODE);
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn detects_broken_windows_exe() {
    use wrion_flash_tool_lib::package::is_valid_windows_exe;
    let dir = tempdir().unwrap();
    let empty = dir.path().join("empty.exe");
    std::fs::write(&empty, b"").unwrap();
    assert!(!is_valid_windows_exe(&empty));
    let garbage = dir.path().join("garbage.exe");
    std::fs::write(&garbage, vec![0u8; 4096]).unwrap();
    assert!(!is_valid_windows_exe(&garbage));
    assert!(!is_valid_windows_exe(&dir.path().join("missing.exe")));
    #[cfg(windows)]
    {
        let real = std::env::current_exe().unwrap();
        assert!(is_valid_windows_exe(&real));
    }
}

#[cfg(windows)]
#[test]
fn converts_chinese_paths_to_ascii_when_possible() {
    use wrion_flash_tool_lib::device::ascii_path_arg;
    let dir = tempdir().unwrap();
    let cn = dir.path().join("小米14 刷机");
    std::fs::create_dir_all(&cn).unwrap();
    let file = cn.join("a.img");
    std::fs::write(&file, b"x").unwrap();
    // 非路径参数原样保留
    assert_eq!(ascii_path_arg("flash"), "flash");
    assert_eq!(ascii_path_arg("/tmp/wrion-gpt-before.bin"), "/tmp/wrion-gpt-before.bin");
    for p in [file.clone(), cn.join("out.img")] {
        let converted = ascii_path_arg(&p.display().to_string());
        // 卷上关闭 8.3 短名时保持原路径；否则结果只含 ASCII 且指向同一位置
        if converted.is_ascii() {
            let back = std::path::Path::new(&converted);
            assert_eq!(back.parent().unwrap().canonicalize().unwrap(), cn.canonicalize().unwrap());
        } else {
            assert_eq!(converted, p.display().to_string());
        }
    }
}

#[test]
fn test_verify_sparse_image_reads_whole_file_and_rejects_damage() {
    use std::io::Write;
    use wrion_flash_tool_lib::sparse::{raw_to_sparse, verify_sparse_image};
    let dir = tempdir().unwrap();
    let raw = dir.path().join("part.raw.img");
    let sparse = dir.path().join("part.img");
    // 混合数据块、全零块和重复填充块，覆盖 RAW 与 FILL 两种 chunk
    let mut bytes = Vec::new();
    for i in 0..300u32 {
        let block: Vec<u8> = match i % 3 {
            0 => (0..4096u32).map(|b| ((b * 7 + i) % 251) as u8).collect(),
            1 => vec![0u8; 4096],
            _ => [0xAAu8, 0xBB, 0xCC, 0xDD].repeat(1024),
        };
        bytes.extend_from_slice(&block);
    }
    std::fs::File::create(&raw).unwrap().write_all(&bytes).unwrap();
    raw_to_sparse(&raw, &sparse, |_, _| {}).unwrap();

    let mut reports = 0;
    assert_eq!(verify_sparse_image(&sparse, |_, _| reports += 1).unwrap(), 300);
    assert!(reports >= 2);

    // 截断：fastboot 读到这里会报 Error reading sparse file，校验要先拦下并给出字节位置
    let full = std::fs::read(&sparse).unwrap();
    let truncated = dir.path().join("truncated.img");
    std::fs::write(&truncated, &full[..full.len() - 100]).unwrap();
    let err = format!("{:#}", verify_sparse_image(&truncated, |_, _| {}).unwrap_err());
    assert!(err.contains("字节处读取"), "{}", err);

    // chunk 类型被改坏
    let mut damaged = full.clone();
    damaged[28] = 0x00;
    damaged[29] = 0x00;
    let bad = dir.path().join("bad.img");
    std::fs::write(&bad, &damaged).unwrap();
    assert!(verify_sparse_image(&bad, |_, _| {}).is_err());

    // 末尾多出数据
    let mut extra = full.clone();
    extra.extend_from_slice(&[0u8; 16]);
    let tail = dir.path().join("tail.img");
    std::fs::write(&tail, &extra).unwrap();
    assert!(verify_sparse_image(&tail, |_, _| {}).is_err());
}

#[test]
fn test_host_read_error_is_told_apart_from_device_errors() {
    assert!(is_host_read_error("Sending sparse 'system_ext_a' 3/4 (262140 KB) FAILED (Error reading sparse file)
fastboot: error: Command failed"));
    assert!(is_host_read_error(r"fastboot: error: cannot load 'C:\work\system.img'"));
    assert!(!is_host_read_error("FAILED (remote: 'Not enough space to resize partition')"));
    assert!(!is_host_read_error("FAILED (remote: 'Could not open partition')"));
}

#[test]
fn test_find_and_resolve_flash_profile_cross_platform() {
    use wrion_flash_tool_lib::config::{find_rom_root, resolve_profile_path, DEFAULT_PROFILE_REL};
    let dir = tempdir().unwrap();
    let root = dir.path().join("rom_pkg");
    let profile = root.join(DEFAULT_PROFILE_REL);
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    std::fs::write(&profile, "schema = 1\n").unwrap();
    let sub = root.join("images");
    std::fs::create_dir_all(&sub).unwrap();

    // 无论传入 ROM 根目录还是子目录，在 macOS / Linux / Windows 上都能定位 flash_profile.toml
    assert_eq!(find_rom_root(Some(&root)).unwrap(), root);
    assert_eq!(find_rom_root(Some(&sub)).unwrap(), root);
    let (resolved_root, resolved_profile) = resolve_profile_path(Some(&root), None).unwrap();
    assert_eq!(resolved_root, root.canonicalize().unwrap());
    assert_eq!(resolved_profile, profile.canonicalize().unwrap());
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn test_embedded_macos_root_tools_are_runnable() {
    use std::process::Command;
    use wrion_flash_tool_lib::platform_tools::{root_tool, root_tools_dir};
    let ksud = root_tool("kernelsu/ksud").unwrap();
    let kptools = root_tool("apatch/kptools").unwrap();
    let kpimg = root_tools_dir().unwrap().join("apatch").join("kpimg-android");
    assert!(ksud.is_file());
    assert!(kptools.is_file());
    assert!(kpimg.is_file());

    let out = Command::new(&ksud).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("ksud"));

    let out = Command::new(&kptools).arg("-v").output().unwrap();
    assert!(out.status.success());
    assert!(!out.stdout.is_empty());
}

#[test]
fn test_fastboot_progress_records() {
    use wrion_flash_tool_lib::device::{
        is_progress_record, parse_progress_record, transfer_fraction, SpeedMeter, TransferRecord,
    };

    let record = parse_progress_record("FASTBOOT_PROGRESS 1048576 268435456 250").unwrap();
    assert_eq!(record, TransferRecord { sent: 1048576, total: 268435456, elapsed_ms: 250 });
    assert!(is_progress_record("FASTBOOT_PROGRESS 0 10 0"));
    // 残缺或不合理的记录不解析
    assert!(parse_progress_record("FASTBOOT_PROGRESS 1048576 2684").is_none());
    assert!(parse_progress_record("FASTBOOT_PROGRESS 20 10 5").is_none());
    assert!(parse_progress_record("FASTBOOT_PROGRESS 0 0 5").is_none());
    assert!(parse_progress_record("FASTBOOT_PROGRESSX 1 2 3").is_none());
    assert!(parse_progress_record("Sending 'boot' (100 KB)").is_none());

    // 第 3/12 块发送一半：前两块完成，加上本块发送份额（60%）的一半
    let half = TransferRecord { sent: 50, total: 100, elapsed_ms: 1000 };
    assert!((transfer_fraction(Some((3, 12)), &half) - (2.0 + 0.3) / 12.0).abs() < 1e-9);
    assert!((transfer_fraction(None, &half) - 0.3).abs() < 1e-9);

    // 速度：40 MB/s 匀速发送
    let mut meter = SpeedMeter::default();
    let mb = 1_000_000u64;
    assert_eq!(meter.update(&TransferRecord { sent: 0, total: 400 * mb, elapsed_ms: 0 }), None);
    assert_eq!(meter.update(&TransferRecord { sent: 8 * mb, total: 400 * mb, elapsed_ms: 200 }), None);
    let speed = meter.update(&TransferRecord { sent: 40 * mb, total: 400 * mb, elapsed_ms: 1000 }).unwrap();
    assert!((speed - 40.0 * mb as f64).abs() < 1.0);
    // 新的一块从 0 开始：清空样本，但先沿用上一块的速度
    assert_eq!(meter.update(&TransferRecord { sent: 0, total: 400 * mb, elapsed_ms: 0 }), Some(speed));
    let slower = meter.update(&TransferRecord { sent: 10 * mb, total: 400 * mb, elapsed_ms: 1000 }).unwrap();
    assert!((slower - 10.0 * mb as f64).abs() < 1.0);
}

#[test]
fn test_img2simg_progress_records() {
    use wrion_flash_tool_lib::device::{
        is_progress_record, parse_img2simg_record, parse_progress_record, DetailKind, DetailProgress, ProgressMeter,
        TransferRecord,
    };

    let (kind, record) = parse_img2simg_record("IMG2SIMG_PROGRESS scan 4194304 5368709120 120").unwrap();
    assert_eq!(kind, DetailKind::Scan);
    assert_eq!(record, TransferRecord { sent: 4194304, total: 5368709120, elapsed_ms: 120 });
    let (kind, record) = parse_img2simg_record("IMG2SIMG_PROGRESS write 1677737984 1677737984 4100\r").unwrap();
    assert_eq!(kind, DetailKind::Pack);
    assert_eq!(record.sent, record.total);
    // 未知阶段、数字不全、超过总量的记录不解析；两种工具的记录互不混淆
    assert!(parse_img2simg_record("IMG2SIMG_PROGRESS read 1 2 3").is_none());
    assert!(parse_img2simg_record("IMG2SIMG_PROGRESS scan 1 2").is_none());
    assert!(parse_img2simg_record("IMG2SIMG_PROGRESS scan 3 2 1").is_none());
    assert!(parse_img2simg_record("FASTBOOT_PROGRESS 1 2 3").is_none());
    assert!(parse_progress_record("IMG2SIMG_PROGRESS scan 1 2 3").is_none());
    // 两种记录都不进日志
    assert!(is_progress_record("IMG2SIMG_PROGRESS write 0 10 0"));
    assert!(is_progress_record("FASTBOOT_PROGRESS 0 10 0"));
    assert!(!is_progress_record("img2simg: done"));

    // 剩余时间按当前速度推算
    let detail = DetailProgress::from_record(
        DetailKind::Send,
        &TransferRecord { sent: 30, total: 100, elapsed_ms: 1000 },
        Some(10.0),
    );
    assert_eq!(detail.eta_secs, Some(7.0));
    assert!(DetailProgress::from_record(DetailKind::Send, &TransferRecord { sent: 1, total: 2, elapsed_ms: 0 }, None)
        .eta_secs
        .is_none());

    // 只报告“已处理 / 总量”的步骤：超过总量时截断，总量为 0 时不除零
    let mut meter = ProgressMeter::new(DetailKind::Verify);
    let sample = meter.sample(150, 100);
    assert_eq!((sample.kind, sample.done, sample.total), (DetailKind::Verify, 100, 100));
    let empty = meter.sample(0, 0);
    assert_eq!((empty.done, empty.total), (0, 1));
}

#[test]
fn test_parse_logical_partitions() {
    use wrion_flash_tool_lib::flash::parse_logical_partitions;

    let out = "(bootloader) is-logical:system_a:yes\n(bootloader) is-logical:boot_a:no\n\
               (bootloader) partition-size:system_a:0x114B00000\n(bootloader) is-logical:vendor_b-cow:yes\n\
               (bootloader) is-logical:system_a:yes\nall: \nFinished. Total time: 0.050s\n";
    assert_eq!(parse_logical_partitions(out), Some(vec!["system_a".to_string(), "vendor_b-cow".to_string()]));
    // 刚刷过空 super：只有物理分区，返回空列表（不是读不到）
    assert_eq!(parse_logical_partitions("(bootloader) is-logical:boot_a:no\n"), Some(vec![]));
    // 没有任何 is-logical 项：读不到列表，调用方要退回逐个删除
    assert_eq!(parse_logical_partitions("getvar:all FAILED (remote: 'unknown command')"), None);
}

/// 把 sparse 镜像展开，和 `raw` 逐字节比较（DONT_CARE 按全零比较）。返回第一个不同的字节位置。
fn sparse_mismatch(sparse: &std::path::Path, raw: &mut impl std::io::Read, raw_len: u64) -> Option<u64> {
    use byteorder::{LittleEndian, ReadBytesExt};
    use std::io::Read;
    let mut f = std::io::BufReader::with_capacity(4 << 20, std::fs::File::open(sparse).unwrap());
    assert_eq!(f.read_u32::<LittleEndian>().unwrap(), 0xED26FF3A);
    f.read_u32::<LittleEndian>().unwrap();
    let file_hdr = f.read_u16::<LittleEndian>().unwrap() as usize;
    let chunk_hdr = f.read_u16::<LittleEndian>().unwrap() as usize;
    let blk = f.read_u32::<LittleEndian>().unwrap() as u64;
    let total_blks = f.read_u32::<LittleEndian>().unwrap() as u64;
    let chunks = f.read_u32::<LittleEndian>().unwrap();
    f.read_u32::<LittleEndian>().unwrap();
    std::io::copy(&mut (&mut f).take((file_hdr - 28) as u64), &mut std::io::sink()).unwrap();
    assert_eq!(total_blks * blk, raw_len, "sparse 展开后的长度");
    let mut pos = 0u64;
    let mut a = vec![0u8; 1 << 20];
    let mut b = vec![0u8; 1 << 20];
    for _ in 0..chunks {
        let kind = f.read_u16::<LittleEndian>().unwrap();
        f.read_u16::<LittleEndian>().unwrap();
        let n = f.read_u32::<LittleEndian>().unwrap() as u64 * blk;
        f.read_u32::<LittleEndian>().unwrap();
        std::io::copy(&mut (&mut f).take((chunk_hdr - 12) as u64), &mut std::io::sink()).unwrap();
        let fill = match kind {
            0xCAC1 => None,
            0xCAC2 => { let mut v = [0u8; 4]; f.read_exact(&mut v).unwrap(); Some(v) }
            0xCAC3 => Some([0u8; 4]),
            0xCAC4 => { f.read_u32::<LittleEndian>().unwrap(); continue; }
            other => panic!("chunk 类型 {:#x}", other),
        };
        let mut left = n;
        while left > 0 {
            let k = left.min(a.len() as u64) as usize;
            match fill {
                None => f.read_exact(&mut a[..k]).unwrap(),
                Some(v) => a[..k].chunks_exact_mut(4).for_each(|w| w.copy_from_slice(&v)),
            }
            raw.read_exact(&mut b[..k]).unwrap();
            if a[..k] != b[..k] {
                let i = a[..k].iter().zip(&b[..k]).position(|(x, y)| x != y).unwrap();
                return Some(pos + i as u64);
            }
            pos += k as u64;
            left -= k as u64;
        }
    }
    assert_eq!(pos, raw_len);
    None
}

#[test]
fn test_dat_stream_matches_sdat2img() {
    use std::io::Read;
    use wrion_flash_tool_lib::sdat2img::{parse_transfer_list, DatImageReader};
    use wrion_flash_tool_lib::sparse::write_sparse;

    let dir = tempdir().unwrap();
    let root = dir.path();
    let tf = root.join("p.transfer.list");
    let dat = root.join("p.new.dat");
    // 乱序的 new 区间、区间之间的空洞、不写数据的 erase/zero 命令
    std::fs::write(&tf, "4\n40\n0\n0\nerase 2,0,40\nnew 4,20,23,2,5\nzero 2,30,32\nnew 2,8,12\nnew 2,36,37\n").unwrap();
    let blocks = 3 + 3 + 4 + 1;
    let mut payload = Vec::new();
    for i in 0..blocks {
        let mut block = vec![0u8; 4096];
        match i % 4 {
            0 => block.iter_mut().enumerate().for_each(|(j, b)| *b = (j * 7 + i * 13) as u8),
            1 => {}                                                                     // 数据里的全零块
            2 => block.chunks_exact_mut(4).for_each(|w| w.copy_from_slice(b"\xAA\x55\x01\x02")), // 重复图案
            _ => block[100] = 1,
        }
        payload.extend_from_slice(&block);
    }
    std::fs::write(&dat, &payload).unwrap();

    let raw = root.join("p.raw.img");
    let raw_len = sdat2img(&tf, &dat, &raw, 4096, |_, _| {}).unwrap();
    let expected = std::fs::read(&raw).unwrap();
    let list = parse_transfer_list(&tf).unwrap();

    // 虚拟原始镜像与 sdat2img 的输出逐字节相同；更长时多出的部分为零
    let padded = raw_len + 3 * 4096;
    let mut streamed = Vec::new();
    DatImageReader::open(&list, &dat, 4096, padded).unwrap().read_to_end(&mut streamed).unwrap();
    assert_eq!(&streamed[..raw_len as usize], &expected[..]);
    assert!(streamed[raw_len as usize..].iter().all(|&b| b == 0));
    assert_eq!(streamed.len() as u64, padded);

    // 直接写成的 sparse 展开后与原始镜像相同
    let sparse = root.join("p.sparse.img");
    write_sparse(DatImageReader::open(&list, &dat, 4096, raw_len).unwrap(), raw_len, &sparse, |_, _| Ok(())).unwrap();
    assert_eq!(sparse_mismatch(&sparse, &mut &expected[..], raw_len), None);

    // 取消：进度回调返回错误时停止
    let cancelled = write_sparse(DatImageReader::open(&list, &dat, 4096, raw_len).unwrap(), raw_len, &sparse, |_, _| {
        anyhow::bail!("已取消")
    });
    assert!(cancelled.is_err());

    // new.dat 不够长、区间重叠都要报错（调用方会退回先还原原始镜像的做法）
    std::fs::write(root.join("short.new.dat"), &payload[..4096]).unwrap();
    assert!(DatImageReader::open(&list, &root.join("short.new.dat"), 4096, raw_len).is_err());
    std::fs::write(root.join("o.transfer.list"), "4\n10\n0\n0\nnew 4,0,4,2,6\n").unwrap();
    let overlap = parse_transfer_list(&root.join("o.transfer.list")).unwrap();
    assert!(DatImageReader::open(&overlap, &dat, 4096, 40960).is_err());
}

/// 用真实刷机包对照：直接转换的 sparse 和 “sdat2img + 刷机包里的 img2simg” 的 sparse 展开后都与原始镜像相同。
/// `WRION_TEST_PKG` 指定刷机包目录，`WRION_TEST_PARTS` 指定分区（逗号分隔），`WRION_TEST_WORK` 指定工作目录。
#[test]
#[ignore = "需要本机的刷机包目录"]
fn package_dat_stream_matches_img2simg() {
    use std::time::Instant;
    use wrion_flash_tool_lib::sdat2img::{parse_transfer_list, DatImageReader};
    use wrion_flash_tool_lib::sparse::write_sparse;

    let pkg = std::path::PathBuf::from(std::env::var("WRION_TEST_PKG").expect("WRION_TEST_PKG"));
    let parts = std::env::var("WRION_TEST_PARTS").unwrap_or_else(|_| "mi_ext,vendor_dlkm,system_dlkm".into());
    let work = std::path::PathBuf::from(std::env::var("WRION_TEST_WORK").expect("WRION_TEST_WORK"));
    std::fs::create_dir_all(&work).unwrap();
    let img2simg = pkg.join("tools").join("img2simg.exe");
    for name in parts.split(',') {
        let tf = pkg.join("images/super").join(format!("{}.transfer.list", name));
        let dat = pkg.join("images/super").join(format!("{}.new.dat", name));
        let raw = work.join(format!("{}.raw.img", name));
        let old = work.join(format!("{}.img2simg.img", name));
        let new = work.join(format!("{}.stream.img", name));

        let t = Instant::now();
        let raw_len = sdat2img(&tf, &dat, &raw, 4096, |_, _| {}).unwrap();
        let t_restore = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let status = std::process::Command::new(&img2simg).arg(&raw).arg(&old).output().unwrap();
        assert!(status.status.success(), "img2simg 失败");
        let t_img2simg = t.elapsed().as_secs_f64();

        let t = Instant::now();
        let list = parse_transfer_list(&tf).unwrap();
        write_sparse(DatImageReader::open(&list, &dat, 4096, raw_len).unwrap(), raw_len, &new, |_, _| Ok(())).unwrap();
        let t_stream = t.elapsed().as_secs_f64();

        let open_raw = || std::io::BufReader::with_capacity(4 << 20, std::fs::File::open(&raw).unwrap());
        assert_eq!(sparse_mismatch(&new, &mut open_raw(), raw_len), None, "{} 直接转换的内容不一致", name);
        assert_eq!(sparse_mismatch(&old, &mut open_raw(), raw_len), None, "{} img2simg 的内容不一致", name);
        println!(
            "{}: 原始 {} 字节；旧流程 还原 {:.1}s + img2simg {:.1}s = {:.1}s（sparse {} 字节）；直接转换 {:.1}s（sparse {} 字节）",
            name,
            raw_len,
            t_restore,
            t_img2simg,
            t_restore + t_img2simg,
            old.metadata().unwrap().len(),
            t_stream,
            new.metadata().unwrap().len()
        );
        for f in [&raw, &old, &new] {
            let _ = std::fs::remove_file(f);
        }
    }
}
