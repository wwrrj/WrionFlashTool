import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { FLASH_STAGES } from '../wizard';
import { isMac } from './platform';
import type {
  FlashPrepareEvent,
  BackupInfo, BoardIdFix, DetailKind, BoardIdMethod, BoardIdOutcome, DeviceSummary, DriverMissingEvent, FlashActivityEvent, FlashOutcome, FlashStepEvent, UsbDriverInstallResult, UsbDriverStatus, EnvReport, ExpandPlan, ExpandProgressEvent, ExtractProgressEvent, FlashProfile,
  FlashStageEvent, GptRestoreOutcome, LinkReport, OfficialGptInfo, PackageInfo, RecoveryChoice, UpdateInfo, RootCandidates, RootMethod, RootToolOutcome, WipeOutcome,
} from '../types';

export const isTauri = () =>
  typeof window !== 'undefined' && Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);

const wait = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms));

/** 浏览器预览（vite dev）里使用的演示数据，方便不打包也能看界面。 */
const previewProfile: FlashProfile = {
  rom_root: 'D:\\Preview\\ROM', profile_path: '', codenames: ['shennong', 'shennongpro'],
  package_name: 'ColorOS 16 Porting for Xiaomi 14 Pro · Vanilla', display_name: 'Xiaomi 14 Pro', notes: ['刷入前请备份重要资料。', '刷入过程中不要断开 USB。'],
  author: 'Wrion Team', qq_group: '', build_date: '2026-09-19', minimum_super_bytes: 0,
  erase_if_present: [], pre_erase: [], images_dir: '', super_dir: '', work_dir: '', logs_dir: '', tools_dir: '',
  firmware: [], boot_chain: [{ action: 'flash', partition: 'recovery_a', file: 'boot/recovery.img' }], final_data: [], slot_suffix: '', dynamic_partitions: [{ name: 'mi_ext', dat_bytes: 0 }],
  flash_crc_lists: false, crc_list_file: '', sparse_crc_list_file: '', require_wipe_confirmation: true,
  confirmation_word: 'WIPE', update_confirmation_word: 'UPDATE', reboot_after_success: true,
  enable_root_menu: true, post_flash_id: true,
  expansion: {
    enabled: true, codenames: ['shennong'], target_bytes: 17179869184, disk: '/dev/block/sda', super_part: 32,
    userdata_part: 33, backup_dir: 'D:\\Preview\\ROM\\backup', sgdisk_dir: '', remote_sgdisk_dir: '',
    confirm_word: 'EXPAND', restore_confirm_word: 'RESTORE',
  },
  kind: 'profile',
};

/** 预览用的小米官方线刷包（?preview=official）。 */
const previewOfficialProfile: FlashProfile = {
  ...previewProfile,
  package_name: '小米官方线刷包 OS2.0.221.0.VNBCNXM', display_name: 'shennong', author: 'Xiaomi 官方', qq_group: '', build_date: '2025-09-28',
  notes: ['这是小米官方线刷包。工具会逐条解析并执行包内 flash_all 脚本中的命令，遇到无法识别的内容会直接拒绝。', '工具不会执行 flash_all_lock 或任何锁定 Bootloader 的命令。'],
  dynamic_partitions: [], boot_chain: [], post_flash_id: false, expansion: undefined, kind: 'official',
  official: { device: 'shennong', build_number: 'OS2.0.221.0.VNBCNXM', clean_script: 'flash_all.bat', keep_data_script: 'flash_all_except_storage.bat' },
};

const previewBackups: BackupInfo[] = [
  { path: 'D:\\Preview\\ROM\\backup\\shennong-super-expand-20260920-101500.zip', file_name: 'shennong-super-expand-20260920-101500.zip', kind: 'zip', device: 'shennong', disk: '/dev/block/sda', created: '2026-09-20 10:15', super_old_bytes: 10737418240, super_new_bytes: 17179869184, supported: true, problems: [], warnings: [] },
  { path: 'D:\\Downloads\\houji-super-expand-20260901-090000.zip', file_name: 'houji-super-expand-20260901-090000.zip', kind: 'zip', device: 'houji', disk: '/dev/block/sda', created: '2026-09-01 09:00', super_old_bytes: 10737418240, super_new_bytes: 17179869184, supported: false, problems: ['备份来自 houji，当前刷机包支持 shennong'], warnings: [] },
];

const previewLink = (): LinkReport => {
  switch (previewQuery('link')) {
    case 'slow': return { level: 'slow', mb_per_s: 1.2, message: '数据线传输很慢（1.2 MB/s，正常在 30 MB/s 左右），可能接触不良。建议换一根线或换一个 USB 口（不要用扩展坞）。' };
    case 'broken': return { level: 'unstable', mb_per_s: null, message: '数据线连接不稳定：试传数据时中途断开了。' };
    default: return { level: 'good', mb_per_s: 36, message: '数据线正常（36 MB/s）' };
  }
};

