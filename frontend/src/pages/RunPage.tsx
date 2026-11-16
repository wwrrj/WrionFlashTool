import { Clock, Loader2, ShieldAlert, Usb } from 'lucide-react';
import { PageFrame } from '../components/PageFrame';
import { ProgressBar } from '../components/ProgressBar';
import { LogTail, StepTimeline } from '../components/StepTimeline';
import { useNow } from '../hooks/useFlashEvents';
import type { TimedActivity } from '../hooks/useFlashEvents';
import { formatDuration } from '../lib/format';
import { isMac } from '../lib/platform';
import { FLASH_STAGES } from '../wizard';
import type { FlashStageEvent, FlashStepEvent } from '../types';

interface RunPageProps {
  preparing: boolean;
  extraLabel: string | null;
  stage: FlashStageEvent | null;
  /** 逐条执行的进度：官方包的每条命令，或 FlashProfile 包的每个动态分区。 */
  step: FlashStepEvent | null;
  /** 后端上报的整体进度（0–100）；还没有上报时按阶段估算。 */
  percent: number | null;
  /** 当前正在做的事，例如 “正在发送 super（第 3/12 块，255 MB）”。 */
  activity: TimedActivity | null;
  /** 本次刷入开始的时间。 */
  startedAt: number;
  logs: string[];
  onShowLogs: () => void;
  /** 等待手机太久时，让用户打开安装 USB 驱动的提示。 */
  onInstallDriver: () => void;
}

/** 等待手机超过这么久还没出现，就提示可以安装驱动。 */
const SLOW_WAIT_MS = 20_000;
/** 同一个动作超过这么久没有变化，就显示它已经进行了多久，表明仍在工作。 */
const LONG_STEP_MS = 8_000;

export function RunPage({ preparing, extraLabel, stage, step, percent, activity, startedAt, logs, onShowLogs, onInstallDriver }: RunPageProps) {
  const now = useNow(true);
  const current = stage?.stage ?? 0;
  const total = FLASH_STAGES.length;
  const finished = current === total;
  const byStage = (Math.max(current - 1, 0) / total) * 100;
  const value = preparing ? 2 : finished ? 100 : Math.max(3, percent ?? byStage);
  const stepDetail = step ? `${step.label}（${step.index}/${step.total}）` : null;

  const title = extraLabel ?? (preparing ? '正在检查手机…' : '正在刷入，请耐心等待');
  const stepTime = activity ? now - activity.since : 0;
  const nowText = activity?.text ?? (preparing ? '正在读取手机信息…' : extraLabel ?? '正在准备…');
  const slowWait = Boolean(activity?.waiting) && stepTime > SLOW_WAIT_MS;
  // 写入系统分区时一块数据要传几十秒，期间没有更细的进度可以显示
  const bigTransfer = !preparing && !finished && (current === 4 || /super/i.test(step?.label ?? ''));

  return (
    <PageFrame stepNo={4} title={title} description="整个过程通常需要十几分钟，取决于电脑和数据线速度。">
      <div className="callout warn strong"><ShieldAlert size={17} /><span><b>请勿拔出数据线，也不要操作手机。</b>屏幕出现 Fastboot 或重启都是正常现象。</span></div>
      <section className="card">
        <ProgressBar percent={value} busy={!finished} label={preparing ? '设备预检' : stage?.title || FLASH_STAGES[Math.max(0, current - 1)].name} />
        <div className="now-row" aria-live="polite">
          <Loader2 size={14} className="spin" />
          <span className="now-text" title={nowText}>
            {nowText}
            {!activity?.waiting && stepTime > LONG_STEP_MS && <em> · 这一步已进行 {formatDuration(stepTime)}</em>}
          </span>
          <span className="now-clock" title="本次刷入已用时"><Clock size={13} /> {formatDuration(now - startedAt)}</span>
        </div>
        {slowWait && (isMac ? (
          <div className="callout info wait-help">
            <Usb size={16} />
            <span>手机重启后一直没有被电脑识别？请看手机屏幕是否停在 Fastboot 界面；如果是，换一个 USB 口或数据线重新插上（不要用扩展坞），识别后会自动继续。</span>
          </div>
        ) : (
          <div className="callout info wait-help">
            <Usb size={16} />
            <span>手机重启后一直没有被电脑识别？多半是缺少这个模式的 USB 驱动。安装后会自动继续，不需要重新开始。</span>
            <button className="btn small" onClick={onInstallDriver}>安装 USB 驱动</button>
          </div>
        ))}
        {bigTransfer && !slowWait && (
          <p className="now-hint">系统分区体积很大，会分成多块依次传输，每一块需要几十秒，期间百分比不会变化。只要上面的计时在走，就是在正常刷入。</p>
        )}
        <StepTimeline
          steps={FLASH_STAGES}
          current={preparing ? -1 : finished ? total : current - 1}
          detail={stepDetail}
        />
      </section>
      <LogTail logs={logs} onShowLogs={onShowLogs} />
    </PageFrame>
  );
}
