export interface ImageOp {
  action: string;
  partition: string;
  file?: string;
}

export interface DynamicPartition {
  name: string;
  dat_bytes: number;
  pad_to_bytes?: number;
}

export interface ExpansionConfig {
  enabled: boolean;
  codenames: string[];
  target_bytes: number;
  disk: string;
  super_part: number;
  userdata_part: number;
  backup_dir: string;
  sgdisk_dir: string;
  remote_sgdisk_dir: string;
  confirm_word: string;
  restore_confirm_word: string;
}

export interface CloudApplied {
  id: string;
  title: string;
  notes: string[];
  profile_replaced: boolean;
  files: string[];
}

export interface FlashProfile {
  cloud?: CloudApplied | null;
  rom_root: string;
  profile_path: string;
  codenames: string[];
  package_name: string;
  display_name: string;
  notes: string[];
  author: string;
  qq_group: string;
  build_date: string;
  minimum_super_bytes: number;
  anti_version_file?: string;
  erase_if_present: string[];
  pre_erase: string[];
  images_dir: string;
  super_dir: string;
  work_dir: string;
  logs_dir: string;
  expansion_dir?: string;
  tools_dir: string;
  firmware: ImageOp[];
  boot_chain: ImageOp[];
  final_data: ImageOp[];
  wipe_super_image?: string;
  wipe_super_dat?: string;
  slot_suffix: string;
  dynamic_partitions: DynamicPartition[];
  set_active_slot?: string;
  flash_crc_lists: boolean;
  crc_list_file: string;
  sparse_crc_list_file: string;
  require_wipe_confirmation: boolean;
  confirmation_word: string;
  update_confirmation_word: string;
  reboot_after_success: boolean;
  enable_root_menu: boolean;
  post_flash_id: boolean;
  expansion?: ExpansionConfig;
  /** profile：FlashProfile 刷机包（flash_profile.toml 驱动）；official：小米官方线刷包（按 flash_all 脚本刷入）。 */
  kind: 'profile' | 'official';
  official?: OfficialInfo | null;
}

export interface DeviceSummary {
  serial: string;
  mode: string;
  product?: string;
  /** 机型由 Bootloader 报告，可以据此判定是否匹配；开机状态和 Fastbootd 的机型会被第三方系统改掉 */
  model_certain?: boolean;
}

/** 数据线自检结果：slow 没断但很慢或忽快忽慢，unstable 试传时断开，unknown 手机不支持检测。 */
export interface LinkReport {
  level: 'good' | 'slow' | 'unstable' | 'unknown';
  mb_per_s?: number | null;
  message: string;
}

export interface EnvReport {
  serial: string;
  product: string;
  super_bytes: number;
  super_required: number;
  super_ready: boolean;
  is_userspace: boolean;
  anti?: string | null;
  anti_package?: number | null;
  anti_ok: boolean;
  /** Bootloader 是否已解锁；手机没有报告时为空 */
  unlocked?: boolean | null;
  link?: LinkReport | null;
}

export interface PartInfo {
  number: number;
  code: string;
  guid: string;
  first: number;
  last: number;
  name: string;
}

export interface ExpandPlan {
  disk: string;
  sector_bytes: number;
  disk_sectors: number;
  last_usable_sector: number;
  target_bytes: number;
  target_sectors: number;
  super_info: PartInfo;
  userdata_info: PartInfo;
  current_super_bytes: number;
  new_super_last: number;
  new_userdata_first: number;
  new_userdata_bytes: number;
  super_part: number;
  userdata_part: number;
}

export interface FlashStageEvent {
  stage: number;
  total: number;
  title: string;
  /** 这个阶段开始时的整体进度（0–100）；官方包按命令计算进度，没有这个字段 */
  percent?: number | null;
}

