import { useEffect, useState } from 'react';
import { subscribe } from './useFlashEvents';
import type { FlashPrepareEvent } from '../types';

/** 准备时间短于这个的分区（几 MB 的小分区）不单独显示“同时准备”，免得一闪而过。 */
const SHOW_AFTER_MS = 700;

export interface BackgroundPrep {
  name: string;
  percent: number;
  /** 已准备好，等刷到它 */
  ready: boolean;
}

/**
 * 刷写动态分区时，电脑在后台提前准备下一个分区的镜像。返回要显示的后台准备状态：
 * 正在准备（准备超过一小会儿才显示）或已准备好、还没轮到刷写；主流程正在等它、或已经刷到它时为空。
 * `flashing` 是主流程当前在刷的分区名。
 */
export function useBackgroundPrep(enabled: boolean, flashing: string | null): BackgroundPrep | null {
  const [event, setEvent] = useState<(FlashPrepareEvent & { since: number }) | null>(null);
  const [, setTick] = useState(0);

  useEffect(() => {
    if (!enabled) {
      setEvent(null);
      return;
    }
    return subscribe<FlashPrepareEvent>('flash_prepare', (e) => {
      setEvent((prev) => ({ ...e, since: prev && prev.name === e.name ? prev.since : Date.now() }));
    });
  }, [enabled]);

  // 刚开始准备时等 SHOW_AFTER_MS 再决定是否显示
  const young = event && !event.done && Date.now() - event.since < SHOW_AFTER_MS;
  useEffect(() => {
    if (!young || !event) return;
    const timer = window.setTimeout(() => setTick((t) => t + 1), SHOW_AFTER_MS - (Date.now() - event.since) + 20);
    return () => window.clearTimeout(timer);
  }, [young, event]);

  if (!enabled || !event || event.waited || young || event.name === flashing) return null;
  return { name: event.name, percent: event.done ? 100 : event.percent, ready: event.done };
}
