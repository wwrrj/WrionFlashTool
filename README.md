# WrionFlashTool

面向 Windows 与 macOS 的 Android 刷机工具，基于 Rust、Tauri 2、React 和 TypeScript 构建。

WrionFlashTool 读取 ROM 包中的刷机配置，组织设备检查、分区写入与日志记录。支持 FlashProfile 刷机包（配置驱动）和小米官方线刷目录，并提供 ID 补丁、Root 镜像及动态分区处理入口。

## 功能

- **刷机向导**：选择 ROM、连接设备、核对计划、执行刷入并查看结果。
- **完整线刷与保留数据更新**：根据包内配置和脚本提供可用操作。
- **ROM 解压**：读取 ZIP 或已解压目录，支持复用已有结果与中断恢复。
- **独立工具**：刷入 ID 补丁、Root 镜像，以及配置启用的 Super 扩容与恢复。
- **设备支持**：内嵌对应系统的 platform-tools；Windows 上检测缺失的 Android USB 驱动并提供安装入口（macOS 无需驱动）。
- **日志**：记录设备命令、处理阶段和分区转换进度。

完整线刷会清除数据。使用前应解锁 Bootloader、备份资料，并确认刷机包支持当前机型。工具拒绝执行锁定 Bootloader 的命令。

## 使用

1. 启动桌面程序，选择 ROM ZIP 或已解压目录。
2. 用 USB 连接设备，点“检查手机”。工具读取机型、Bootloader 解锁状态、分区容量与防回滚版本，不写入任何内容；此时可随时选择“先不刷了”，让手机重启回原系统。
3. 选择“第一次装这个系统”（完整线刷，清空数据）或“已经在用，只想升级”（保留数据更新），按需调整高级选项。
4. 按提示确认后开始刷入，等待完成并查看日志。

刷入完成后的自动重启以界面选项为准。ID 补丁和 Super 扩容也可从独立工具入口操作；未由当前配置启用的功能不会提供执行入口。

### FlashProfile 刷机包

程序查找 `META-INF/com/android/flash_profile.toml`，据此确定设备匹配、镜像映射、操作选项与所需工具。也可将程序放在已解压的 ROM 根目录运行。

```text
ROM/
├── META-INF/com/android/flash_profile.toml
├── images/
└── tools/
```

固件布局与可用操作以实际配置为准。完整的外部 platform-tools 可放在程序旁的 `tools/platform-tools/` 或 `platform-tools/`；否则使用内嵌版本。

### 小米官方线刷包

选择包含 `flash_all.bat` 和 `images/` 的已解压目录。程序解析受支持的脚本语句，执行机型与防回滚检查、条件分支和刷写操作，不直接运行 BAT。

完整线刷对应 `flash_all.bat`；保留数据更新对应 `flash_all_except_storage.bat`。若更新脚本仍改写用户数据分区，则不提供保留数据选项。未知语句、包外路径和锁定命令会导致处理失败。

### Super 扩容与恢复

扩容默认使用刷机包内置的 Recovery；包内是官方 Recovery（没有 root 权限的 ADB）时，可改选第三方镜像或手机上已装好的 Recovery。扩容前备份 GPT，备份校验通过后才修改分区。super / userdata 的分区编号按手机上的分区名查找。

恢复官方分区表有两种方式：

- **扩容前的备份**：经 Recovery 写回，写入前核对磁盘、机型和其余分区的位置，完成后检查分区范围。
- **官方分区表**：在 Fastboot 下执行 `flash partition:0`，使用官方包 `images/gpt_both0.bin`（也可选择含有它的 zip），不需要备份和 Recovery。小米 14（houji）已内置。选到 `gpt_both4.bin`、`gpt_main0.bin` 等同套文件时，自动改用同一文件夹里的 `gpt_both0.bin`。

写入官方分区表前逐个核对手机的分区大小：

- `super` 之前的分区一致，只有尾部（`super` / `super_ext` / `userdata`）不同：直接在 Fastboot 下写入。
- 前面的分区也不同（旧版布局升级到新版）：提示用户升级布局。工具在有 root 的 Recovery 里把 `devinfo` 等要换位置的分区备份到电脑，由手机上的脚本一次完成写分区表、搬数据和读回校验，失败时自动退回。
- 手机的分区在官方表里不存在或变小（选了更旧的分区表）：拒绝写入。

只处理 LUN 0，其他 `gpt_both1`–`gpt_both5` 对应引导、固件和基带，扩容不会改动，也不会刷入。恢复后必须完整刷入官方线刷包才能开机。

### 数据线检测

- 检查手机时用 `fastboot stage` 试传约 100 MB 数据，只到手机内存，不写分区。中途断开会拦下，低于 8 MB/s 或忽快忽慢会提醒。
- 连接手机页面上，一分钟内断开两次会提醒接触不良。
- 刷入时传输持续低于 8 MB/s 会提醒不要碰手机；传输断开的报错会直接说明是数据线问题。