const previewGpt: OfficialGptInfo[] = [
  { source: 'D:\\Preview\\ROM\\images\\gpt_both0.bin', label: '当前刷机包自带的分区表', device: 'shennong', super_bytes: 11811160064, supported: true, problems: [], warnings: [] },
];

export const PREVIEW_EXPAND_EVENT = 'preview:expand_progress';

/** 浏览器预览：逐步派发扩容进度事件，模拟真实流程。 */
async function simulateExpand(phase: ExpandProgressEvent['phase'], steps: string[]) {
  const emit = (current: number, detail?: string) =>
    window.dispatchEvent(new CustomEvent<ExpandProgressEvent>(PREVIEW_EXPAND_EVENT, { detail: { phase, steps, current, detail } }));
  for (let i = 0; i < steps.length; i++) {
    emit(i);
    await wait(500);
    if (steps[i].startsWith('等待')) { emit(i, '等待手机进入 Recovery… 已等待 3 秒'); await wait(500); }
  }
  emit(steps.length);
}

/** 浏览器预览：以 `preview:<后端事件名>` 派发窗口事件，代替 Tauri 的 listen。 */
export const emitPreview = <T,>(name: string, payload: T) =>
  window.dispatchEvent(new CustomEvent<T>(`preview:${name}`, { detail: payload }));

export function onPreview<T>(name: string, handler: (payload: T) => void) {
  const listener = (e: Event) => handler((e as CustomEvent<T>).detail);
  window.addEventListener(`preview:${name}`, listener);
  return () => window.removeEventListener(`preview:${name}`, listener);
}

const previewQuery = (name: string) => new URLSearchParams(window.location.search).get(name);

/** 浏览器预览：?wipe=failed / recovery 模拟清除数据失败、改由 Recovery 清除。 */
const previewWipe = (wanted: boolean): WipeOutcome => {
  if (!wanted) return 'skipped';
  const mode = previewQuery('wipe');
  return mode === 'failed' ? 'failed' : mode === 'recovery' ? 'via_recovery' : 'done';
};

/** 浏览器预览：模拟“缺驱动”时，等用户点了安装驱动再继续。 */
let previewDriverInstalled: (() => void) | null = null;

