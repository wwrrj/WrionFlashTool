import { useEffect, useState } from 'react';
import { subscribe } from './useFlashEvents';
import type { FlashActivityEvent } from '../types';

/** 低于这个速度（字节/秒）多半是接触不良；USB 2.0 正常在 30 MB/s 左右。与后端 link.rs 一致。 */
const SLOW_BYTES_PER_S = 8 * 1024 * 1024;
/** 小镜像一闪而过，测不准，不参与判断。 */
const MIN_TOTAL_BYTES = 32 * 1024 * 1024;
/** 连续慢这么久才提醒，恢复这么久才收起，避免来回闪。 */
const SLOW_FOR_MS = 6000;
const RECOVER_FOR_MS = 4000;

/** 刷入时传输持续很慢，返回当前速度；正常时为 null。 */
export function useSlowLink(enabled: boolean): number | null {
  const [slow, setSlow] = useState<number | null>(null);
  useEffect(() => {
    if (!enabled) {
      setSlow(null);
      return;
    }
    let slowSince = 0;
    let goodSince = 0;
    return subscribe<FlashActivityEvent>('flash_activity', (activity) => {
      const d = activity?.detail;
      if (d?.kind !== 'send' || !d.speed || d.total < MIN_TOTAL_BYTES) return;
      const now = Date.now();
      if (d.speed < SLOW_BYTES_PER_S) {
        goodSince = 0;
        slowSince = slowSince || now;
        if (now - slowSince >= SLOW_FOR_MS) setSlow(d.speed);
      } else {
        slowSince = 0;
        goodSince = goodSince || now;
        if (now - goodSince >= RECOVER_FOR_MS) setSlow(null);
      }
    });
  }, [enabled]);
  return slow;
}
