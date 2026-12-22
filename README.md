# WrionFlashTool

给安卓手机刷系统的图形化工具，支持 Windows 和 macOS。选好刷机包、连上手机，按界面提示一步步操作即可，不需要输入命令。

[下载最新版](https://github.com/wwrrj/WrionFlashTool/releases/latest) · [官网](https://flash.wwrrj.cn/) · [问题反馈](https://github.com/wwrrj/WrionFlashTool/issues) · [刷机包接入说明](docs/flash-profile.md)

> [!WARNING]
> 刷机有风险。“完整线刷”会清空手机里的全部数据，开始前请把照片、聊天记录等重要资料备份到电脑或云端。

## 能做什么

- **刷入系统**：可以清空数据全新安装，也可以保留数据升级。
- **刷入前检查**：核对机型、解锁状态、系统分区容量和防回滚版本，不符合就停下，不会写入。
- **两种刷机包**：带 `flash_profile.toml` 的刷机包，以及小米官方线刷包。
- **自带所需工具**：不用另外安装 ADB / Fastboot；Windows 上缺少手机驱动时会引导安装。
- **其他工具**：Root 修补刷入、ID 补丁、读取主板 ID、Super 扩容与恢复。

工具不会执行锁定 Bootloader 的操作。

## 下载与运行

在[下载页](https://github.com/wwrrj/WrionFlashTool/releases/latest)选择对应的文件：

| 电脑 | 文件 | 系统要求 |
| --- | --- | --- |
| Windows | `windows-x64.exe` | 64 位 Windows 10 或更高版本 |
| Mac（M 系列芯片） | `macos-arm64.dmg` | macOS 11 或更高版本 |
| Mac（Intel 芯片） | `macos-x64.dmg` | macOS 11 或更高版本 |

Windows 版不用安装，双击即可运行。同一页面的 `SHA256SUMS.txt` 可用来核对文件是否下载完整。

本说明对应仓库里的最新代码。数据线检测、直接恢复官方分区表等功能在 2.4.0 之后加入，要等下一个版本发布才能在下载版里使用。

## 开始之前

- **手机已解锁 Bootloader**。没有解锁的手机会拒绝写入，请先按厂商的官方流程解锁；解锁本身也会清空数据。
- **刷机包适用于你的机型**。工具会核对，但下载时仍要看清楚。
- **资料已备份**，手机电量在 50% 以上。
- **用一根可靠的数据线**，直接插在电脑上，不经过扩展坞。
- **电脑接上电源**，磁盘留出足够空间，刷机包解压后通常有十几 GB。

## 使用方法

1. **选择刷机包**：把刷机包 `.zip` 拖进窗口，工具会自动解压。小米官方线刷包要先自己解压，再选择含有 `flash_all.bat` 的文件夹。
2. **连接手机**：插上数据线，点“检查手机”。手机可能会重启到显示 FASTBOOT 的画面，这是正常的。
3. **选择方式**：
   - “第一次装这个系统”：从别的系统换过来，或想彻底重装。**会清空手机。**
   - “已经在用，只想升级”：手机上现在就是这个系统的旧版本。数据保留。
4. **开始刷入**：核对信息后点“开始刷入”。期间不要拔线，也不要按手机按键。
5. **等待开机**：第一次开机要几分钟。

点“开始刷入”之前，手机里的系统和数据都没有被改动，可以随时退出。

## 常见问题

<details>
<summary><b>Windows 上打不开，提示找不到 WebView2</b></summary>

界面依赖微软的 WebView2，Windows 11 和更新过的 Windows 10 一般都自带，部分精简系统把它删掉了。请到[微软官网](https://developer.microsoft.com/microsoft-edge/webview2/)下载“常青版独立安装程序”（Evergreen Standalone Installer，x64）安装。

如果安装程序说已经安装，工具却仍然打不开，多半是精简系统留下了不完整的安装记录，建议换一台使用完整版 Windows 的电脑。
</details>

<details>
<summary><b>macOS 提示无法打开，或无法验证开发者</b></summary>

应用没有经过 Apple 公证。先尝试打开一次，再到“系统设置 → 隐私与安全性”，在页面下方点“仍要打开”。较早的 macOS 也可以在 Finder 里右键点应用，选择“打开”。
</details>

<details>
<summary><b>电脑找不到手机</b></summary>

依次尝试：换一根能传数据的线、换一个 USB 口、按界面提示安装驱动（仅 Windows）。手机开着机时，需要打开 USB 调试，并在手机弹窗里点“允许”；也可以关机后按住音量下 + 电源键，手动进入 FASTBOOT。
</details>

<details>
<summary><b>手机黑屏，只显示 FASTBOOT，是坏了吗</b></summary>

没有坏，这是手机接收新系统的模式。想退出时长按电源键约 10 秒，手机会重启。只要还没开始刷入，就会回到原来的系统。
</details>

<details>
<summary><b>刷到一半失败了</b></summary>

不要关机，也不要重启手机。按弹窗提示处理后点“重试”，工具会从头再刷一遍。只要手机还能进入 FASTBOOT，通常重新刷一遍就能恢复。
</details>

<details>
<summary><b>提示数据线太慢或不稳定</b></summary>

写入中途断线是刷机失败的常见原因。检查手机时，工具会向手机内存试传一小段数据，不会写入分区。看到提醒请换线或换 USB 口，再重新检查。
</details>

<details>
<summary><b>提示机型不匹配</b></summary>

说明刷机包不是给这台手机的，请重新下载。装过第三方系统的手机，系统里显示的机型可能被改过，工具以 Bootloader 报告的机型为准。
</details>

<details>
<summary><b>提示 super 容量不足</b></summary>

有些系统比原厂系统大，需要先把手机的 super 分区扩大。左侧“Super 扩容 / 恢复”可以完成，**扩容会清空数据**，并且需要适配本机型的第三方 Recovery。

想换回官方系统时，先在同一页面恢复官方分区表，再完整刷入一次小米官方线刷包。
</details>

<details>
<summary><b>刷完一直停在开机画面</b></summary>

第一次开机几分钟是正常的。超过 15 分钟没有变化时，长按音量上 + 电源键进入 Recovery，清除数据后重启。如果当时选的是保留数据升级，可以改用“第一次装这个系统”重新刷一次。
</details>

<details>
<summary><b>为什么我的 zip 不能用</b></summary>

在手机“系统更新”里安装的卡刷包不能用在这里。可用的刷机包里要有 `META-INF/com/android/flash_profile.toml`；小米官方线刷包则要有 `flash_all.bat` 和 `images` 文件夹。
</details>

## 反馈问题

在 [Issues](https://github.com/wwrrj/WrionFlashTool/issues) 里说明：工具版本、电脑系统、手机型号、刷机包名称、卡在哪一步。点右上角“日志”可以复制或打开日志文件，一并附上更容易定位。日志可能包含手机序列号，公开发布前请先删掉。

## 给刷机包作者

在刷机包里加一个 `flash_profile.toml`，写明适用机型、要刷哪些分区、对应哪个文件，用户就能直接用本工具刷入，不需要编写脚本。

- [刷机配置文件说明](docs/flash-profile.md)：目录结构、全部字段、打包前的检查方法
- [配置示例](docs/examples/flash_profile.toml)：复制后按自己的刷机包修改

## 给开发者

从源码构建、运行测试和内部工作方式，见[开发说明](docs/development.md)。
