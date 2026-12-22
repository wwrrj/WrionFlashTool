# 刷机配置文件说明

写给刷机包作者。在刷机包里放一个 `flash_profile.toml`，WrionFlashTool 就能识别并刷入，不需要写脚本。

配置文件用 [TOML](https://toml.io/cn/) 编写，保存为 UTF-8 文本。本文适用于 WrionFlashTool 2.4.0 及之后的版本。

- [快速开始](#快速开始)
- [目录结构](#目录结构)
- [最小配置](#最小配置)
- [字段说明](#字段说明)
- [刷入顺序](#刷入顺序)
- [准备动态分区文件](#准备动态分区文件)
- [发布前检查](#发布前检查)
- [常见报错](#常见报错)

## 快速开始

1. 按[目录结构](#目录结构)放好镜像文件。
2. 复制[示例配置](examples/flash_profile.toml)到 `META-INF/com/android/flash_profile.toml`，改成自己的机型、分区和文件。
3. 把每个动态分区的 `dat_bytes` 改成实际文件大小，见[读取文件大小](#读取文件大小)。
4. 按[发布前检查](#发布前检查)在自己的手机上完整刷一遍。
5. 打包成 zip 发布。

## 目录结构

```text
MyROM.zip
├── META-INF/com/android/flash_profile.toml   位置和文件名固定
└── images/
    ├── firmware/modem.img
    ├── boot/boot.img
    ├── boot/init_boot.img
    ├── vbmeta/vbmeta.img
    ├── super_empty.img
    └── super/
        ├── system.new.dat
        ├── system.transfer.list
        └── product.img
```

- 只有配置文件的位置是固定的，镜像目录可以在 `[paths]` 里改。
- zip 里可以多包一层文件夹（`MyROM/META-INF/...`），最多一层。
- 不需要放 fastboot、adb、img2simg 或任何脚本，工具已经内置。
- 工具按配置文件刷入，不执行包里的 `.bat`、`.sh` 或 `updater-script`。

## 最小配置

只刷两个 boot 分区的完整配置：

```toml
[package]
author = "你的名字"
qq_group = "123456789"
build_date = "2026-12-22"

[device]
codenames = ["houji"]

[requirements]
minimum_super_bytes = 1

[paths]

[stages]
boot_chain = [
  { action = "flash", partition = "boot_a", file = "boot.img" },
  { action = "flash", partition = "boot_b", file = "boot.img" },
]

[dynamic]

[options]
flash_crc_lists = false
```

`[package]`、`[device]`、`[requirements]`、`[paths]`、`[stages]`、`[dynamic]` 六个表**必须都有**，没有内容也要写出表名。`[options]` 和 `[expansion]` 可以省略。

> [!WARNING]
> 全新安装时，即使配置里没有写 `userdata`，工具也会清空用户数据。

## 字段说明

工具会忽略不认识的字段，不会提示。改了某个字段却没有效果时，先检查拼写。

### [package] 刷机包信息

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `name` | | 刷机包名称，建议填写；没有时界面显示 `display_name` |
| `author` | 是 | 作者 |
| `qq_group` | 是 | QQ 交流群，写成字符串；不能为空 |
| `build_date` | 是 | 构建日期，格式 `"2026-12-22"`，要加引号 |

### [device] 适用机型

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `codenames` | 是 | 机型代号数组，手机的代号不在里面就拒绝刷入 |
| `display_name` | | 给用户看的机型名，例如 `"Xiaomi 14"` |
| `notes` | | 刷入须知，字符串数组，每项一条 |

代号以 Bootloader 报告的为准。手机进入 FASTBOOT 后运行 `fastboot getvar product` 查看。同一机型有多个代号时全部写上，例如 `["houji", "houjiin"]`。

### [requirements] 刷入条件

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `minimum_super_bytes` | 是 | 手机 super 分区的最小字节数。手机不够大时拒绝刷入，并提示用户扩容 |
| `anti_version_file` | | 防回滚版本文件，相对 images 目录，内容是一个数字。手机的版本比它高时拒绝刷入；文件不存在则不检查 |
| `erase_if_present` | | 开头要擦除的分区。手机没有这个分区，或分区类型不是 `raw` 时跳过 |
| `pre_erase` | | 开头要擦除的分区。直接擦除，失败也继续 |

8 GiB 是 `8589934592`，16 GiB 是 `17179869184`。配置里有动态分区时，`minimum_super_bytes` 应与空 super 镜像描述的大小一致。

> [!CAUTION]
> `erase_if_present` 和 `pre_erase` 在保留数据升级时也会执行。不要把 `userdata`、`metadata` 写在这里，否则用户选了保留数据仍会丢失资料。

### [paths] 目录

都是相对刷机包根目录的路径，不能写绝对路径或 `..`。

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `images` | `"images"` | 镜像目录，下文的 `file` 都相对它 |
| `super` | `"super"` | 动态分区文件目录。放在 images 里面时写 `"images/super"` |
| `work` | `"work"` | 临时目录 |
| `logs` | `"logs"` | 日志目录 |
| `tools` | `"tools"` | 包内工具目录，一般不用管 |

> [!CAUTION]
> `work` 目录会在刷入动态分区时**整个删除**。必须是一个专用目录，不能与 `images`、`super` 等目录相同或包含它们。

### [stages] 普通分区

三个阶段，都是数组，用不到的可以不写：

| 阶段 | 放什么 |
| --- | --- |
| `firmware` | 基带、蓝牙、DSP 等底层固件 |
| `boot_chain` | `boot`、`init_boot`、`vendor_boot`、`dtbo`、`vbmeta`、`recovery` |
| `final_data` | 系统刷完之后才处理的分区，例如 `userdata` |

每一项的字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `action` | 是 | `"flash"` 刷入，或 `"erase"` 擦除 |
| `partition` | 是 | 分区名，原样传给 fastboot |
| `file` | 刷入时必填 | 镜像文件，相对 images 目录 |

两种写法效果相同，任选一种：

```toml
[stages]
firmware = [
  { action = "flash", partition = "modem_a", file = "firmware/modem.img" },
  { action = "flash", partition = "modem_b", file = "firmware/modem.img" },
]
```

```toml
[[stages.firmware]]
action = "flash"
partition = "modem_a"
file = "firmware/modem.img"

[[stages.firmware]]
action = "flash"
partition = "modem_b"
file = "firmware/modem.img"
```

注意：

- **A/B 分区要写清槽位**。工具不会自动补 `_a` / `_b`，两个槽位都要刷就写两项。
- **先刷什么由书写顺序决定**，同一阶段内从上到下执行。
- **`userdata`、`metadata` 只能放在 `final_data`**。保留数据升级时，工具只会跳过这个阶段里的这两个分区。
- 全新安装时，`final_data` 里对这两个分区的 `erase` 由工具统一清除数据代替，不写也会清除。
- 名称或文件名里含有 `lock` 的项会被拒绝（`unlock` 除外），以免误锁 Bootloader。`block.img` 这样的文件名也会触发，请改名。

### [dynamic] 动态分区

super 里的 `system`、`vendor`、`product` 等分区。刷机包不含动态分区时，保留空的 `[dynamic]` 即可。

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `slot_suffix` | `"_a"` | 加在每个分区名后面，可以是 `"_a"`、`"_b"` 或 `""` |
| `wipe_super_image` | `"super_empty_16g.img"` | 空 super 镜像，相对 images 目录 |
| `wipe_super_dat` | | 空 super 的 DAT 名称，与上一项二选一 |
| `partitions` | | 分区数组，按顺序刷入 |

`wipe_super_dat = "super_empty"` 表示使用 super 目录下的 `super_empty.new.dat` 和 `super_empty.transfer.list`。

`partitions` 每一项的字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `name` | 是 | 分区名，不带槽位，例如 `"system"` |
| `dat_bytes` | 是 | 数据文件的字节数，**必须与实际文件大小完全相同**，用来发现下载或解压不完整 |
| `format` | | `"dat"`（默认）或 `"img"` |
| `pad_to_bytes` | | 分区至少要有多大，不能小于 `dat_bytes`。一般不用写 |

两种格式需要的文件，都放在 super 目录：

| `format` | 文件 | `dat_bytes` 填哪个文件的大小 |
| --- | --- | --- |
| `"dat"` | `<name>.new.dat` 和 `<name>.transfer.list` | `<name>.new.dat` |
| `"img"` | `<name>.img`，必须是原始镜像（raw），不能是 sparse 镜像 | `<name>.img` |

### [options] 其他选项

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `flash_crc_lists` | `true` | 刷入 CRC 校验表。**包里没有这两个文件时必须写 `false`**，否则会提示文件缺失 |
| `crc_list_file` | `"crclist.txt"` | CRC 表，相对 images 目录 |
| `sparse_crc_list_file` | `"sparsecrclist.txt"` | sparse CRC 表，相对 images 目录 |
| `set_active_slot` | 不切换 | 刷完后从哪个槽位启动，`"a"` 或 `"b"`，应与 `slot_suffix` 一致 |
| `confirmation_word` | `"WIPE"` | 全新安装前要求用户输入的确认词 |
| `update_confirmation_word` | `"UPDATE"` | 命令行保留数据升级的确认词 |
| `post_flash_id` | `true` | 是否在高级选项里提供“ID 补丁”。有 `mi_ext` 动态分区时总会提供 |
| `reboot_after_success` | `true` | 命令行刷完后是否重启。图形界面以用户的选择为准 |

`require_wipe_confirmation` 和 `enable_root_menu` 只为兼容旧配置保留，目前不起作用。

### [expansion] Super 扩容

**通常不用写**。手机 super 小于 `minimum_super_bytes` 时，用户可以在工具里扩容到需要的大小。只有默认参数不适合你的机型时才需要覆盖：

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `codenames` | 同 `[device]` | 允许扩容的机型 |
| `target_bytes` | 同 `minimum_super_bytes` | 扩容后的大小，不能小于 `minimum_super_bytes`。小米 14、14 Pro、15 Pro 至少为 16 GiB |
| `disk` | `"/dev/block/sda"` | super 所在的磁盘 |
| `super_part` | `32` | super 的分区号，小米 15 Pro 默认为 `33` |
| `userdata_part` | `33` | userdata 的分区号，小米 15 Pro 默认为 `34` |
| `backup_dir` | `"backup"` | 分区表备份目录 |
| `sgdisk_dir` | `"tools/sgdisk-arm64"` | 自带的 sgdisk，没有时使用内置版本 |
| `remote_sgdisk_dir` | `"/tmp/wrion-sgdisk"` | 手机上的临时目录 |
| `confirm_word` | `"EXPAND"` | 扩容确认词 |
| `restore_confirm_word` | `"RESTORE"` | 恢复备份的确认词 |

工具优先按分区名查找 super 和 userdata，找不到才使用这里的分区号。

扩容时，工具会先刷入 `boot_chain` 里写给 `recovery`、`recovery_a`、`recovery_b` 的镜像，它需要提供带 root 权限的 ADB。官方 Recovery 做不到，这时用户要自己选择第三方 Recovery。

## 刷入顺序

1. **检查**：文件是否齐全、机型、super 容量、防回滚版本。不通过就停止，手机不会被修改。
2. **固件**：`erase_if_present` → `pre_erase` → `firmware`。
3. **启动相关**：`boot_chain`，然后切换到 `set_active_slot`。
4. **动态分区**：刷入空 super，进入 fastbootd，删除旧的动态分区，再依次刷入 `partitions`。
5. **收尾**：`final_data`；全新安装时清空用户数据；再次切换到 `set_active_slot`。
6. **重启**。

| | 全新安装 | 保留数据升级 |
| --- | --- | --- |
| `erase_if_present`、`pre_erase` | 执行 | 执行 |
| `firmware`、`boot_chain`、动态分区 | 执行 | 执行 |
| `final_data` 里的 `userdata`、`metadata` | 执行，`erase` 改为统一清除 | 跳过 |
| `final_data` 里的其他分区 | 执行 | 执行 |
| 清空用户数据 | 执行 | 跳过 |

第 4 步会重写整个 super。没有写进 `partitions` 的动态分区在刷入后不再存在，所以系统需要的动态分区必须全部列出。

## 准备动态分区文件

### DAT 或 IMG

- **DAT**：安卓全量包的常见格式，不含空白数据，体积较小。用 `img2sdat` 一类的工具从镜像生成。
- **IMG**：直接放原始镜像，准备起来最简单，但体积较大。

使用 DAT 时要注意：

- 必须是**未压缩**的 `.new.dat`。`.new.dat.br` 要先用 brotli 解压。
- 必须是**全量**数据，不支持增量包。
- `transfer.list` 的版本为 1 到 4。

手里的镜像是 sparse 格式时，先用 `simg2img` 转成原始镜像。

### 空 super 镜像

空 super 镜像描述 super 的大小和分区表。可以用以下两种文件：

- sparse 镜像；
- 原始镜像，文件大小必须等于 super 分区大小。

OTA 包里只有几 KB 的 `super_empty.img` **不能用**，它不是可以刷入的完整镜像。

可以用 AOSP 的 `lpmake` 生成。下面以 16 GiB 为例：

```bash
lpmake --device-size 17179869184 --metadata-size 65536 --metadata-slots 3 \
       --virtual-ab --partition system_a:readonly:0 \
       --sparse --force-full-image --output super_empty.img
```

`--metadata-size`、`--metadata-slots` 和 `--virtual-ab` 因机型而异，请用 `lpdump` 查看该机型官方的 super 分区后照着填写。命令里的 `system_a` 只用来满足 `lpmake` 至少要有一个分区的要求，刷入时工具会重新创建分区。

### 读取文件大小

Windows PowerShell，在刷机包根目录运行：

```powershell
Get-ChildItem images\super\*.new.dat, images\super\*.img | Select-Object Name, Length
```

macOS / Linux：

```bash
wc -c images/super/*.new.dat images/super/*.img
```

每次重新生成镜像后都要更新 `dat_bytes`，建议由打包脚本自动写入。

## 发布前检查

1. **用工具打开刷机包**。选择 zip 或解压后的文件夹，能正常显示名称和适用机型，说明配置格式正确。
2. **检查手机**。点“检查手机”，确认机型和 super 容量符合预期。
3. **在自己的手机上完整刷一遍**，两种方式都要试。文件缺失和 `dat_bytes` 不符要到点“开始刷入”后才会检查，发现问题时会在写入手机之前停下。

也可以使用命令行，加 `--rom-root` 指定解压后的目录：

```powershell
.\WrionFlashTool.exe --check --rom-root D:\MyROM | Out-Host
```

`--check` 检查配置格式，并让已连接的手机重启到 FASTBOOT 读取信息，不会写入。它不检查镜像文件是否齐全。

| 命令 | 作用 |
| --- | --- |
| `--check` | 检查配置和手机 |
| `--flash --confirm WIPE` | 全新安装，**会清空数据** |
| `--update --confirm UPDATE` | 保留数据升级 |
| `--rom-root <目录>` | 刷机包根目录 |
| `--profile <文件>` | 使用另一份配置文件，方便测试 |

末尾的 `| Out-Host` 不能省：没有它，PowerShell 不会等程序运行结束，也拿不到退出码（`$LASTEXITCODE`）。

退出码：`0` 成功，`1` 失败，`2` 配置错误或确认词不对，`3` super 容量不足，`4` 系统已刷入但没能清空数据。

确认无误后，把刷机包根目录下的 `work`、`logs`、`backup` 文件夹删掉再打包。`logs` 里可能有你的手机序列号。

## 常见报错

| 提示 | 处理 |
| --- | --- |
| 这个 zip 不是有效的刷机包：缺少 META-INF/… | 配置文件位置不对，或外面多包了两层以上的文件夹 |
| 包内刷机配置解析失败 | TOML 语法错误，常见的是漏了引号，或同一个表写了两次 |
| 配置缺少 [xxx] 表 | 六个必需的表要全部写出，空表也要保留 |
| 刷机包文件不完整 | 列出的文件不存在，核对 `file` 和 `[paths]`。提到 `crclist.txt` 时，把 `flash_crc_lists` 设为 `false` |
| xxx 大小异常：预期 … 实际 … | `dat_bytes` 与文件不符，更新数值或重新生成文件 |
| 机型不匹配 | 把 `fastboot getvar product` 显示的代号加进 `codenames` |
| super 只有 … 字节，未达到要求 | 手机 super 太小，需要先扩容 |
| 拒绝可能的锁 BL 操作 | 分区名或文件名里含有 `lock`，请改名 |
| 空 super 逻辑大小必须是 4096 的整数倍 | 空 super 镜像不完整，见[空 super 镜像](#空-super-镜像) |

仍然无法解决时，请在 [Issues](https://github.com/wwrrj/WrionFlashTool/issues) 附上配置文件和日志。
