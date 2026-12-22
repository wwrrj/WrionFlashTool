import { useEffect, useState } from 'react';
import { Clock, Layers, Loader2, ScrollText, ShieldAlert, Usb } from 'lucide-react';
import { DetailReveal } from '../components/ActivityDetail';
import { Reveal, SwapText } from '../components/Motion';
import { PageFrame } from '../components/PageFrame';
import { PhoneAside } from '../components/PhoneMirror';
import { ProgressBar } from '../components/ProgressBar';
import { LogButton } from '../components/LogButton';
import { StepTimeline } from '../components/StepTimeline';
import { useBackgroundPrep } from '../hooks/useBackgroundPrep';
import { useDetailRow } from '../hooks/useDetailRow';
import { useSlowLink } from '../hooks/useSlowLink';
import { useNow, useSteady } from '../hooks/useFlashEvents';
import type { TimedActivity } from '../hooks/useFlashEvents';
import { formatDuration, formatSpeed } from '../lib/format';
import { isMac } from '../lib/platform';
import { FLASH_STAGES } from '../wizard';
import type { FlashStageEvent, FlashStepEvent } from '../types';

interface RunPageProps {
  preparing: boolean;
  extraLabel: string | null;
  /** 小米官方包全程在 Fastboot 里刷入，不会切换到 Fastbootd。 */
  official: boolean;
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
/** 当前动作文字最快这么久换一次：小分区连续刷写时文字依次淡入淡出，而不是闪烁。 */
const ACTIVITY_REFRESH_MS = 400;
/** 这么久既没有新的进度事件，也没有新的日志，就认为可能卡住了，引导用户查看日志。 */
const STALL_MS = 60_000;

export function RunPage({ preparing, extraLabel, official, stage, step, percent, activity: liveActivity, startedAt, logs, onShowLogs, onInstallDriver }: RunPageProps) {
  const activity = useSteady(liveActivity, ACTIVITY_REFRESH_MS);
  const now = useNow(true);
  const current = stage?.stage ?? 0;
  const total = FLASH_STAGES.length;
  const finished = current === total;
  const running = !preparing && !finished;
  const byStage = (Math.max(current - 1, 0) / total) * 100;
  const value = preparing ? 2 : finished ? 100 : Math.max(3, percent ?? byStage);
  const stepDetail = useSteady(step ? `${step.label}（${step.index}/${step.total}）` : null, ACTIVITY_REFRESH_MS);

  const title = extraLabel ?? (preparing ? '开始前再检查一次' : '正在刷入，请耐心等待');
  const inFastbootd = !official && current === 4;
  const stepTime = activity ? now - activity.since : 0;
  const nowText = activity?.text ?? (preparing ? '正在读取手机信息…' : extraLabel ?? '正在准备…');
  const slowWait = running && Boolean(activity?.waiting) && stepTime > SLOW_WAIT_MS;

  // 大分区的进度明细：展开、接续、收起的时机见 useDetailRow（它直接订阅后端事件，逐条判断）
  const detailRow = useDetailRow(running);
  const slowLink = useSlowLink(running);
  // 收到过逐字节的发送进度，说明用的是改版 fastboot，进度会实时走，不需要“百分比不会变化”的提示
  const [sawSend, setSawSend] = useState(false);
  useEffect(() => {
    if (liveActivity?.detail?.kind === 'send') setSawSend(true);
  }, [liveActivity]);
  // 写入系统分区时一块数据要传几十秒，官方 fastboot 期间没有更细的进度可以显示
  const bigTransfer = running && (current === 4 || /super/i.test(step?.label ?? ''));
  // 最近一次“还活着”的迹象：任何进度事件或新日志。等待手机时有专门的提示，不算卡住
  const [aliveAt, setAliveAt] = useState(() => Date.now());
  const lastLog = logs[logs.length - 1];
  useEffect(() => { setAliveAt(Date.now()); }, [liveActivity, lastLog, logs.length, current]);
  const quietFor = now - aliveAt;
  const stalled = running && !activity?.waiting && quietFor > STALL_MS;
  // 后台提前准备的下一个分区镜像（动态分区阶段）
  const flashingPart = step?.label.match(/^写入 (.+)$/)?.[1] ?? null;
  const bgPrep = useBackgroundPrep(running && current === 4, flashingPart);
  const showElapsed = Boolean(activity) && !activity?.waiting && !detailRow.open && stepTime > LONG_STEP_MS;

  return (
    <PageFrame
      title={title}
      description="通常需要十几分钟。电脑不会自动睡眠，笔记本请不要合盖。"
      aside={
        <PhoneAside screen={inFastbootd ? 'fastbootd' : 'fastboot'} cable={preparing ? 'plugged' : 'flowing'} title="手机现在大概这样">
          {inFastbootd ? '画面会自己切换，也可能短暂黑屏，都是正常的。' : '停在这个画面不动是正常的。'}
        </PhoneAside>
      }
      headAction={<LogButton count={logs.length} attention={stalled} onClick={onShowLogs} />}
    >
      <div className="callout warn strong"><ShieldAlert size={17} /><span><b>不要拔线，也不要按手机上的任何按键。</b></span></div>
      <section className="card">
        <ProgressBar
          percent={value}
          busy={!finished}
          swapLabel
          label={preparing ? '设备预检' : stage?.title || FLASH_STAGES[Math.max(0, current - 1)].name}
          expect={running ? liveActivity?.expect : null}
        />
        {/* 当前动作、进度明细和提示放在同一组里：收起的内容不占任何高度 */}
        <div className="now">
          <div className="now-row" aria-live="polite">
            <Loader2 size={14} className="spin" />
            {/* 等待手机时文字每秒变化（已等待 N 秒），原地更新，不做过渡 */}
            <SwapText className="now-text" text={nowText} swapKey={activity?.waiting ? 'waiting' : nowText} title={nowText} />
            {showElapsed && <span className="now-elapsed">已进行 {formatDuration(stepTime)}</span>}
            <span className="now-clock" title="本次刷入已用时"><Clock size={13} /> {formatDuration(now - startedAt)}</span>
          </div>
          <DetailReveal row={detailRow} className="now-detail" />
          <Reveal open={Boolean(bgPrep)} className="now-bg">
            {bgPrep && (
              <div className={`bg-line${bgPrep.ready ? ' ready' : ''}`}>
                <Layers size={12} />
                <SwapText
                  className="bg-text"
                  swapKey={`${bgPrep.name}|${bgPrep.ready}`}
                  text={bgPrep.ready ? `下一个 ${bgPrep.name} 镜像已准备好` : `同时在准备 ${bgPrep.name} 镜像`}
                />
                <span className="bg-bar"><span style={{ width: `${bgPrep.percent}%` }} /></span>
                <span className="bg-pct">{bgPrep.ready ? '就绪' : `${Math.floor(bgPrep.percent)}%`}</span>
              </div>
            )}
          </Reveal>
          <Reveal open={slowWait} className="now-extra">
            {isMac ? (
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
            )}
          </Reveal>
          <Reveal open={slowLink !== null && !slowWait && !stalled} className="now-extra">
            <div className="callout warn wait-help">
              <Usb size={16} />
              <span>传输很慢{slowLink ? `（${formatSpeed(slowLink)}，正常在 30 MB/s 左右）` : ''}，可能是数据线接触不良。<b>现在不要拔线也不要碰手机</b>，让它慢慢刷完；万一断开，换一根线再点重试。</span>
            </div>
          </Reveal>
          <Reveal open={stalled} className="now-extra">
            <div className="callout info wait-help">
              <ScrollText size={16} />
              <span>已经 {formatDuration(quietFor)} 没有新的进展。手机写入大分区偶尔会慢一些，可以再等一会儿；如果一直没有变化，请打开日志看看停在哪一步，并把日志发给作者。<b>不要拔线。</b></span>
              <button className="btn small" onClick={onShowLogs}>查看日志</button>
            </div>
          </Reveal>
          <Reveal open={bigTransfer && !slowWait && !sawSend && !stalled} className="now-extra">
            <p className="now-hint">系统分区体积很大，会分成多块依次传输，每一块需要几十秒，期间百分比不会变化。只要上面的计时在走，就是在正常刷入。</p>
          </Reveal>
        </div>
        <StepTimeline
          steps={FLASH_STAGES}
          current={preparing ? -1 : finished ? total : current - 1}
          detail={stepDetail}
        />
      </section>
    </PageFrame>
  );
}
