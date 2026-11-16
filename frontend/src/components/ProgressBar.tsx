interface ProgressBarProps {
  percent: number;
  label?: string;
  detail?: string;
  /** 正在进行：进度条带流动条纹，即使百分比暂时不变也能看出没有卡死。 */
  busy?: boolean;
}

export function ProgressBar({ percent, label, detail, busy }: ProgressBarProps) {
  const value = Math.max(0, Math.min(100, percent));
  return (
    <div className="progress">
      {(label || detail) && <div className="progress-meta"><span>{label}</span><b>{detail ?? `${Math.floor(value)}%`}</b></div>}
      <div className={`progress-track ${busy ? 'busy' : ''}`} role="progressbar" aria-valuenow={Math.floor(value)} aria-valuemin={0} aria-valuemax={100}>
        <span style={{ width: `${value}%` }} />
      </div>
    </div>
  );
}
