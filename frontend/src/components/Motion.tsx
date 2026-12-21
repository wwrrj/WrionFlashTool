import { useEffect, useRef, useState, type AnimationEvent, type ReactNode } from 'react';

interface SwapTextProps {
  text: ReactNode;
  /**
   * 什么时候算“换成了新内容”：swapKey 变化时旧内容淡出、新内容淡入；
   * swapKey 不变时原地更新（例如“已等待 N 秒”每秒变化，不必每秒过渡）。默认取文字本身。
   */
  swapKey?: string;
  className?: string;
  title?: string;
}

/** 离场的旧内容最长保留这么久（动画结束事件没来时兜底，例如系统关闭了动画）。 */
const LEAVE_MS = 450;

/** 内容变化时，旧内容向上淡出、新内容从下方淡入，两者叠在同一位置，不会挤动布局。 */
export function SwapText({ text, swapKey, className, title }: SwapTextProps) {
  const key = swapKey ?? (typeof text === 'string' || typeof text === 'number' ? String(text) : '');
  const [layer, setLayer] = useState<{ key: string; id: number; prev: { id: number; node: ReactNode } | null }>(
    { key, id: 0, prev: null },
  );
  // 最近一次显示在屏幕上的内容：换内容时它就是离场的旧内容（带着最后一刻的数字）
  const shown = useRef<ReactNode>(text);
  if (layer.key !== key) {
    setLayer({ key, id: layer.id + 1, prev: { id: layer.id, node: shown.current } });
  }
  useEffect(() => { shown.current = text; });

  const prevId = layer.prev?.id;
  useEffect(() => {
    if (prevId === undefined) return;
    const timer = window.setTimeout(() => setLayer((l) => (l.prev?.id === prevId ? { ...l, prev: null } : l)), LEAVE_MS);
    return () => window.clearTimeout(timer);
  }, [prevId]);
  const onLeft = (e: AnimationEvent) => {
    // 只认自己的动画结束，内部元素（例如进度条）的动画事件会冒泡上来
    if (e.target === e.currentTarget) setLayer((l) => (l.prev?.id === prevId ? { ...l, prev: null } : l));
  };

  return (
    <span className={`swap${className ? ` ${className}` : ''}`} title={title}>
      {layer.prev && (
        <span key={layer.prev.id} className="swap-layer swap-out" aria-hidden onAnimationEnd={onLeft}>
          {layer.prev.node}
        </span>
      )}
      <span key={layer.id} className={`swap-layer${layer.id ? ' swap-in' : ''}`}>{text}</span>
    </span>
  );
}

interface RevealProps {
  open: boolean;
  children: ReactNode;
  className?: string;
}

/** 展开 / 收起：高度和透明度一起平滑过渡；收起过程中继续显示最后的内容，不会先变空再收起。 */
export function Reveal({ open, children, className }: RevealProps) {
  const kept = useRef<ReactNode>(null);
  useEffect(() => {
    if (open) kept.current = children;
  });
  return (
    <div className={`reveal${open ? ' open' : ''}${className ? ` ${className}` : ''}`} aria-hidden={open ? undefined : true} inert={!open}>
      <div className="reveal-inner">{open ? children : kept.current}</div>
    </div>
  );
}
