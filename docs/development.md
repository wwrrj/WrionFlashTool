# 开发说明

WrionFlashTool 用 Rust、Tauri 2、React 和 TypeScript 编写。Rust 后端负责设备通信、分区处理和刷写，前端负责向导界面。

- [从源码构建](#从源码构建)
- [开发与测试](#开发与测试)
- [目录](#目录)
- [工作方式](#工作方式)

## 从源码构建

### Windows

需要 64 位 Windows 10 或更高版本、WebView2 Runtime，以及：

- Rust stable，使用 MSVC 工具链
- Visual Studio 2022 Build Tools，包含 C++ 工具集和 Windows SDK
- Node.js 与 pnpm
- Tauri 2 CLI

```powershell
git clone https://github.com/wwrrj/WrionFlashTool.git
cd WrionFlashTool
pnpm --dir frontend install --frozen-lockfile
cargo install tauri-cli --version '^2' --locked
./build.ps1
```

产物是 `dist/WrionFlashTool.exe`，同时复制一份到仓库根目录。

### macOS

需要 macOS 11 或更高版本、Xcode Command Line Tools、Rust stable、Node.js 与 pnpm、Tauri 2 CLI。

```bash
pnpm --dir frontend install --frozen-lockfile
cargo install tauri-cli --version '^2' --locked
./build-macos.sh              # 当前架构
./build-macos.sh --universal  # Apple Silicon + Intel，需先 rustup target add x86_64-apple-darwin aarch64-apple-darwin
```

产物为 `dist/WrionFlashTool.app` 和 dmg。macOS 的图标源文件是 `src-tauri/icons/AppIcon.icon`；安装了 Xcode 时，脚本会用 `xcrun actool` 编译它。

### 图标

Windows 图标的源文件是 `src-tauri/icons/icon.svg`（大于 64 px）和 `icon-small.svg`（64 px 及以下），`icon.ico` 和各个 PNG 由它们生成。

### 内嵌工具

platform-tools、Root 修补工具、sgdisk 和 USB 驱动位于 `src-tauri/resources/`，须保留原始字节及随附的许可声明。`build.rs` 把它们压缩后放进程序，首次用到时解压到本机缓存目录。

发布版按体积优化，编译需要几分钟，日常开发请用 `cargo tauri dev`。

## 开发与测试

| 用途 | 命令 |
| --- | --- |
| 在浏览器里预览界面（演示数据） | `pnpm --dir frontend dev` |
| 启动桌面开发模式 | 在 `src-tauri` 目录运行 `cargo tauri dev` |
| 构建前端 | `pnpm --dir frontend build` |
| 检查前端代码 | `pnpm --dir frontend lint` |
| 运行后端测试 | `cargo test --manifest-path src-tauri/Cargo.toml --locked` |

后端测试会解析[配置示例](examples/flash_profile.toml)和[接入说明](flash-profile.md)里的最小配置。修改配置格式时，请同步更新这两份文件。

真实设备识别、USB 驱动安装和刷入无法在浏览器预览里验证，需要在桌面程序中测试。

## 目录

| 路径 | 内容 |
| --- | --- |
| `docs/` | 刷机包接入说明、配置示例和本文 |
| `frontend/src/` | 向导页面、交互组件、状态与事件订阅 |
| `src-tauri/src/` | 设备、配置、刷写、分区处理与 Tauri 命令 |
| `src-tauri/resources/` | 内嵌的工具和驱动 |
| `src-tauri/tests/` | Rust 测试与官方脚本夹具 |
| `build.ps1` / `build-macos.sh` | Windows / macOS 构建入口 |

界面开发另见[前端说明](../frontend/README.md)。

## 工作方式

### 刷机包

- **FlashProfile 刷机包**：由 `META-INF/com/android/flash_profile.toml` 描述，格式见[接入说明](flash-profile.md)。
- **小米官方线刷包**：解析 `flash_all.bat`（清空数据）和 `flash_all_except_storage.bat`（保留数据）中受支持的语句，不直接运行 BAT。未知语句、包外路径和锁定命令会导致处理失败。保留数据的脚本如果仍改写用户数据分区，就不提供这个选项。

程序放在已解压的刷机包里运行时，会自动打开这个刷机包。

### 外部工具

- **fastboot / adb**：优先使用程序旁的 `tools/platform-tools/` 或 `platform-tools/`（须是完整的 platform-tools），否则使用内嵌版本。
- **Root 修补工具**：Windows 和 Apple Silicon 版已内置。Intel Mac 只内置 `ksud`；使用 APatch 需要把本机版 `kptools` 放到 `~/Library/Application Support/WrionFlashTool/root-tools/apatch/kptools`。

### 联网

程序从 `flash.wwrrj.cn` 获取更新信息和云端方案。云端方案由项目维护者发布，按配置文件的 SHA-256 匹配，用于修正已经发布的刷机包；内容经过签名校验，公钥是 `src-tauri/keys/flash-profile.pub`。

### 机型核对

第三方系统会改掉系统属性和 Fastbootd 报告的机型。工具以 Bootloader 的 `getvar product` 为准；开机状态下先读取 `ro.boot.hardware.sku`，再读取 odm、vendor 等属性，对不上时重启到 Bootloader 再核对。

### 数据线检测

- 检查手机时用 `fastboot stage` 试传约 100 MB 数据，只到手机内存，不写分区。中途断开会拦下，低于 8 MB/s 或忽快忽慢会提醒。
- 在“连接手机”页面，一分钟内断开两次会提醒接触不良。
- 刷入时传输持续低于 8 MB/s 会提醒不要碰手机；传输断开时，报错会直接说明是数据线问题。

### Super 扩容与恢复

扩容在带 root 权限 ADB 的 Recovery 里进行。默认使用刷机包里的 Recovery，也可以选择第三方镜像或手机上已装好的 Recovery。修改分区前先备份 GPT，备份校验通过才继续。super 和 userdata 的分区编号按手机上的分区名查找。

恢复官方分区表有两种方式：

- **扩容前的备份**：经 Recovery 写回。写入前核对磁盘、机型和其余分区的位置，完成后检查分区范围。
- **官方分区表**：在 Fastboot 下执行 `flash partition:0`，使用官方包的 `images/gpt_both0.bin`（也可以选择含有它的 zip），不需要备份和 Recovery。小米 14（houji）已内置。选到 `gpt_both4.bin`、`gpt_main0.bin` 等同套文件时，自动改用同一文件夹里的 `gpt_both0.bin`。

写入官方分区表前，会逐个核对手机的分区大小：

- `super` 之前的分区一致，只有尾部（`super`、`super_ext`、`userdata`）不同：直接在 Fastboot 下写入。
- 前面的分区也不同（旧版布局升级到新版）：提示用户升级布局。工具在有 root 的 Recovery 里把 `devinfo` 等要换位置的分区备份到电脑，由手机上的脚本一次完成写分区表、搬数据和读回校验，失败时自动退回。
- 手机的分区在官方表里不存在或变小（选了更旧的分区表）：拒绝写入。

只处理 LUN 0。其他 `gpt_both1` 至 `gpt_both5` 对应引导、固件和基带，扩容不会改动，也不会刷入。恢复后必须完整刷入官方线刷包才能开机。
