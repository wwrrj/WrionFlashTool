import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { isTauri, onPreview } from '../lib/api';
import type { DriverMissingEvent, FlashActivityEvent, FlashStageEvent, FlashStepEvent, PartitionProgressEvent } from '../types';

/** 订阅后端推送的事件：Tauri 里用 listen，浏览器预览里用 api 派发的同名窗口事件。 */
export function subscribe<T>(name: string, handler: (payload: T) => void) {
  if (!isTauri()) return onPreview<T>(name, handler);
  const sub = listen<T>(name, (e) => handler(e.payload));
  return () => { void sub.then((off) => off()).catch(() => undefined); };
}

/** 当前动作，以及它从什么时候开始（用来显示“这一步已进行多久”）。 */
export type TimedActivity = FlashActivityEvent & { since: number };

/** 后端实时上报的当前动作（正在发送哪个分区的第几块、正在等待手机等）。 */
export function useFlashActivity() {
  const [activity, setActivity] = useState<TimedActivity | null>(null);
  const reset = useCallback(() => setActivity(null), []);
  useEffect(() => subscribe<FlashActivityEvent>('flash_activity', (e) => {
    setActivity((prev) => {
      // 等待时文字每秒都在变（已等待 N 秒），算同一个动作
      const same = prev && (prev.text === e.text || (prev.waiting && e.waiting));
      return { ...e, since: same ? prev.since : Date.now() };
    });
  }), []);
  return { activity, reset };
}

/**
 * 限制界面刷新频率：值变化很快时（小分区几十毫秒就刷完一个），最多每 `ms` 毫秒
 * 显示一次新值，最后一次变化总会显示出来。避免文字频繁跳动、看起来像闪屏。
 */
export function useSteady<T>(value: T, ms: number): T {
  const [shown, setShown] = useState(value);
  const lastAt = useRef(0);
  useEffect(() => {
    const wait = lastAt.current + ms - Date.now();
    if (wait <= 0) {
      lastAt.current = Date.now();
      setShown(value);
      return;
    }
    const timer = window.setTimeout(() => {
      lastAt.current = Date.now();
      setShown(value);
    }, wait);
    return () => window.clearTimeout(timer);
  }, [value, ms]);
  return shown;
}

/** 每秒更新一次的当前时间，用于显示已用时；active 为 false 时停止。 */
export function useNow(active: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [active]);
  return now;
}

/** 订阅后端推送的日志、阶段、当前动作和整体进度。 */
export function useFlashEvents() {
  const [logs, setLogs] = useState<string[]>([]);
  const [stage, setStage] = useState<FlashStageEvent | null>(null);
  const [partition, setPartition] = useState<PartitionProgressEvent | null>(null);
  const [step, setStep] = useState<FlashStepEvent | null>(null);
  /** 整体进度（0–100）：只增不减，由阶段、步骤和实时动作里带的 percent 推进。 */
  const [percent, setPercent] = useState<number | null>(null);
  const [driverMissing, setDriverMissing] = useState<DriverMissingEvent | null>(null);
  const { activity, reset: resetActivity } = useFlashActivity();

  const addLog = useCallback((line: string) => setLogs((prev) => [...prev, line].slice(-2000)), []);
  const resetProgress = useCallback(() => {
    setStage(null); setPartition(null); setStep(null); setPercent(null); resetActivity();
  }, [resetActivity]);

  useEffect(() => {
    const advance = (value?: number | null) => {
      if (typeof value === 'number') setPercent((prev) => Math.max(prev ?? 0, value));
    };
    const offs = [
      subscribe<string>('log_line', addLog),
      subscribe<FlashStageEvent>('flash_stage', (e) => { setStage(e); advance(e.percent); }),
      subscribe<PartitionProgressEvent>('partition_progress', setPartition),
      subscribe<FlashStepEvent>('flash_step', (e) => { setStep(e); advance(e.percent); }),
      subscribe<FlashActivityEvent>('flash_activity', (e) => advance(e.percent)),
      subscribe<DriverMissingEvent | null>('driver_missing', setDriverMissing),
    ];
    return () => offs.forEach((off) => off());
  }, [addLog]);

  return { logs, setLogs, addLog, stage, partition, step, percent, activity, driverMissing, setDriverMissing, resetProgress };
}