/** 浏览器预览：模拟刷入的阶段、实时动作、整体进度和日志。地址栏 ?simspeed=2 可加快模拟。 */
async function simulateFlash(preserveData: boolean, reboot: boolean) {
  const speedUp = Number(previewQuery('simspeed')) || 1;
  const pause = (ms: number) => wait(ms / speedUp);
  const titles = FLASH_STAGES.map((s) => s.name);
  const stageStart = [0, 2, 9, 13, 93, 98];
  const stage = (n: number) => {
    emitPreview<FlashStageEvent>('flash_stage', { stage: n, total: titles.length, title: titles[n - 1], percent: stageStart[n - 1] });
    emitPreview('log_line', `--- 阶段 ${n}/${titles.length}：${titles[n - 1]}`);
  };
  const log = (line: string) => emitPreview('log_line', line);
  let unit = 0;
  // ?fail=early / late 模拟写入前、写入中失败
  const failAt = previewQuery('fail');
  const activity = (text: string, percent?: number, extra: Partial<FlashActivityEvent> = {}) =>
    emitPreview<FlashActivityEvent>('flash_activity', { text, percent, waiting: false, unit, ...extra });
  /** 一段有字节进度的工作：按 rate（字节/秒）推进，每 150 毫秒上报一次。 */
  const phase = async (text: string, kind: DetailKind, total: number, rate: number, from: number, to: number, chunk?: [number, number]) => {
    const ms = (total / rate) * 1000 / speedUp;
    const t0 = performance.now();
    for (;;) {
      const elapsed = performance.now() - t0;
      const f = Math.min(1, elapsed / ms);
      const done = Math.round(total * f);
      const speed = elapsed > 400 ? (done / elapsed) * 1000 * speedUp / speedUp : null;
      activity(text, from + (to - from) * f, { detail: { kind, done, total, speed: speed ? rate : null, eta_secs: speed ? (total - done) / rate : null, chunk } });
      if (f >= 1) break;
      await wait(150);
    }
  };
  /** 刷入一个镜像：小镜像一闪而过，大镜像分块发送、手机逐块写入。 */
  let writeRate = 0;
  const flashImage = async (target: string, bytes: number, from: number, to: number) => {
    const chunkBytes = 268435456;
    const chunks = Math.max(1, Math.ceil(bytes / chunkBytes));
    for (let c = 1; c <= chunks; c++) {
      const size = Math.min(chunkBytes, bytes - chunkBytes * (c - 1));
      const chunk: [number, number] | undefined = chunks > 1 ? [c, chunks] : undefined;
      const span = (to - from) / chunks;
      const base = from + span * (c - 1);
      const label = chunks > 1 ? `正在发送 ${target}（第 ${c}/${chunks} 块，${Math.round(size / 1048576)} MB）` : `正在发送 ${target}（${Math.max(1, Math.round(size / 1048576))} MB）`;
      activity(label, base);
      await phase(label, 'send', size, previewQuery('link') === 'slow' ? 2e6 : 40e6, base, base + span * 0.6, chunk);
      log(`Sending '${target}' ${chunks > 1 ? `${c}/${chunks} ` : ''}(${Math.round(size / 1024)} KB) OKAY`);
      const writing = `手机正在写入 ${target}${chunks > 1 ? `（第 ${c}/${chunks} 块）` : ''}`;
      const writeSecs = size / 110e6;
      const expected = writeRate && size >= 8388608 ? size / writeRate : null;
      activity(writing, base + span * 0.6, {
        detail: { kind: 'write', done: 0, total: size, eta_secs: expected, chunk },
        expect: expected ? { percent: base + span, secs: expected / speedUp } : null,
      });
      await pause(writeSecs * 1000);
      if (size >= 8388608) writeRate = 110e6;
      activity(writing, base + span, { detail: { kind: 'write', done: size, total: size, speed: 110e6, chunk } });
      log(`Writing '${target}' OKAY`);
    }
  };

  stage(1);
  log('[检查] shennong · 防回滚 1 / 刷机包 1');
  await pause(700);
  if (failAt === 'early') throw new Error('读取 product 失败：电脑找不到手机（fastboot getvar product）。\n请检查数据线是否松动。');
  // 固件和启动链：一串小分区，几十毫秒一个
  stage(2);
  const firmware = ['xbl', 'xbl_config', 'abl', 'tz', 'hyp', 'devcfg', 'aop', 'modem', 'bluetooth', 'dsp'];
  for (const [i, part] of firmware.entries()) {
    unit++;
    emitPreview<FlashStepEvent>('flash_step', { index: i + 1, total: firmware.length, label: `刷入 ${part}`, percent: 2 + 7 * (i / firmware.length) });
    log(`fastboot flash ${part}_ab images/${part}.img`);
    await flashImage(`${part}_ab`, part === 'modem' ? 180e6 : 3e6, 2 + 7 * (i / firmware.length), 2 + 7 * ((i + 1) / firmware.length));
    await pause(60);
  }
  if (failAt === 'late') throw new Error('刷入 boot 失败：电脑找不到手机（fastboot flash boot_ab）。\n请检查数据线是否松动。');
  stage(3);
  const bootChain: [string, number][] = [['boot', 100e6], ['init_boot', 8e6], ['vendor_boot', 96e6], ['dtbo', 24e6], ['vbmeta', 8192], ['vbmeta_system', 4096]];
  for (const [i, [part, bytes]] of bootChain.entries()) {
    unit++;
    emitPreview<FlashStepEvent>('flash_step', { index: i + 1, total: bootChain.length, label: `刷入 ${part}`, percent: 9 + 4 * (i / bootChain.length) });
    await flashImage(`${part}_ab`, bytes, 9 + 4 * (i / bootChain.length), 9 + 4 * ((i + 1) / bootChain.length));
    await pause(60);
  }
  stage(4);
  unit++;
  // 动态分区：后台依次准备镜像（直接转换 → 校验），准备好一个交出一个；主流程进 fastbootd、刷写上一个分区时，下一个已经在准备
  const parts: [string, number][] = [['system', 1.4e9], ['system_ext', 0.5e9], ['odm', 6e6], ['mi_ext', 2e6], ['product', 0.9e9], ['vendor', 0.7e9]];
  const totalSize = parts.reduce((a, [, b]) => a + b, 0);
  let prepWeight = 0;
  let flashWeight = 0;
  const overall = () => 13 + 80 * ((0.45 * prepWeight + 0.55 * flashWeight) / totalSize);
  let waitedFor: string | null = null;
  const handoff = parts.map(() => { let resolve!: (v: number) => void; const promise = new Promise<number>((r) => { resolve = r; }); return { promise, resolve }; });
  const taken = parts.map(() => { let resolve!: () => void; const promise = new Promise<void>((r) => { resolve = r; }); return { promise, resolve }; });
  void (async () => {
    for (const [i, [name, bytes]] of parts.entries()) {
      if (i > 0) await taken[i - 1].promise;
      const sparse = Math.round(bytes * 0.62);
      const steps: [string, DetailKind, number, number, number, number][] = [
        [`正在转换 ${name} 镜像…`, 'convert', bytes, 650e6, 0, 0.92],
        [`正在校验 ${name} 镜像…`, 'verify', sparse, 2.5e9, 0.92, 1],
      ];
      log(`  ├─ 后台准备 [${i + 1}/${parts.length}] ${name} 镜像`);
      for (const [text, kind, total, rate, from, to] of steps) {
        const ms = (total / rate) * 1000 / speedUp;
        const t0 = performance.now();
        for (;;) {
          const elapsed = performance.now() - t0;
          const f = Math.min(1, elapsed / ms);
          const frac = from + (to - from) * f;
          const done = Math.round(total * f);
          const waited = waitedFor === name;
          emitPreview<FlashPrepareEvent>('flash_prepare', { name, percent: frac * 100, done: false, waited });
          prepWeight = parts.slice(0, i).reduce((a, [, b]) => a + b, 0) + bytes * frac;
          if (waited) {
            activity(text, overall(), { detail: { kind, done, total, speed: elapsed > 400 ? rate : null, eta_secs: elapsed > 400 ? (total - done) / rate : null } });
          }
          if (f >= 1) break;
          await wait(150);
        }
      }
      log(`  │  ${name} 已转换并校验通过`);
      emitPreview<FlashPrepareEvent>('flash_prepare', { name, percent: 100, done: true, waited: false });
      handoff[i].resolve(sparse);
    }
  })();
  // 进入 fastbootd；?driver=prompt 模拟电脑缺少 fastbootd 驱动
  const promptDriver = previewQuery('driver') === 'prompt' && !isMac;
  for (let waited = 1; waited <= (promptDriver ? 9 : 5); waited++) {
    activity(`等待手机进入 Fastbootd… 已等待 ${waited} 秒`, undefined, { waiting: true });
    await pause(promptDriver ? 250 : 600);
  }
  activity('手机已进入 Fastbootd');
  if (promptDriver) {
    log('[驱动] 手机已进入 Fastbootd，但电脑缺少 USB 驱动（Android）。');
    emitPreview<DriverMissingEvent | null>('driver_missing', { mode: 'fastbootd', devices: ['Android'] });
    await Promise.race([new Promise<void>((resolve) => { previewDriverInstalled = resolve; }), wait(60000)]);
    previewDriverInstalled = null;
    emitPreview<DriverMissingEvent | null>('driver_missing', null);
    log('USB 驱动已生效，手机已识别，继续刷入');
  }
  activity('正在清理 super 中的旧逻辑分区…');
  log('  │  super 中现有逻辑分区 0 个，需要删除 0 个');
  await pause(300);
  for (const [i, [name, bytes]] of parts.entries()) {
    unit++;
    const start = overall();
    emitPreview<FlashStepEvent>('flash_step', { index: i + 1, total: parts.length, label: `写入 ${name}`, percent: start });
    log(`  ├─ [${i + 1}/${parts.length}] 刷写 ${name}_a（DAT）`);
    waitedFor = name;
    const sparse = await handoff[i].promise;
    waitedFor = null;
    taken[i].resolve();
    const from = overall();
    const to = from + 80 * 0.55 * (bytes / totalSize);
    activity(`正在刷入 ${name}_a…`, from);
    await pause(120);
    await flashImage(`${name}_a`, sparse, from, to);
    flashWeight += bytes;
  }
  stage(5);
  unit++;
  activity(preserveData ? '保留用户数据' : '正在清除用户数据…');
  log(preserveData ? '[userdata] 保留用户数据' : 'fastboot erase userdata OKAY');
  await pause(900);
  stage(6);
  log(reboot ? 'fastboot reboot OKAY' : '[提示] 已关闭自动重启');
  await pause(500);
}

