import { SwapText } from './Motion';
import { useSmoothProgress } from '../hooks/useMotion';
import type { Expectation } from '../types';

interface ProgressBarProps {
  percent: number;
  label?: string;
  detail?: string;
  /** 正在进行：进度条带流动条纹，即使百分比暂时不变也能看出没有卡死。 */
  busy?: boolean;
  /** 标签换成新文字时淡入淡出。只用于不常变化的文字（例如阶段名），频繁变化的文字不要开。 */
  swapLabel?: boolean;
  /** 预计约 secs 秒后到达 percent（手机写入期间），进度条据此继续平滑前进。 */
  expect?: Expectation | null;
}

/** 进度条：数值变化时平滑追上，不会一格一格地跳；百分比文字随动画实时变化。 */
export function ProgressBar({ percent, label, detail, busy, swapLabel, expect }: ProgressBarProps) {
  const { barRef, textRef, trackRef } = useSmoothProgress(percent, expect);
  return (
    <div className="progress">
      {(label || detail) && (
        <div className="progress-meta">
          {swapLabel ? <SwapText className="progress-label" text={label ?? ''} /> : <span>{label}</span>}
          {/* 没有自定义说明时，百分比由动画直接写入 */}
          {detail ? <b>{detail}</b> : <b ref={textRef} />}
        </div>
      )}
      <div ref={trackRef} className={`progress-track ${busy ? 'busy' : ''}`} role="progressbar" aria-valuemin={0} aria-valuemax={100}>
        <span ref={barRef} />
      </div>
    </div>
  );
}
