import { ScrollText } from 'lucide-react';

interface LogButtonProps {
  count: number;
  /** 刷入看起来卡住了：按钮变成强调色并轻轻提示，引导用户打开日志。 */
  attention?: boolean;
  onClick: () => void;
}

/** 页面右上角的日志入口。进度界面已经足够详细，日志只在需要排查时打开。 */
export function LogButton({ count, attention = false, onClick }: LogButtonProps) {
  return (
    <button
      type="button"
      className={`log-btn${attention ? ' attention' : ''}`}
      onClick={onClick}
      title="查看完整运行日志"
      aria-label={`查看日志，共 ${count} 条`}
    >
      <ScrollText size={13} />
      <span>日志</span>
      {count > 0 && <em>{count > 999 ? '999+' : count}</em>}
    </button>
  );
}
