import { CheckCircle2, Eraser, FolderOpen, Loader2, RotateCw, ScrollText, TriangleAlert } from 'lucide-react';
import type { WipeOutcome } from '../types';

interface DonePageProps {
  /** 用户勾选了“刷入完成后自动重启” */
  rebootWanted: boolean;
  /** 手机实际已收到重启命令 */
  rebooted: boolean;
  /** 用户数据的清除结果 */
  wipe: WipeOutcome;
  /** 正在重试清除数据 */
  wiping: boolean;
  wipeError: string | null;
  onRetryWipe: () => void;
  onAgain: () => void;
  onShowLogs: () => void;
  onOpenLogsFolder: () => void;
}

export function DonePage({ rebootWanted, rebooted, wipe, wiping, wipeError, onRetryWipe, onAgain, onShowLogs, onOpenLogsFolder }: DonePageProps) {
  // 系统已经刷完，只是数据没清掉：不算失败，但不能直接开机
  if (wipe === 'failed') {
    return (
      <main className="page center-page">
        <div className="welcome">
          <div className="welcome-mark warn"><TriangleAlert size={30} /></div>
          <h1>系统已刷入，但数据还没有清除</h1>
          <p className="lead">系统分区都已写入成功，只有最后的“清除用户数据”没有完成。手机目前停在 Fastboot，<b>没有自动重启</b>——带着旧数据开机，多半会卡在开机画面。</p>
          <ol className="steps">
            <li>先点“重试清除数据”，只重做这一步，不会重新刷入系统</li>
            <li>仍然不行：长按 <b>音量上 + 电源键</b> 进入 Recovery，选择“清除数据 / Wipe Data”，完成后重启</li>
          </ol>
          {wipeError && <div className="callout danger"><TriangleAlert size={16} /><span style={{ whiteSpace: 'pre-wrap' }}>{wipeError}</span></div>}
          <div className="welcome-actions">
            <button className="btn large" onClick={onShowLogs}><ScrollText size={16} /> 查看日志</button>
            <button className="btn primary large" onClick={onRetryWipe} disabled={wiping}>
              {wiping ? <><Loader2 size={16} className="spin" /> 正在清除数据…</> : <><Eraser size={16} /> 重试清除数据</>}
            </button>
          </div>
        </div>
      </main>
    );
  }

  const viaRecovery = wipe === 'via_recovery';
  const lead = viaRecovery
    ? rebooted
      ? '手机正在重启。它会先进入 Recovery 自动清除数据（屏幕上可能出现 Recovery 界面或进度条），然后自动开机，全程不需要操作。第一次开机需要几分钟，期间不要拔线。'
      : '刷入已完成。下次开机时，手机会先进入 Recovery 自动清除数据，然后再进入系统，这是正常的。准备好后长按电源键重启。'
    : rebooted
      ? '手机正在自动重启。第一次开机需要几分钟，停在开机画面是正常的，请耐心等待，期间不要拔线。'
      : rebootWanted
        ? '刷入已完成，但手机没有自动重启（可以在日志里查看原因）。请长按电源键重启手机；第一次开机需要几分钟，请耐心等待。'
        : '刷入已完成。你关闭了自动重启，手机仍停留在 Fastboot。准备好后长按电源键重启；第一次开机需要几分钟。';
  return (
    <main className="page center-page">
      <div className="welcome">
        <div className="welcome-mark success"><CheckCircle2 size={32} /></div>
        <h1>刷入完成</h1>
        <p className="lead">{lead}</p>
        {viaRecovery && <p className="muted">如果手机停在 Recovery 菜单没有自动清除，请手动选择“清除数据 / Wipe Data”，完成后重启。</p>}
        <div className="welcome-actions">
          <button className="btn large" onClick={onShowLogs}><ScrollText size={16} /> 查看日志</button>
          <button className="btn large" onClick={onOpenLogsFolder}><FolderOpen size={16} /> 打开日志文件夹</button>
          <button className="btn primary large" onClick={onAgain}><RotateCw size={16} /> 再刷一台</button>
        </div>
      </div>
    </main>
  );
}
