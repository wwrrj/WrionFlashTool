import { useCallback, useEffect, useRef, useState } from 'react';
import { subscribe } from './useFlashEvents';
import type { DetailProgress, FlashActivityEvent } from '../types';

/** 一段有进度的工作持续这么久还没结束，才展开进度明细；小分区一闪而过，不展开。 */
const OPEN_AFTER_MS = 650;
/** 同一项工作里这么久没有新的进度明细（例如刷机包自带的旧版 img2simg 没有进度），收起。 */
const IDLE_CLOSE_MS = 1500;
/**
 * 换到下一项工作后，上一项的结果（“发送完成”）至少再显示这么久：
 * 下一项也是大分区就直接换成它的进度，不收起再展开；否则平滑收起成一行。
 */
const NEXT_UNIT_GRACE_MS = 900;
/** 同一阶段里数字最快这么久刷新一次，太快了看不清；阶段变化和完成时立即刷新。 */
const CONTENT_REFRESH_MS = 250;

export interface DetailRow {
  /** 是否展开 */
  open: boolean;
  /** 正在显示的明细；收起后保留最后的内容，收起动画期间仍然可见 */
  detail: DetailProgress | null;
  /** 明细属于哪一项工作 */
  unit: number | null;
}

const CLOSED: DetailRow = { open: false, detail: null, unit: null };

/** 同一个 key 的明细原地更新数字；key 变了（换阶段、换分块、换分区）界面做淡入淡出。 */
export const detailKey = (unit: number | null, detail: DetailProgress) =>
  `${unit ?? ''}:${detail.kind}:${detail.chunk?.[0] ?? 0}`;

/**
 * 决定进度明细行什么时候展开、显示什么、什么时候收起。
 *
 * - 一段工作（还原、压缩、校验、发送某一块…）连续报告进度超过 OPEN_AFTER_MS 才展开；
 * - 展开后跟随同一项工作的各个阶段，阶段之间短暂没有明细（例如“发送”和“写入”之间）不收起；
 * - 换到下一项工作时先保留上一项的结果，下一项也很大就接着显示，否则收起。
 *
 * 直接订阅后端事件逐条处理：事件挨得很近时 React 会把几次状态更新合并成一次渲染，
 * 经过 React 状态传递会丢掉中间的事件（例如“写入完成”紧接着就是下一个分区）。
 * `enabled` 为 false（预检、刷完、重新开始）时收起并忘掉之前的内容。
 */
export function useDetailRow(enabled: boolean): DetailRow {
  const [row, setRow] = useState<DetailRow>(CLOSED);
  const shown = useRef<DetailRow>(CLOSED);
  const latest = useRef<FlashActivityEvent | null>(null);
  const on = useRef(enabled);
  const timer = useRef(0);
  const track = useRef({
    /** 最近一条动作所属的工作项，以及第一次见到它的时间 */
    unit: null as number | null,
    unitAt: 0,
    /** 这一项工作最近的明细，及收到的时间 */
    detail: null as DetailProgress | null,
    detailAt: 0,
    /** 当前这段连续进行中的明细从什么时候开始（0 表示眼下没有进行中的明细） */
    liveSince: 0,
    /** 上一次刷新显示内容的时间 */
    contentAt: 0,
    /** 正在显示的那一项工作从什么时候起已经不是当前工作（0 表示仍是当前工作） */
    leftAt: 0,
  });

  const evaluate = useCallback(() => {
    window.clearTimeout(timer.current);
    const now = Date.now();
    const a = latest.current;
    const t = track.current;
    const cur = shown.current;
    let next = cur;
    let wake = Infinity;
    const live = t.liveSince > 0;
    const qualifies = live && now - t.liveSince >= OPEN_AFTER_MS;
    const qualifyAt = live && !qualifies ? t.liveSince + OPEN_AFTER_MS : Infinity;
    const showLatest = () => {
      next = { open: true, unit: t.unit, detail: t.detail };
      t.contentAt = now;
      t.leftAt = 0;
    };

    if (!on.current || !a || a.waiting) {
      if (cur.open) next = { ...cur, open: false };
    } else if (cur.open && cur.unit === t.unit) {
      // 同一项工作：跟随最新的明细
      const d = t.detail;
      if (d && d !== cur.detail) {
        const due = t.contentAt + CONTENT_REFRESH_MS;
        const changed = !cur.detail || detailKey(t.unit, d) !== detailKey(cur.unit, cur.detail);
        if (changed || d.done >= d.total || now >= due) showLatest();
        else wake = due;
      }
      if (!a.detail) {
        if (now - t.detailAt >= IDLE_CLOSE_MS) next = { ...next, open: false };
        else wake = Math.min(wake, t.detailAt + IDLE_CLOSE_MS);
      }
    } else if (cur.open) {
      // 已经换到下一项工作：它也足够大就直接接上，否则等一会儿后收起。
      // 等待从显示的那一项结束时算起，后面连着几个小分区也不会一直推迟收起
      if (!t.leftAt) {
        t.leftAt = now;
        // 上一项已经结束：没来得及显示完成状态的明细按完成显示，不会停在“正在写入…”
        const d = cur.detail;
        if (d && d.done < d.total) next = { ...cur, detail: { ...d, done: d.total, eta_secs: null } };
      }
      if (qualifies && t.detail) showLatest();
      else if (now - t.leftAt < NEXT_UNIT_GRACE_MS) wake = Math.min(t.leftAt + NEXT_UNIT_GRACE_MS, qualifyAt);
      else if (qualifyAt < Infinity) wake = qualifyAt;
      else next = { ...next, open: false };
    } else if (qualifies && t.detail) {
      showLatest();
    } else {
      wake = qualifyAt;
    }

    if (!next.open) t.leftAt = 0;
    if (next !== cur) {
      shown.current = next;
      setRow(next);
    }
    if (wake < Infinity) timer.current = window.setTimeout(evaluate, Math.max(16, wake - now));
  }, []);

  const onActivity = useCallback((activity: FlashActivityEvent | null) => {
    latest.current = activity;
    const t = track.current;
    const now = Date.now();
    const unit = activity?.unit ?? null;
    if (unit !== t.unit) {
      t.unit = unit;
      t.unitAt = now;
      t.detail = null;
      t.detailAt = 0;
      t.liveSince = 0;
    }
    const d = activity?.detail ?? null;
    if (d) {
      t.detail = d;
      t.detailAt = now;
      t.liveSince = d.done < d.total ? t.liveSince || now : 0;
    } else {
      t.liveSince = 0;
    }
    evaluate();
  }, [evaluate]);

  useEffect(() => subscribe<FlashActivityEvent>('flash_activity', onActivity), [onActivity]);

  useEffect(() => {
    on.current = enabled;
    if (!enabled) onActivity(null);
    else evaluate();
  }, [enabled, evaluate, onActivity]);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  return row;
}
