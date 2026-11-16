import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../lib/api';
import { errorMessage } from '../lib/format';
import { isMac } from '../lib/platform';
import type { UsbDriverInstallResult, UsbDriverStatus } from '../types';

/**
 * Android USB 驱动状态。挂载时检测一次；poll 为 true 时每隔一段时间在后台重新检测
 * “手机插上了但缺驱动”（查询较慢，只在找不到手机时轮询）。
 */
export function useUsbDriver(poll: boolean) {
  const [status, setStatus] = useState<UsbDriverStatus | null>(null);
  const [installing, setInstalling] = useState(false);
  const [result, setResult] = useState<UsbDriverInstallResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);

  const refresh = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    try { setStatus(await api.usbDriverStatus()); } catch { /* 检测失败不影响刷机 */ } finally { inFlight.current = false; }
  }, []);

  useEffect(() => { void refresh(); }, [refresh]);

  useEffect(() => {
    if (!poll) return;
    const timer = window.setInterval(() => void refresh(), 10000);
    return () => window.clearInterval(timer);
  }, [poll, refresh]);

  const install = useCallback(async () => {
    setInstalling(true);
    setError(null);
    setResult(null);
    try {
      setResult(await api.installUsbDriver());
      await refresh();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setInstalling(false);
    }
  }, [refresh]);

  /** 这个系统是否需要安装驱动；还没查到状态时按系统猜（macOS 不需要）。 */
  const needed = status ? status.needed : !isMac;
  return { status, needed, installing, result, error, install };
}
