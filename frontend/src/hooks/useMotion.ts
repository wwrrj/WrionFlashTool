import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { Expectation } from '../types';

const REDUCED_QUERY = '(prefers-reduced-motion: reduce)';

/** 系统是否开启了“减少动态效果”。 */
export function usePrefersReducedMotion() {
  const [reduced, setReduced] = useState(
    () => typeof window !== 'undefined' && Boolean(window.matchMedia?.(REDUCED_QUERY).matches),
  );
  useEffect(() => {
    const query = window.matchMedia?.(REDUCED_QUERY);
    if (!query) return;
    const update = () => setReduced(query.matches);
    query.addEventListener('change', update);
    return () => query.removeEventListener('change', update);
  }, []);
  return reduced;
}

/** 追赶目标值的时间常数（秒）：越大越柔和，越小越跟手。跳变约 1 秒内平稳追上。 */
const TAU = 0.32;
/** 按预计用时前进时最多走完差距的这么多，剩下的等真实进度，不会冲过头再停住。 */
const GLIDE_CAP = 0.92;

const clamp = (value: number) => Math.max(0, Math.min(100, Number.isFinite(value) ? value : 0));

interface Glide {
  from: number;
  to: number;
  secs: number;
  /** performance.now() 时刻 */
  t0: number;
}

/**
 * 进度条动画：每帧把显示值指数逼近目标值，目标跳变时平稳追上，而不是一格一格地跳；
 * 有预计用时（手机写入期间没有任何进度输出）时，目标按时间缓慢前进，写完后接上真实进度。
 * 显示值只增不减；目标明显变小视为重新开始，直接跳过去。
 */
class ProgressAnimator {
  shown: number;
  goal: number;
  glide: Glide | null = null;
  reduced = false;
  private raf = 0;
  private last = 0;
  private shownInt = -1;
  private bar: HTMLElement | null = null;
  private text: HTMLElement | null = null;
  private track: HTMLElement | null = null;

  constructor(initial: number) {
    this.shown = this.goal = clamp(initial);
  }

  attach(bar: HTMLElement | null, text: HTMLElement | null, track: HTMLElement | null) {
    if (text !== this.text) this.shownInt = -1;
    this.bar = bar;
    this.text = text;
    this.track = track;
    this.paint();
    this.kick();
  }

  detach() {
    cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.bar = this.text = this.track = null;
  }

  setTarget(value: number) {
    const target = clamp(value);
    if (target < this.goal - 1) {
      this.goal = this.shown = target;
      this.glide = null;
      this.paint();
      return;
    }
    this.goal = Math.max(this.goal, target);
    if (this.glide && this.goal >= this.glide.to) this.glide = null;
    this.kick();
  }

  setExpect(expect: Expectation | null) {
    const to = typeof expect?.percent === 'number' ? clamp(expect.percent) : null;
    this.glide = expect && to !== null && expect.secs > 0 && to > this.goal
      ? { from: this.goal, to, secs: expect.secs, t0: performance.now() }
      : null;
    this.kick();
  }

  private kick() {
    if (!this.raf && this.bar) {
      this.last = 0;
      this.raf = requestAnimationFrame(this.tick);
    }
  }

  private tick = (time: number) => {
    const dt = this.last ? Math.min(0.1, (time - this.last) / 1000) : 1 / 60;
    this.last = time;
    const glide = this.glide;
    if (glide) {
      const x = (performance.now() - glide.t0) / 1000 / glide.secs;
      // 1 - e^(-2x)：到预计时间时走完约 80%，之后越走越慢
      this.goal = Math.max(this.goal, glide.from + (glide.to - glide.from) * GLIDE_CAP * (1 - Math.exp(-2 * x)));
    }
    const k = this.reduced ? 1 : 1 - Math.exp(-dt / TAU);
    this.shown += (this.goal - this.shown) * k;
    if (Math.abs(this.goal - this.shown) < 0.01) this.shown = this.goal;
    this.paint();
    this.raf = this.shown !== this.goal || this.glide ? requestAnimationFrame(this.tick) : 0;
  };

  private paint() {
    if (this.bar) this.bar.style.width = `${this.shown}%`;
    const int = Math.floor(this.shown);
    if (int !== this.shownInt) {
      this.shownInt = int;
      if (this.text) this.text.textContent = `${int}%`;
      this.track?.setAttribute('aria-valuenow', String(int));
    }
  }
}

/**
 * 平滑进度条：返回进度条、百分比文字和轨道的 ref。动画直接修改 DOM，
 * 不会让 React 每帧重新渲染；这三个元素不要再由 React 设置宽度和文字。
 */
export function useSmoothProgress(target: number, expect?: Expectation | null) {
  const barRef = useRef<HTMLSpanElement>(null);
  const textRef = useRef<HTMLElement>(null);
  const trackRef = useRef<HTMLDivElement>(null);
  const reduced = usePrefersReducedMotion();
  const [animator] = useState(() => new ProgressAnimator(target));

  // 每次渲染都重新挂一次：百分比文字可能随 detail 有无而出现、消失
  useLayoutEffect(() => {
    animator.attach(barRef.current, textRef.current, trackRef.current);
  });
  useEffect(() => () => animator.detach(), [animator]);
  useEffect(() => { animator.reduced = reduced; }, [animator, reduced]);
  useEffect(() => { animator.setTarget(target); }, [animator, target]);
  useEffect(() => { animator.setExpect(expect ?? null); }, [animator, expect]);

  return { barRef, textRef, trackRef };
}