### 机型核对

第三方系统会改掉系统属性和 Fastbootd 报告的机型。工具以 Bootloader 的 `getvar product` 为准；开机状态读取 `ro.boot.hardware.sku`，其次是 odm / vendor 属性，对不上时重启到 Bootloader 再核对。

## 从源码构建

Windows 构建需要 Windows 10 或更高版本、WebView2 Runtime，以及：

- Rust stable，使用 MSVC 工具链。
- Visual Studio 2022 Build Tools，包含 C++ 工具集和 Windows SDK。
- Node.js 与 pnpm。
- Tauri 2 CLI。

```powershell
git clone https://github.com/wwrrj/WrionFlashTool.git
cd WrionFlashTool
pnpm --dir frontend install --frozen-lockfile
cargo install tauri-cli --version '^2' --locked
./build.ps1
```

脚本先构建前端，再编译 Tauri Release 程序，将主程序复制到 `dist/` 和仓库根目录，并输出实际文件名。发布构建内嵌前端、platform-tools、Root 修补工具和 USB 驱动；这些工具由 `build.rs` 压缩后放进程序，首次用到时才解压到本机缓存目录。发布版按体积优化，编译需要几分钟，日常开发用 `cargo tauri dev`。

### macOS

需要 macOS 11 或更高版本、Xcode Command Line Tools、Rust stable、Node.js 与 pnpm、Tauri 2 CLI。

```bash
pnpm --dir frontend install --frozen-lockfile
cargo install tauri-cli --version '^2' --locked
./build-macos.sh              # 当前架构
./build-macos.sh --universal  # Apple Silicon + Intel，需先 rustup target add x86_64-apple-darwin aarch64-apple-darwin
```

产物为 `dist/WrionFlashTool.app` 和 dmg。应用未签名时，首次打开需在 Finder 中右键选择“打开”。

与 Windows 版的差异：

- 内嵌 macOS 版 platform-tools（`src-tauri/resources/platform-tools-macos/`，通用二进制），释放到 `~/Library/Caches/WrionFlashTool`。
- 不需要 USB 驱动，界面不显示驱动相关内容。
- 刷机包 `tools/` 中的 `img2simg.exe` 是 Windows 程序，macOS 上改用内置的 sparse 转换，无需 img2simg 与 cygwin1.dll。
- Root 修补工具：Apple Silicon macOS 已内置原生 `ksud`（KernelSU）和 `kptools`（APatch），开箱即用；Intel macOS 已内置 `ksud`，如需使用 APatch 请将本机版 `kptools` 放到 `~/Library/Application Support/WrionFlashTool/root-tools/apatch/kptools`。
- 应用图标使用 Apple Icon Composer 分层格式（`src-tauri/icons/AppIcon.icon`），支持 macOS Liquid Glass 阴影分层与外观自适应；安装 Xcode 时 `build-macos.sh` 会自动通过 `xcrun actool` 编译 `Assets.car` 和 `AppIcon.icns`。
- 刷入期间通过系统自带的 `caffeinate` 阻止睡眠。

内嵌工具是源码构建输入，位于 `src-tauri/resources/`，须保留原始字节及随附的许可声明。构建产物、依赖缓存和 ROM 数据不进入版本控制。

## 开发与验证

单独预览前端：

```powershell
pnpm --dir frontend dev
```

启动桌面开发模式：

```powershell
cd src-tauri
cargo tauri dev
```

从仓库根目录运行构建与测试：

```powershell
pnpm --dir frontend build
pnpm --dir frontend lint
cargo test --manifest-path src-tauri/Cargo.toml --locked
```

浏览器预览使用演示数据。真实设备识别、USB 驱动安装和刷入行为需要在桌面程序中分别验证。

## 目录

| 路径 | 内容 |
| --- | --- |
| `frontend/src/` | 向导页面、交互组件、状态与事件订阅 |
| `src-tauri/src/` | 设备、配置、刷写、分区处理与 Tauri 命令 |
| `src-tauri/resources/` | 内嵌 platform-tools（Windows / macOS）、Root 修补工具、sgdisk 与 USB 驱动（仅 64 位） |
| `src-tauri/tests/` | Rust 测试与官方脚本夹具 |
| `build.ps1` | Windows Release 构建入口 |
| `build-macos.sh` | macOS 应用构建入口 |

界面开发见 [前端说明](frontend/README.md)。ROM 构建与方案维护分别由 [WrionTools](https://github.com/wwrrj/WrionTools) 和 [WrionSchemes](https://github.com/wwrrj/WrionSchemes) 负责。

报告问题时请包含程序版本、操作系统及版本、设备代号、包格式、所选操作、复现步骤和相关日志。提交日志前移除设备序列号与私人数据。