const previewPlan: ExpandPlan = {
  disk: '/dev/block/sda', sector_bytes: 4096, disk_sectors: 0, last_usable_sector: 0, target_bytes: 17179869184, target_sectors: 0,
  super_info: { number: 32, code: '', guid: '', first: 0, last: 0, name: 'super' },
  userdata_info: { number: 33, code: '', guid: '', first: 0, last: 0, name: 'userdata' },
  current_super_bytes: 8321499136, new_super_last: 0, new_userdata_first: 0, new_userdata_bytes: 210 * 1073741824, super_part: 32, userdata_part: 33,
};

/** 浏览器预览：地址栏带 ?boardid=denied / unauthorized / fastboot 可模拟对应的失败。 */
function previewBoardId(method: BoardIdMethod): BoardIdOutcome {
  const scenario = new URLSearchParams(window.location.search).get('boardid');
  const devices = [{ serial: 'PREVIEW0123456789', state: scenario === 'unauthorized' ? 'unauthorized' : 'device' }];
  const passed = (labels: string[]) => labels.map((label) => ({ label, ok: true }));
  if (scenario === 'fastboot') {
    return {
      checks: [...passed(['准备 ADB 工具', '启动 ADB 服务']), { label: '查找手机', ok: false, detail: '手机处于 Fastboot 模式' }], devices: [],
      problem: { code: 'in_fastboot', title: '手机处于 Fastboot 模式', detail: 'Fastboot 模式下无法读取主板 ID。需要让手机开机进入系统（或进入第三方 Recovery），再通过 ADB 读取。', steps: ['点“重启进系统”，或长按电源键约 10 秒让手机重启', '开机后保持亮屏解锁，工具会自动重新读取'], actions: ['reboot_system'] },
    };
  }
  if (scenario === 'unauthorized') {
    return {
      checks: [...passed(['准备 ADB 工具', '启动 ADB 服务', '查找手机']), { label: 'USB 调试授权', ok: false, detail: '手机还没有允许这台电脑调试' }], devices,
      problem: { code: 'unauthorized', title: '手机还没有允许这台电脑调试', detail: '手机 PREVIEW0123456789 已连接，但 USB 调试授权还没通过。', steps: ['解锁手机屏幕，弹出“允许 USB 调试吗？”时，勾选“一律允许使用这台计算机进行调试”，再点“允许”', '没看到弹窗：拔掉数据线 → 开发者选项里点“撤销 USB 调试授权” → 重新插上', '点完允许后工具会自动重新读取'], actions: [] },
    };
  }
  const base = passed(['准备 ADB 工具', '启动 ADB 服务', '查找手机', 'USB 调试授权', ...(method === 'root' ? ['Root 授权'] : [])]);
  if (scenario === 'denied' && method === 'shell') {
    return {
      checks: [...base, { label: '读取主板 ID', ok: false, detail: '没有权限读取主板 ID 节点' }], devices,
      problem: {
        code: 'permission_denied', title: '没有权限读取主板 ID 节点',
        detail: '这台手机的系统（SELinux 安全策略）不允许普通 ADB 读取 /sys/devices/soc0/serial_number。这是系统限制，和数据线、驱动无关，换别的工具用普通 ADB 读也是同样结果。',
        steps: ['手机已 Root（Magisk / KernelSU / APatch）：点“用 Root 权限读取”，手机弹出授权时点“允许”', '没有 Root：重启进入第三方 Recovery（TWRP / OrangeFox），连上电脑后点“重新读取”，Recovery 下 ADB 默认就有读取权限', '没有刷第三方 Recovery：可以用 fastboot boot 临时启动适配本机型的 TWRP 镜像（不会写入手机），再读取'],
        actions: ['retry_root'], raw: 'cat: /sys/devices/soc0/serial_number: Permission denied',
      },
    };
  }
  return {
    checks: [...base, { label: '读取主板 ID', ok: true, detail: '3482937158（0xcf9a1f46）' }], devices,
    info: { serial_number: '3482937158', hex: '0xcf9a1f46', node: '/sys/devices/soc0/serial_number', adb_serial: 'PREVIEW0123456789', mode: 'device', model: '23116PN5BC', device: 'shennong', via_root: method === 'root' },
  };
}