/** 后端实时上报的当前动作，例如 “正在发送 super（第 3/12 块，256 MB）”。 */
export interface FlashActivityEvent {
  text: string;
  /** 整体进度（0–100）；这条动作不对应进度时为空 */
  percent?: number | null;
  /** 正在等待手机出现（重启、切换模式） */
  waiting: boolean;
  /** 当前这一项工作（一个分区或一条命令）的编号；换到下一项时改变，界面据此收起进度明细 */
  unit?: number;
  /** 当前阶段的字节进度、速度和剩余时间（大分区的还原、压缩、校验、发送、写入） */
  detail?: DetailProgress | null;
  /** 手机写入期间：预计约 secs 秒后整体进度到达 percent，进度条据此继续平滑前进 */
  expect?: Expectation | null;
}

/** 进度明细的种类：还原 DAT、扫描原始镜像、写出 sparse、校验、发送、手机写入。 */
export type DetailKind = 'convert' | 'restore' | 'scan' | 'pack' | 'verify' | 'send' | 'write';

/** 后台正在提前准备的动态分区镜像（`flash_prepare` 事件）。 */
export interface FlashPrepareEvent {
  name: string;
  /** 这个分区的准备进度（0–100） */
  percent: number;
  done: boolean;
  /** 主流程正在等它：进度已显示在当前动作里 */
  waited: boolean;
}

export interface DetailProgress {
  kind: DetailKind;
  /** 这一阶段已处理 / 总字节数；手机写入时写完才等于总数 */
  done: number;
  total: number;
  /** 字节/秒；刚开始还没测出来时为空 */
  speed?: number | null;
  /** 这一阶段预计还要多少秒（手机写入时是按之前的写入速度预计的用时） */
  eta_secs?: number | null;
  /** sparse 分块：[第几块, 共几块]；只有一块时为空 */
  chunk?: [number, number] | null;
}

export interface Expectation {
  percent?: number | null;
  secs: number;
}

/** 等待手机切换模式时发现它已连接但缺少 USB 驱动；驱动生效后后端会再推送 null。 */
export interface DriverMissingEvent {
  mode: 'fastbootd' | 'fastboot';
  devices: string[];
}

/** 用户数据的清除结果。 */
export type WipeOutcome =
  /** 没有清除（保留数据更新） */
  | 'skipped'
  /** 已清除 */
  | 'done'
  /** 已交给 Recovery：下次重启时先进 Recovery 自动清除 */
  | 'via_recovery'
  /** 清除失败：系统已刷入但数据还在，手机停在 Fastboot */
  | 'failed';

export interface PartitionProgressEvent {
  name: string;
  done: number;
  total: number;
  percent: number;
}

export interface PackageInfo {
  zip_path: string;
  package_name: string;
  display_name: string;
  codenames: string[];
  total_bytes: number;
  file_count: number;
  default_dest: string;
  already_extracted: boolean;
  free_bytes?: number | null;
}

export interface RootCandidates {
  boot_images: string[];
  init_boot_images: string[];
  kernel_images: string[];
  kpimg_images: string[];
  kernelsu_modules: string[];
}

export type RootMethod = 'kernelsu' | 'apatch';

/** Root 工具的结果：修补后的镜像，以及是否已重启。 */
export interface RootToolOutcome {
  output_path: string;
  source_path: string;
  method: RootMethod;
  /** KernelSU 为 init_boot，APatch 为 boot */
  target: 'init_boot' | 'boot';
  log_path: string;
  rebooted: boolean;
}

export interface ExtractProgressEvent {
  done_bytes: number;
  total_bytes: number;
  file_index: number;
  file_count: number;
  current: string;
}

export interface BackupInfo {
  path: string;
  file_name: string;
  kind: 'zip' | 'dir';
  device?: string | null;
  disk?: string | null;
  created?: string | null;
  super_old_bytes?: number | null;
  super_new_bytes?: number | null;
  supported: boolean;
  problems: string[];
  warnings: string[];
}

