import { Check, ChevronDown, Eraser, FolderOpen, Loader2, RotateCw, ScrollText, TriangleAlert } from 'lucide-react';
import { PageFrame } from '../components/PageFrame';
import { PhoneAside } from '../components/PhoneMirror';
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
  onClose: () => void;
  onShowLogs: () => void;
  onOpenLogsFolder: () => void;
}

export function DonePage({ rebootWanted, rebooted, wipe, wiping, wipeError, onRetryWipe, onAgain, onClose, onShowLogs, onOpenLogsFolder }: DonePageProps) {
  const logs = (
    <div className="inline-actions">
      <button className="link-btn" onClick={onShowLogs}><ScrollText size={14} /> 查看日志</button>
      <button className="link-btn" onClick={onOpenLogsFolder}><FolderOpen size={14} /> 打开日志文件夹</button>
    </div>
  );

  // 系统已经刷完，只是数据没清掉：不算失败，但不能直接开机
  if (wipe === 'failed') {
    return (
      <PageFrame
        title="就差最后一步：清除旧数据"
        description="新系统已经写入成功，只是旧数据还没清掉。先别重启手机，带着旧数据开机多半会卡在开机画面。"
        aside={<PhoneAside screen="fastboot" cable="plugged" title="手机停在这里等你">保持连接，不要按电源键。</PhoneAside>}
        primary={<button className="btn primary large" onClick={onRetryWipe} disabled={wiping}>
          {wiping ? <><Loader2 size={16} className="spin" /> 正在清除数据…</> : <><Eraser size={16} /> 重试清除数据</>}
        </button>}
      >
        <ol className="plain-steps">
          <li><b>先点“重试清除数据”</b><span>只重做这一步，不会重新刷入系统。</span></li>
          <li><b>还是不行，就在手机上清除</b><span>长按 音量上 + 电源键 进入 Recovery，选择“清除数据 / Wipe Data”，完成后重启。</span></li>
        </ol>
        {wipeError && <div className="callout danger"><TriangleAlert size={16} /><span className="pre">{wipeError}</span></div>}
        {logs}
      </PageFrame>
    );
  }

  const viaRecovery = wipe === 'via_recovery';
  return (
    <PageFrame
      title={rebooted ? '刷好了，等手机开机就行' : '刷好了，现在可以开机'}
      description={rebooted
        ? '新系统已经写入，手机正在自动重启。'
        : rebootWanted ? '新系统已经写入，但手机没有自动重启，需要你手动开机。' : '新系统已经写入。你关闭了自动重启，手机还停在 FASTBOOT 画面。'}
      aside={<PhoneAside screen={rebooted ? 'boot' : 'fastboot'} cable="plugged" title={rebooted ? '停在开机画面是正常的' : '长按电源键开机'}>{rebooted ? '第一次开机比平时慢很多。' : '按住约 10 秒，直到屏幕变化。'}</PhoneAside>}
      secondary={<button className="btn" onClick={onAgain}><RotateCw size={15} /> 再刷一台</button>}
      primary={<button className="btn primary large" onClick={onClose}><Check size={17} /> 完成并关闭</button>}
    >
      <ol className="plain-steps">
        {!rebooted && <li><b>长按电源键重启手机</b><span>松手后会出现开机画面。</span></li>}
        {viaRecovery && <li><b>手机先自动清除数据</b><span>屏幕上会出现 Recovery 界面或进度条，不用操作。停在菜单不动时，手动选择“清除数据 / Wipe Data”再重启。</span></li>}
        <li><b>等待第一次开机</b><span>一般需要几分钟，期间先不要拔线。</span></li>
        <li><b>{wipe === 'skipped' ? '进入系统' : '看到欢迎界面'}</b><span>{wipe === 'skipped' ? '照片和应用都还在，可以照常使用。' : '按提示设置手机，就可以拔线了。'}</span></li>
      </ol>
      <details className="tips">
        <summary><ChevronDown size={14} /> 超过 15 分钟还没进系统？</summary>
        <ul>
          <li>长按 <b>音量上 + 电源键</b> 进入 Recovery，选择“清除数据 / Wipe Data”后重启{wipe === 'skipped' ? '（会删除手机里的数据）' : ''}</li>
          {wipe === 'skipped' && <li>或者点“再刷一台”，改选“第一次装这个系统”重新刷入</li>}
          <li>还是不行，把日志复制给刷机包作者</li>
        </ul>
      </details>
      {logs}
    </PageFrame>
  );
}
