export const GIB = 1073741824;

export const formatGiB = (bytes?: number | null) =>
  typeof bytes === 'number' && bytes > 0 ? `${(bytes / GIB).toFixed(1)} GiB` : '—';

export const errorMessage = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

export const shortSerial = (serial?: string) =>
  !serial ? '未选择设备' : serial.length > 22 ? `${serial.slice(0, 10)}…${serial.slice(-8)}` : serial;

/** 时长显示为 m:ss，例如 3:07。 */
export const formatDuration = (ms: number) => {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`;
};

/** 字节数显示为 MB / GB，例如 312 MB、1.25 GB。 */
export const formatBytes = (bytes: number) =>
  bytes >= 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : `${Math.round(bytes / 1e6)} MB`;

/** 剩余时间：一分钟以内显示“12 秒”，更长显示 m:ss。向上取整，快结束时显示“1 秒”而不是“0 秒”。 */
export const formatEta = (secs: number) => {
  const total = Math.max(1, Math.ceil(secs));
  return total < 60 ? `${total} 秒` : formatDuration(total * 1000);
};

/** 传输速度，例如 38.5 MB/s。 */
export const formatSpeed = (bytesPerSec: number) =>
  bytesPerSec >= 1e6 ? `${(bytesPerSec / 1e6).toFixed(1)} MB/s` : `${Math.round(bytesPerSec / 1e3)} KB/s`;

export const baseName = (path: string) => path.split(/[/\\]/).pop() || path;

export const MODE_LABELS: Record<string, string> = {
  fastbootd: 'Fastbootd',
  fastboot: 'Fastboot',
  device: '已开机',
  recovery: 'Recovery',
  sideload: 'Sideload',
  unauthorized: '等待授权',
  offline: '未连通',
};

export const modeLabel = (mode?: string) => (mode ? MODE_LABELS[mode] ?? mode : '未连接');