/** 改分区时使用哪个 Recovery：刷机包内置（默认）、自选镜像、手机上已装好的。 */
export type RecoveryChoice = { kind: 'package' } | { kind: 'image'; path: string } | { kind: 'installed' };

/** 一份官方分区表（gpt_both0.bin），在 Fastboot 下刷入，不需要扩容前的备份。 */
export interface OfficialGptInfo {
  source: string;
  label: string;
  device?: string | null;
  super_bytes?: number | null;
  supported: boolean;
  problems: string[];
  warnings: string[];
}

/** needs_upgrade：手机是另一版分区布局，还没有写入任何内容，要在 Recovery 里连数据一起升级。 */
export interface GptRestoreOutcome {
  status: 'restored' | 'unchanged' | 'needs_upgrade';
  message: string;
}

export interface ExpandProgressEvent {
  phase: 'plan' | 'apply' | 'restore' | 'official' | 'upgrade' | 'id' | 'root';
  steps: string[];
  /** 当前步骤序号（从 0 开始）；等于 steps.length 表示全部完成。 */
  current: number;
  detail?: string | null;
}

export interface OfficialInfo {
  device: string;
  build_number: string;
  /** 完整线刷脚本（flash_all.bat），没有时为空 */
  clean_script?: string | null;
  /** 保留数据的脚本（flash_all_except_storage.bat），没有或不安全时为空 */
  keep_data_script?: string | null;
}

/** 逐条执行时的进度：官方包的每条脚本命令，或 FlashProfile 包的每个动态分区。 */
export interface FlashStepEvent {
  index: number;
  total: number;
  label: string;
  /** 这一步开始时的整体进度（0–100） */
  percent?: number | null;
}

export interface UsbDriverStatus {
  /** 这个系统需要单独安装驱动（只有 Windows 需要）；为 false 时不显示任何驱动相关内容 */
  needed: boolean;
  /** 系统里已有内置的 Android USB 驱动 */
  installed: boolean;
  /** 已连接但缺少驱动的 Android 接口 */
  missing_devices: string[];
}

export interface UsbDriverInstallResult {
  reboot_required: boolean;
  message: string;
}

/** 刷入类命令的结果。 */
export interface FlashOutcome {
  log_path: string;
  /** 手机是否已收到重启命令（关闭自动重启或重启失败时为 false） */
  rebooted: boolean;
  wipe: WipeOutcome;
}

/** 检查更新的结果（来自网站上的 version.json）。 */
export interface UpdateInfo {
  current: string;
  latest: string;
  available: boolean;
  /** 当前版本低于 min_version，必须更新后才能继续使用 */
  required: boolean;
  date: string;
  notes: string[];
  download_url: string;
}

/** 读取主板 ID 的方式：普通 ADB Shell，或通过 su 获取 Root 权限。 */
export type BoardIdMethod = 'shell' | 'root';

/** 读取失败时界面上可以一键执行的解决操作。 */
export type BoardIdFix = 'retry_root' | 'install_driver' | 'restart_adb' | 'reboot_system';

export interface BoardIdCheck {
  label: string;
  ok: boolean;
  detail?: string | null;
}

export interface BoardIdProblem {
  /** 错误类型，例如 unauthorized、permission_denied、no_device */
  code: string;
  title: string;
  detail: string;
  steps: string[];
  actions: BoardIdFix[];
  /** 出错命令的原始输出 */
  raw?: string | null;
}

export interface BoardInfo {
  /** 节点原始内容（十进制） */
  serial_number: string;
  hex: string;
  node: string;
  adb_serial: string;
  /** device（系统）或 recovery */
  mode: string;
  model?: string | null;
  device?: string | null;
  via_root: boolean;
}

/** 读取主板 ID 的结果：成功时 info 有值，失败时 problem 说明卡在哪一步、怎么解决。 */
export interface BoardIdOutcome {
  checks: BoardIdCheck[];
  devices: { serial: string; state: string }[];
  info?: BoardInfo | null;
  problem?: BoardIdProblem | null;
}
