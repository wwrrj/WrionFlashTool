//! 除了 Tauri 自己的构建步骤，还把内置工具按组压缩后放进程序（见 src/embedded.rs）。

use std::collections::hash_map::DefaultHasher;
use std::fmt::Write as _;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// 一组一起压缩的文件：(释放后的相对路径, resources 下的源文件)。
struct Group {
    name: &'static str,
    files: Vec<(&'static str, String)>,
}

fn group(name: &'static str, dir: &str, files: &[&'static str]) -> Group {
    Group { name, files: files.iter().map(|f| (*f, format!("{dir}/{f}"))).collect() }
}

/// 按目标系统（不是编译用的电脑）选择要内置的文件。
fn groups(os: &str, arch: &str) -> Vec<Group> {
    let platform_tools = match os {
        // platform-tools 36.0.1（Windows）。其中 fastboot.exe 是 tools/fastboot 里自编译的
        // 37.0.1 改版：设置 FASTBOOT_PROGRESS=1 时额外输出逐字节发送进度，其余行为与官方一致
        // （32 位，与官方 AdbWinApi.dll 配套）。
        "windows" => group("PLATFORM_TOOLS", "platform-tools", &[
            "fastboot.exe",
            "adb.exe",
            "AdbWinApi.dll",
            "AdbWinUsbApi.dll",
            "libwinpthread-1.dll",
            "make_f2fs.exe",
            "make_f2fs_casefold.exe",
            "mke2fs.exe",
            "mke2fs.conf",
            "NOTICE.txt",
            "source.properties",
        ]),
        // platform-tools 37.0.1（macOS，x86_64 + arm64 通用二进制，带 Google 签名）。
        // make_f2fs 通过 @loader_path/lib64 加载 libc++.dylib，所以要保持目录结构。
        "macos" => group("PLATFORM_TOOLS", "platform-tools-macos", &[
            "fastboot",
            "adb",
            "make_f2fs",
            "make_f2fs_casefold",
            "mke2fs",
            "mke2fs.conf",
            "lib64/libc++.dylib",
            "NOTICE.txt",
            "source.properties",
        ]),
        _ => group("PLATFORM_TOOLS", "", &[]),
    };

    // kpimg 是给手机内核用的，与电脑系统无关；ksud / kptools 只有下面这些系统有内置版本，
    // 其余系统需要用户放一份本机版本（上游 0.13.9 未提供 macOS x86_64 的 kptools）。
    let mut root = vec![("apatch/kpimg-android", "root-tools/apatch/kpimg-android")];
    match (os, arch) {
        ("windows", _) => root.extend([
            ("kernelsu/ksud.exe", "root-tools/kernelsu/ksud.exe"),
            ("apatch/kptools.exe", "root-tools/apatch/kptools.exe"),
            ("apatch/msys-2.0.dll", "root-tools/apatch/msys-2.0.dll"),
            ("apatch/msys-z.dll", "root-tools/apatch/msys-z.dll"),
        ]),
        ("macos", "aarch64") => root.extend([
            ("kernelsu/ksud", "root-tools-macos/kernelsu/ksud-aarch64"),
            ("apatch/kptools", "root-tools-macos/apatch/kptools"),
        ]),
        ("macos", "x86_64") => root.push(("kernelsu/ksud", "root-tools-macos/kernelsu/ksud-x86_64")),
        _ => {}
    }

    // 只有 Windows 需要 USB 驱动。本工具只有 64 位版，所以只带 amd64 的文件；
    // .inf 和 .cat 保持原始字节，签名不受影响。
    let usb_driver: &[&'static str] = if os == "windows" {
        &[
            "android_winusb.inf",
            "android_winusb.cat",
            "source.properties",
            "amd64/WdfCoInstaller01009.dll",
            "amd64/winusbcoinstaller2.dll",
            "amd64/WUDFUpdate_01009.dll",
            "amd64/NOTICE.txt",
        ]
    } else {
        &[]
    };

    vec![
        platform_tools,
        Group { name: "ROOT_TOOLS", files: root.into_iter().map(|(name, src)| (name, src.to_string())).collect() },
        // 运行在手机上，与电脑系统无关
        group("SGDISK", "sgdisk-arm64", &["sgdisk", "libc++.so", "libext2_uuid.so"]),
        group("USB_DRIVER", "usb-driver", usb_driver),
    ]
}

/// 压缩一组文件，返回写进 embedded.rs 的声明。内容没变时沿用上次的结果（压缩要十几秒）。
fn pack(group: &Group, out: &Path) -> String {
    let mut sizes = String::new();
    let mut raw = Vec::new();
    for (name, source) in &group.files {
        let path = Path::new("resources").join(source);
        let data = fs::read(&path).unwrap_or_else(|e| panic!("无法读取 {}：{e}", path.display()));
        write!(sizes, "({name:?}, {}), ", data.len()).unwrap();
        raw.extend(data);
    }
    let file = format!("{}.br", group.name.to_lowercase());
    let (archive, stamp) = (out.join(&file), out.join(format!("{file}.stamp")));
    let mut hasher = DefaultHasher::new();
    raw.hash(&mut hasher);
    let key = format!("{:x}", hasher.finish());
    if !archive.is_file() || fs::read_to_string(&stamp).ok().as_deref() != Some(&key) {
        let params = brotli::enc::BrotliEncoderParams {
            quality: 11,
            lgwin: 24,
            size_hint: raw.len(),
            ..Default::default()
        };
        let mut packed = Vec::new();
        brotli::BrotliCompress(&mut raw.as_slice(), &mut packed, &params).expect("压缩内置工具失败");
        fs::write(&archive, packed).unwrap();
        fs::write(&stamp, key).unwrap();
    }
    format!(
        "pub static {}: Archive = Archive {{ files: &[{sizes}], packed: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file}\")) }};\n",
        group.name
    )
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let groups = groups(&os, &arch);
    let code: String = std::thread::scope(|s| {
        let jobs: Vec<_> = groups.iter().map(|g| s.spawn(|| pack(g, &out))).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    fs::write(out.join("embedded.rs"), code).unwrap();

    tauri_build::build()
}
