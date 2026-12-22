import { useCallback, useEffect, useRef, useState } from 'react';
import { api, isTauri } from '../lib/api';
import type { DeviceSummary } from '../types';

/** 一分钟内手机自己断开这么多次，就提醒数据线可能接触不良。 */
const DROP_LIMIT = 2;
const DROP_WINDOW_MS = 60_000;

/** 设备列表。active 为 true 时每隔几秒自动刷新，用户不需要手动点刷新。 */
export function useDevices(enabled: boolean, active: boolean) {
  const [devices, setDevices] = useState<DeviceSummary[]>([]);
  const [selectedSerial, setSelectedSerial] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const [scanError, setScanError] = useState<string | null>(null);
  const inFlight = useRef(false);
  /** 上次扫描到的序列号，以及最近几次手机从列表里消失的时间。这个页面不会让手机重启，消失就是断开。 */
  const seen = useRef<string[]>([]);
  const drops = useRef<number[]>([]);
  const [flapping, setFlapping] = useState(() => !isTauri() && new URLSearchParams(window.location.search).get('link') === 'flap');

  const scan = useCallback(async () => {
    if (!enabled || inFlight.current) return;
    inFlight.current = true;
    setScanning(true);
    try {
      const next = await api.scanDevices();
      setDevices(next);
      if (isTauri()) {
        const now = Date.now();
        const serials = next.filter((d) => d.mode !== 'offline').map((d) => d.serial);
        if (seen.current.some((s) => !serials.includes(s))) drops.current.push(now);
        seen.current = serials;
        drops.current = drops.current.filter((t) => now - t < DROP_WINDOW_MS);
        setFlapping(drops.current.length >= DROP_LIMIT);
      }
      setScanError(null);
      setSelectedSerial((prev) => (prev && next.some((d) => d.serial === prev) ? prev : next[0]?.serial ?? null));
    } catch (e) {
      setScanError(e instanceof Error ? e.message : String(e));
    } finally {
      inFlight.current = false;
      setScanning(false);
    }
  }, [enabled]);

  useEffect(() => {
    if (!enabled || !active) return;
    // 离开过这个页面，期间手机可能正常重启过，重新开始计数
    seen.current = [];
    drops.current = [];
    void scan();
    if (!isTauri()) return;
    const timer = window.setInterval(() => void scan(), 4000);
    return () => window.clearInterval(timer);
  }, [enabled, active, scan]);

  const current = devices.find((d) => d.serial === selectedSerial) ?? devices[0];
  return { devices, current, selectedSerial, setSelectedSerial, scanning, scanError, scan, flapping };
}