/** 预览模式下“已解压”的状态；地址栏带 ?preview=ready 时直接视为已就绪。 */
const previewParam = typeof window !== 'undefined' ? new URLSearchParams(window.location.search).get('preview') : null;
let previewReady = previewParam === 'ready' || previewParam === 'official';

export const api = {
  getProfile: (): Promise<FlashProfile> => {
    if (isTauri()) return invoke('get_profile', {});
    return previewReady ? Promise.resolve(previewParam === 'official' ? previewOfficialProfile : previewProfile) : Promise.reject(new Error('未找到刷机配置（浏览器预览）'));
  },

  scanDevices: async (): Promise<DeviceSummary[]> => {
    if (isTauri()) return invoke('scan_devices', {});
    await wait(300);
    // 预览时地址栏带 ?devices=none 可模拟没有连接手机
    // ?devices=on / unauthorized / offline / mismatch / ported 模拟开机、未授权、未连通、机型不匹配、刷了第三方系统
    const scenario = previewQuery('devices');
    if (scenario === 'none') return [];
    const serial = 'PREVIEW0123456789';
    if (scenario === 'unauthorized' || scenario === 'offline') return [{ serial, mode: scenario }];
    if (scenario === 'on') return [{ serial, mode: 'device', product: 'shennong' }];
    if (scenario === 'mismatch') return [{ serial, mode: 'fastboot', product: 'houji', model_certain: true }];
    if (scenario === 'ported') return [{ serial, mode: 'device', product: 'PLK110', model_certain: false }];
    return [{ serial, mode: 'fastboot', product: 'shennong', model_certain: true }];
  },

  inspectPackage: async (zipPath: string): Promise<PackageInfo> => {
    if (isTauri()) return invoke('inspect_package_cmd', { zipPath });
    await wait(400);
    return {
      zip_path: zipPath, package_name: 'ColorOS 16 Porting for Xiaomi 14 Pro · Vanilla', display_name: 'Xiaomi 14 Pro',
      codenames: ['shennong', 'shennongpro'], total_bytes: 10453863473, file_count: 80,
      default_dest: 'E:\\rom\\Xiaomi14Pro_Vanilla', already_extracted: false, free_bytes: 120 * 1073741824,
    };
  },

  extractPackage: async (zipPath: string, destDir: string): Promise<string> => {
    if (isTauri()) return invoke('extract_package_cmd', { zipPath, destDir });
    const files = ['images/xbl.img', 'images/boot.img', 'images/super/system.new.dat', 'images/super/product.new.dat', 'images/super/vendor.new.dat'];
    const total = 10453863473;
    for (let i = 0; i <= 20; i++) {
      const fileIndex = Math.min(Math.floor((i / 20) * files.length), files.length - 1);
      emitPreview<ExtractProgressEvent>('extract_progress', { done_bytes: (total * i) / 20, total_bytes: total, file_index: fileIndex, file_count: 80, current: files[fileIndex] });
      await wait(80);
    }
    previewReady = true;
    return destDir;
  },
  /** 直接使用已解压的 ROM 目录，返回识别出的 ROM 根目录。 */
  useRomDir: async (dir: string): Promise<string> => {
    if (isTauri()) return invoke('use_rom_dir_cmd', { dir });
    await wait(300);
    previewReady = true;
    return dir;
  },
  usbDriverStatus: async (): Promise<UsbDriverStatus> => {
    if (isTauri()) return invoke('usb_driver_status_cmd');
    // 预览时地址栏带 ?driver=missing 可模拟手机插着但缺少驱动，?driver=absent 模拟还没装过驱动
    if (isMac) return { needed: false, installed: true, missing_devices: [] };
    const mode = previewQuery('driver');
    return { needed: true, installed: mode !== 'missing' && mode !== 'absent', missing_devices: mode === 'missing' ? ['Android'] : [] };
  },
  installUsbDriver: async (): Promise<UsbDriverInstallResult> => {
    if (isTauri()) return invoke('install_usb_driver_cmd');
    await wait(800);
    previewDriverInstalled?.();
    return { reboot_required: false, message: 'USB 驱动已安装' };
  },
  cancelExtract: (): Promise<void> => (isTauri() ? invoke('cancel_extract_cmd') : Promise.resolve()),
  destFreeSpace: (dest: string): Promise<number | null> =>
    isTauri() ? invoke('dest_free_space_cmd', { dest }) : Promise.resolve(null),

  /** 预览时地址栏带 ?link=slow / broken 模拟数据线很慢、试传断开 */
  diagnostics: async (chosenSerial: string | null): Promise<EnvReport> => {
    if (isTauri()) return invoke('run_diagnostics_cmd', { chosenSerial });
    await wait(600);
    // 预览时地址栏带 ?super=short 可模拟 super 容量不足
    // ?unlocked=no / unknown 模拟未解锁、读不到解锁状态
    const short = new URLSearchParams(window.location.search).get('super') === 'short';
    const superBytes = short ? 8321499136 : 17179869184;
    return { serial: 'preview', product: 'shennong', super_bytes: superBytes, super_required: 17179869184, super_ready: !short, is_userspace: false, anti_ok: true, unlocked: previewQuery('unlocked') === 'no' ? false : previewQuery('unlocked') === 'unknown' ? null : true, link: previewLink() };
  },
  runFlash: async (args: { chosenSerial: string | null; preserveData: boolean; confirmWord: string; reboot: boolean }): Promise<FlashOutcome> => {
    if (isTauri()) return invoke('run_flash_cmd', args);
    await simulateFlash(args.preserveData, args.reboot);
    const wipe = previewWipe(!args.preserveData);
    return { log_path: 'preview.log', rebooted: args.reboot && wipe !== 'failed', wipe };
  },
  /** 只清除用户数据（刷入结束时清除失败后重试），成功后按选项重启。 */
  wipeData: async (args: { chosenSerial: string | null; reboot: boolean }): Promise<FlashOutcome> => {
    if (isTauri()) return invoke('wipe_data_cmd', { ...args, confirmWord: 'WIPE' });
    emitPreview('log_line', 'fastboot -w');
    await wait(1200);
    // 预览里重试一次就成功，方便看两种状态
    return { log_path: 'preview-wipe.log', rebooted: args.reboot, wipe: 'done' };
  },
  runIdFlash: async (args: { chosenSerial: string | null; idFile: string; reboot: boolean; formatData?: boolean }): Promise<FlashOutcome> => {
    if (isTauri()) return invoke('run_id_flash_cmd', { formatData: false, ...args, confirmWord: 'ID' });
    const steps = ['连接手机', '校验机型', '进入 Fastbootd', '刷入 mi_ext', ...(args.formatData ? ['清除数据'] : []), ...(args.reboot ? ['重启手机'] : [])];
    await simulateExpand('id', steps);
    const wipe = previewWipe(Boolean(args.formatData));
    return { log_path: 'preview-id.log', rebooted: args.reboot && wipe !== 'failed', wipe };
  },
  /** 刷机包目录里文件名像 ID 补丁的文件。 */
  idCandidates: (): Promise<string[]> =>
    isTauri() ? invoke('id_candidates_cmd', {}) : Promise.resolve(['E:\\latest=rom\\shennong_ID_mi_ext.zip']),
  /** 按步骤读取主板 ID（soc0/serial_number），失败时结果里带有原因和解决办法。 */
  readBoardId: async (chosenSerial: string | null, method: BoardIdMethod, quiet = false): Promise<BoardIdOutcome> => {
    if (isTauri()) return invoke('read_board_id_cmd', { chosenSerial, method, quiet });
    await wait(700);
    return previewBoardId(method);
  },
  /** 执行读取主板 ID 给出的解决操作（安装驱动走 installUsbDriver）。 */
  boardIdFix: async (action: BoardIdFix, serial: string | null): Promise<string> => {
    if (isTauri()) return invoke('board_id_fix_cmd', { action, serial });
    await wait(500);
    return action === 'restart_adb' ? 'ADB 服务已重启' : '已发送重启命令，请等待手机开机并解锁屏幕';
  },
  runRootFlash: (args: { chosenSerial: string | null; imagePath: string; target: string; reboot: boolean }): Promise<FlashOutcome> =>
    invoke('run_root_flash_cmd', { ...args, confirmWord: 'ROOT' }),
  rootCandidates: (): Promise<RootCandidates> => {
    if (isTauri()) return invoke('root_candidates_cmd', {});
    return Promise.resolve({
      boot_images: ['D:\\Preview\\ROM\\images\\boot.img'],
      init_boot_images: ['D:\\Preview\\ROM\\images\\init_boot.img'],
      kernel_images: ['D:\\Preview\\ROM\\Image'],
      kpimg_images: ['D:\\Preview\\ROM\\kpimg-android'],
      kernelsu_modules: [],
    });
  },
  /** 修补并刷入 Root：KernelSU 修补 init_boot，APatch 修补 boot。usePackage 为 false 时用 imagePath，不需要刷机包。 */
  runRootTool: async (args: {
    chosenSerial: string | null; usePackage: boolean; method: RootMethod; imagePath: string;
    kernelPath: string; kmi: string; superKey: string; reboot: boolean;
  }): Promise<RootToolOutcome> => {
    if (isTauri()) return invoke('run_root_tool_cmd', args);
    const target = args.method === 'apatch' ? 'boot' : 'init_boot';
    await simulateExpand('root', [`修补 ${target}`, '连接手机', `刷入 ${target}`, ...(args.reboot ? ['重启手机'] : [])]);
    return { output_path: `D:\\Preview\\WrionFlashTool\\root-patch\\${args.method}\\patched.img`, source_path: args.imagePath || `D:\\Preview\\ROM\\images\\${target}.img`, method: args.method, target, log_path: 'preview-root.log', rebooted: args.reboot };
  },

  expandPlan: async (recovery: RecoveryChoice): Promise<ExpandPlan> => {
    if (isTauri()) return invoke('get_expand_plan_cmd', { recovery });
    await simulateExpand('plan', ['连接手机', '准备 Recovery', '进入 Recovery', '核对机型与权限', '准备分区工具', '读取分区表']);
    return previewPlan;
  },
  applyExpand: async (confirmWord: string, recovery: RecoveryChoice): Promise<string> => {
    if (isTauri()) return invoke('apply_expand_cmd', { confirmWord, recovery });
    await simulateExpand('apply', ['连接手机', '准备 Recovery', '进入 Recovery', '核对机型与权限', '准备分区工具', '读取分区表', '备份分区表', '清除数据', '重写分区表', '格式化 userdata']);
    return 'D:\\Preview\\ROM\\backup\\shennong-super-expand-20261010-170000.zip';
  },
  /** 预览时地址栏带 ?backups=none 模拟没有备份 */
  listBackups: (): Promise<BackupInfo[]> => (isTauri() ? invoke('list_backups_cmd', {}) : Promise.resolve(previewQuery('backups') === 'none' ? [] : previewBackups)),
  inspectBackup: (backupPath: string): Promise<BackupInfo> => invoke('inspect_backup_cmd', { backupPath }),
  restoreBackup: async (backupPath: string, confirmWord: string, recovery: RecoveryChoice): Promise<string> => {
    if (isTauri()) return invoke('restore_backup_cmd', { backupPath, confirmWord, recovery });
    await simulateExpand('restore', ['检查备份', '连接手机', '准备 Recovery', '进入 Recovery', '核对机型与权限', '准备分区工具', '核对分区布局', '写入官方分区表', '核对分区范围', '清除数据']);
    return '官方分区表恢复成功';
  },
  officialGptList: (): Promise<OfficialGptInfo[]> => (isTauri() ? invoke('official_gpt_list_cmd', {}) : Promise.resolve(previewQuery('gpt') === 'none' ? [] : previewGpt)),
  inspectOfficialGpt: (source: string): Promise<OfficialGptInfo> => invoke('inspect_official_gpt_cmd', { source }),
  restoreOfficialGpt: async (chosenSerial: string | null, source: string, confirmWord: string): Promise<GptRestoreOutcome> => {
    if (isTauri()) return invoke('restore_official_gpt_cmd', { chosenSerial, source, confirmWord });
    await simulateExpand('official', ['检查分区表文件', '连接手机', '核对机型', '核对分区布局', '写入官方分区表', '核对分区大小', '清除数据']);
    // ?gpt=same / old 模拟手机本来就是官方大小、手机是旧版布局
    if (previewQuery('gpt') === 'old') return { status: 'needs_upgrade', message: '手机现在是另一版分区布局，有 10 个分区的位置或大小不同。目前什么都没有写入。' };
    if (previewQuery('gpt') === 'same') return { status: 'unchanged', message: '手机的 Super 已经是官方大小，分区和数据都没有改动。' };
    return { status: 'restored', message: '官方分区表已写入并核对通过，手机停在 Fastboot 画面。' };
  },
  /** 手机是另一版布局时，在 Recovery 里连数据一起升级。返回电脑上的备份目录。 */
  upgradeOfficialGpt: async (source: string, confirmWord: string, recovery: RecoveryChoice): Promise<string> => {
    if (isTauri()) return invoke('upgrade_official_gpt_cmd', { source, confirmWord, recovery });
    await simulateExpand('upgrade', ['检查分区表文件', '连接手机', '准备 Recovery', '进入 Recovery', '核对机型与权限', '准备分区工具', '核对分区布局', '备份到电脑', '升级分区布局', '重启并核对', '清除数据']);
    return 'D:\\Preview\\ROM\\backup\\shennong-layout-upgrade-20261222-150000';
  },
  openFolder: (path: string): Promise<void> => invoke('open_folder_cmd', { path }),
  /** 在资源管理器中打开所在目录并选中该文件。 */
  revealPath: async (path: string): Promise<void> => {
    if (isTauri()) return invoke('reveal_path_cmd', { path });
  },
  /** 把扩容备份另存到 destDir（不能在刷机包目录内），写完会读回校验；返回副本路径。 */
  saveBackupCopy: async (backupPath: string, destDir: string): Promise<string> => {
    if (isTauri()) return invoke('save_backup_copy_cmd', { backupPath, destDir });
    await wait(400);
    return `${destDir}\\${backupPath.split(/[/\\]/).pop()}`;
  },

  checkUpdate: async (): Promise<UpdateInfo> => {
    if (isTauri()) return invoke('check_update_cmd', {});
    await wait(300);
    // 预览时地址栏带 ?update=1 模拟有新版本，?update=required 模拟必须更新
    const mode = new URLSearchParams(window.location.search).get('update');
    return {
      current: '2.0.0', latest: mode ? '2.1.0' : '2.0.0', available: Boolean(mode), required: mode === 'required', date: '2026-10-27',
      notes: ['小米 14 / 14 Pro 默认开启 16G Super 扩容', '内置 sgdisk，刷机包没带也能扩容', '启动时检查更新'],
      download_url: 'https://1815751734.share.123pan.cn/123pan/aVuzVv-vCBHH',
    };
  },

  openDownload: async (url: string): Promise<void> => {
    if (isTauri()) return invoke('open_download_cmd', { url });
    window.open(url, '_blank', 'noopener');
  },
};

export async function pickFile(name: string, extensions: string[]): Promise<string | null> {
  // 浏览器预览没有系统文件对话框，返回演示路径以便走完流程
  if (!isTauri()) return extensions.includes('zip') ? 'D:\\Downloads\\Xiaomi14Pro_Vanilla.zip' : 'D:\\Downloads\\magisk_patched.img';
  const picked = await open({ multiple: false, directory: false, filters: [{ name, extensions }] });
  return typeof picked === 'string' ? picked : null;
}

export async function pickFolder(): Promise<string | null> {
  if (!isTauri()) return 'E:\\rom\\Xiaomi14Pro_Vanilla';
  const picked = await open({ multiple: false, directory: true });
  return typeof picked === 'string' ? picked : null;
}
