import { useEffect, useState } from 'react';
import {
  ArrowLeft, ArrowRight, CheckCircle2, FileArchive, FileCog, Folder, FolderOpen, HardDrive, RotateCcw, TriangleAlert,
} from 'lucide-react';
import { BackupGuardModal } from '../components/BackupGuardModal';
import { PageFrame } from '../components/PageFrame';
import { ToolProgress } from '../components/ToolProgress';
import { useExpandProgress } from '../hooks/useExpandProgress';
import { api, pickFile, pickFolder } from '../lib/api';
import { errorMessage, GIB } from '../lib/format';
import type { BackupInfo, ExpandPlan, FlashProfile, OfficialGptInfo, RecoveryChoice } from '../types';

interface ExpandPageProps {
  profile: FlashProfile;
  /** “连接手机”里选中的手机。 */
  serial: string | null;
  logs: string[];
  onShowLogs: () => void;
  onLog: (line: string) => void;
  /** 扩容 / 恢复执行中，用于锁定导航和关闭窗口确认。 */
  onBusyChange: (busy: boolean) => void;
  /** 返回刷机流程。expanded 为 true 表示刚完成扩容，之后必须完整线刷。 */
  onExit: (expanded: boolean) => void;
}

type Tab = 'expand' | 'restore';
/** 恢复方式：扩容前的备份（经 Recovery 写回），或官方包里的分区表（在 Fastboot 下刷入）。 */
type RestoreWay = 'backup' | 'official';
type RecoveryKind = RecoveryChoice['kind'];
/**
 * 扩容：start → reading（读取方案）→ confirm → running → done
 * 恢复：start（选择备份或官方分区表）→ confirm → running → done
 * 手机是另一版分区布局时：running → upgrade（说明并选 Recovery）→ upgrading → done
 */
type Stage = 'start' | 'reading' | 'confirm' | 'running' | 'upgrade' | 'upgrading' | 'done';

const gib = (bytes?: number | null) => (bytes ? `${(bytes / GIB).toFixed(2)} GiB` : '—');

export function ExpandPage({ profile, serial, logs, onShowLogs, onLog, onBusyChange, onExit }: ExpandPageProps) {
  // 官方线刷包没有扩容配置，只能用来恢复官方分区表
  const config = profile.expansion?.enabled ? profile.expansion : null;
  const hasPackageRecovery = profile.boot_chain.some((op) => op.action === 'flash' && op.partition.startsWith('recovery') && op.file);
  const [tab, setTab] = useState<Tab>(config ? 'expand' : 'restore');
  const [stage, setStage] = useState<Stage>('start');
  const [error, setError] = useState<string | null>(null);
  const [word, setWord] = useState('');
  const [plan, setPlan] = useState<ExpandPlan | null>(null);
  const [backups, setBackups] = useState<BackupInfo[]>([]);
  const [selected, setSelected] = useState<BackupInfo | null>(null);
  const [inspecting, setInspecting] = useState(false);
  const [result, setResult] = useState('');
  /** 恢复时手机本来就是官方大小，什么都没有写入。 */
  const [unchanged, setUnchanged] = useState(false);
  /** 升级布局时在电脑上留下的备份目录。 */
  const [upgradeBackup, setUpgradeBackup] = useState<string | null>(null);
  /** 扩容备份已另存的副本；为空时强制弹窗，不能继续。 */
  const [copies, setCopies] = useState<string[]>([]);
  const [backupAcked, setBackupAcked] = useState(false);
  const { progress, reset: resetProgress } = useExpandProgress();

  const [recKind, setRecKind] = useState<RecoveryKind>(hasPackageRecovery ? 'package' : 'image');
  const [recImage, setRecImage] = useState<string | null>(null);
  const recovery: RecoveryChoice | null = recKind === 'image' ? (recImage ? { kind: 'image', path: recImage } : null) : { kind: recKind };

  /** 用户没有手动选过恢复方式时为空：有可用的备份就用备份，否则用官方分区表。 */
  const [pickedWay, setPickedWay] = useState<RestoreWay | null>(null);
  const [gpts, setGpts] = useState<OfficialGptInfo[]>([]);
  const [gpt, setGpt] = useState<OfficialGptInfo | null>(null);
  const way: RestoreWay = !config ? 'official' : pickedWay ?? (backups.some((b) => b.supported) ? 'backup' : 'official');

  const busy = stage === 'reading' || stage === 'running' || stage === 'upgrading';
  useEffect(() => { onBusyChange(busy); }, [busy, onBusyChange]);

  const expandWord = config?.confirm_word || 'EXPAND';
  const restoreWord = way === 'official' ? 'RESTORE' : config?.restore_confirm_word || 'RESTORE';

  const hasConfig = Boolean(config);
  const switchTab = (next: Tab) => {
    setTab(next);
    setStage('start');
    setWord('');
    setError(null);
  };

  useEffect(() => {
    if (tab !== 'restore') return;
    api.officialGptList()
      .then((list) => {
        setGpts((prev) => [...prev.filter((g) => !list.some((x) => x.source === g.source)), ...list]);
        setGpt((prev) => prev ?? list.find((g) => g.supported) ?? null);
      })
      .catch(() => undefined);
    if (!hasConfig) return;
    api.listBackups()
      .then((list) => {
        setBackups(list);
        setSelected((prev) => prev ?? list.find((b) => b.supported) ?? null);
      })
      .catch(() => setBackups([]));
  }, [tab, hasConfig]);

  /** 执行一个长任务：期间显示实时进度，失败时回到 fallback 阶段并显示错误。 */
  const runTask = async (running: Stage, fallback: Stage, task: () => Promise<void>) => {
    setError(null);
    resetProgress();
    setStage(running);
    try {
      await task();
    } catch (e) {
      const message = errorMessage(e);
      onLog(`[失败] ${message}`);
      setError(message);
      setStage(fallback);
    }
  };

  const readPlan = () => runTask('reading', 'start', async () => {
    if (!recovery) return;
    setPlan(await api.expandPlan(recovery));
    setWord('');
    setStage('confirm');
  });

  const applyExpand = () => runTask('running', 'confirm', async () => {
    if (!recovery) return;
    const backupPath = await api.applyExpand(word, recovery);
    onLog(`[扩容成功] GPT 备份：${backupPath}`);
    setResult(backupPath);
    setCopies([]);
    setBackupAcked(false);
    setStage('done');
  });

  const restore = () => runTask('running', 'confirm', async () => {
    let message: string;
    setUnchanged(false);
    setUpgradeBackup(null);
    if (way === 'official') {
      if (!gpt) return;
      const outcome = await api.restoreOfficialGpt(serial, gpt.source, word);
      message = outcome.message;
      if (outcome.status === 'needs_upgrade') {
        onLog(`[分区布局] ${message}`);
        setResult(message);
        setWord('');
        setStage('upgrade');
        return;
      }
      setUnchanged(outcome.status === 'unchanged');
    } else {
      if (!selected || !recovery) return;
      message = await api.restoreBackup(selected.path, word, recovery);
    }
    onLog(`[分区表还原成功] ${message}`);
    setResult(message);
    setStage('done');
  });

  const upgradeLayout = () => runTask('upgrading', 'upgrade', async () => {
    if (!gpt || !recovery) return;
    const backup = await api.upgradeOfficialGpt(gpt.source, word, recovery);
    onLog(`[分区布局已升级] 原来的分区表和数据备份在 ${backup}`);
    setUpgradeBackup(backup);
    setResult('分区布局已升级到官方新版并核对通过，手机停在 Fastboot 画面。');
    setStage('done');
  });

  /** 用户手动选择的备份：检查后加入列表并选中。 */
  const addBackup = async (path: string | null) => {
    if (!path) return;
    setInspecting(true);
    setError(null);
    try {
      const info = await api.inspectBackup(path);
      setBackups((prev) => [info, ...prev.filter((b) => b.path !== info.path)]);
      setSelected(info);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setInspecting(false);
    }
  };

  /** 用户手动选择的官方分区表：检查后加入列表并选中。 */
  const addGpt = async (path: string | null) => {
    if (!path) return;
    setInspecting(true);
    setError(null);
    try {
      const info = await api.inspectOfficialGpt(path);
      setGpts((prev) => [info, ...prev.filter((g) => g.source !== info.source)]);
      setGpt(info);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setInspecting(false);
    }
  };

  const tabs = config && (
    <div className="segmented wide">
      <button className={tab === 'expand' ? 'on' : ''} onClick={() => switchTab('expand')} disabled={busy}><HardDrive size={14} /> 扩容 Super</button>
      <button className={tab === 'restore' ? 'on' : ''} onClick={() => switchTab('restore')} disabled={busy}><RotateCcw size={14} /> 恢复官方分区表</button>
    </div>
  );
  const errorBox = error && <pre className="error-text">{error}</pre>;
  const back = <button className="btn" onClick={() => onExit(false)}><ArrowLeft size={15} /> 返回刷机</button>;
  const recoveryOptions: { kind: RecoveryKind; name: string; hint: string; disabled?: boolean }[] = [
    { kind: 'package', name: '使用内置的 Recovery', hint: hasPackageRecovery ? '推荐。刷机包自带，工具自动刷入，不用自己找' : '这个刷机包没有自带 Recovery', disabled: !hasPackageRecovery },
    { kind: 'image', name: '自选第三方 Recovery', hint: recImage ?? '内置的用不了时，选择适配本机型的镜像（.img），例如 TWRP' },
    { kind: 'installed', name: '用手机上已经装好的', hint: '不刷入任何 Recovery。必须是带 root 权限的第三方 Recovery' },
  ];
  // 改分区需要带 root 的 Recovery。默认用刷机包内置的；包里是官方 Recovery 时再由用户改选
  const recoveryCard = (
    <section className="card">
      <div className="card-title">用哪个 Recovery 来改分区</div>
      <div className="pick-list" role="radiogroup" aria-label="Recovery">
        {recoveryOptions.map((o) => (
          <button key={o.kind} role="radio" aria-checked={recKind === o.kind} className={`pick ${recKind === o.kind ? 'selected' : ''}`} disabled={o.disabled} onClick={() => { setRecKind(o.kind); setError(null); }}>
            <strong>{o.name}</strong><small>{o.hint}</small>
          </button>
        ))}
      </div>
      {recKind === 'image' && (
        <div className="inline-actions">
          <button className="btn" onClick={() => void pickFile('Recovery 镜像', ['img']).then((p) => { if (p) setRecImage(p); })}><FileArchive size={15} /> {recImage ? '重新选择镜像' : '选择 Recovery 镜像'}</button>
        </div>
      )}
      <p className="muted">这一步只替换 Recovery，不会清除数据。手机需要已解锁 Bootloader。</p>
    </section>
  );
  const needImage = recovery ? undefined : '请先选择 Recovery 镜像';

  // ---------- 执行中：实时进度 ----------
  if (busy) {
    const title = stage === 'upgrading' ? '正在升级分区布局' : stage === 'reading' ? '正在读取扩容方案' : tab === 'expand' ? '正在扩容 Super' : '正在恢复官方分区表';
    const description = stage === 'reading' ? '只读取分区表，确认方案前不会修改任何分区。' : stage === 'running' && way === 'official' && tab === 'restore' ? '全程在 Fastboot 画面进行，通常不到一分钟。' : '整个过程需要几分钟，期间手机会多次重启。';
    return <ToolProgress title={title} description={description} progress={progress} logs={logs} onShowLogs={onShowLogs} />;
  }

  // ---------- 完成 ----------
  if (stage === 'done') {
    // 已经是目标大小时不会改分区，也不会生成新备份（返回的是备份目录）
    const hasBackup = /\.zip$/i.test(result);
    const mustSave = hasBackup && !backupAcked;
    return tab === 'expand' ? (
      <PageFrame
        title="扩容完成"
        description={hasBackup ? 'Super 分区已经扩大，手机数据已清空。' : 'Super 已经是目标大小，没有修改分区。'}
        secondary={hasBackup && <button className="btn" onClick={() => void api.revealPath(result).catch((e) => setError(errorMessage(e)))}><FolderOpen size={15} /> 打开备份所在位置</button>}
        primary={<button className="btn primary large" disabled={mustSave} onClick={() => onExit(true)}>继续刷机 <ArrowRight size={17} /></button>}
      >
        {mustSave && <BackupGuardModal backupPath={result} copies={copies} onCopied={(c) => setCopies((prev) => [...prev.filter((p) => p !== c), c])} onDone={() => setBackupAcked(true)} />}
        {hasBackup && (
          <section className="card result-card">
            <CheckCircle2 size={30} className="ok" />
            <div>
              <strong>扩容前的分区表备份（永远不要删除）</strong>
              <code className="mono guard-path">{result}</code>
              {copies.map((c) => <code key={c} className="mono guard-path ok">已另存：{c}</code>)}
            </div>
          </section>
        )}
        {errorBox}
        <div className="callout info">点击“继续刷机”后会回到连接手机，重新检查容量。已自动选好“第一次装这个系统”（完整线刷）。</div>
      </PageFrame>
    ) : (
      <PageFrame
        title={unchanged ? '不需要恢复' : upgradeBackup ? '分区布局已升级' : '官方分区表已恢复'}
        description={result}
        primary={profile.kind === 'official' && !unchanged
          ? <button className="btn primary large" onClick={() => onExit(true)}>继续刷入官方包 <ArrowRight size={17} /></button>
          : <button className="btn primary large" onClick={() => onExit(false)}>完成</button>}
      >
        {unchanged
          ? <div className="callout info"><CheckCircle2 size={16} /><span>手机停在 Fastboot 画面，长按电源键约 10 秒就能重启回原来的系统。</span></div>
          : <div className="callout warn strong"><TriangleAlert size={17} /><span><b>现在手机里没有能启动的系统，先别重启。</b>{profile.kind === 'official' ? '点“继续刷入官方包”，选择会清空手机的完整线刷。' : '请换成官方线刷包，完整刷入一次后再开机。'}</span></div>}
        {upgradeBackup && (
          <section className="card result-card">
            <CheckCircle2 size={30} className="ok" />
            <div><strong>升级前的分区表和数据备份（请保留）</strong><code className="mono guard-path">{upgradeBackup}</code></div>
          </section>
        )}
      </PageFrame>
    );
  }

  // ---------- 升级分区布局 ----------
  if (stage === 'upgrade' && gpt) {
    return (
      <PageFrame
        title="还需要升级分区布局"
        description={result}
        secondary={<button className="btn" onClick={() => { setStage('start'); setError(null); }}><ArrowLeft size={15} /> 先不升级</button>}
        hint={needImage}
        primary={<button className="btn danger large" disabled={!recovery || word.trim() !== 'UPGRADE'} onClick={() => void upgradeLayout()}>升级到新版布局</button>}
      >
        <div className="callout info"><CheckCircle2 size={16} /><span>这是正常情况：小米给同一款手机出过新旧两版分区表，新版可能多出 <code>super_ext</code> 等分区。手机现在是旧版，直接刷会让一些分区错位，所以换一种方式来做。</span></div>
        <section className="card">
          <div className="card-title">工具会这样做</div>
          <ol className="steps compact">
            <li>进入 Recovery，把要换位置的分区（包括可能记录解锁状态的 <code>devinfo</code>）备份到电脑</li>
            <li>在手机上写入新分区表，把这些数据搬到新位置，再逐个读回校验</li>
            <li>中途任何一步失败，自动退回原来的分区表和数据</li>
          </ol>
        </section>
        {recoveryCard}
        <section className="card danger-card">
          <div className="card-title"><TriangleAlert size={18} /> 这一步会重写分区表，并清空手机数据</div>
          <p className="muted">进行时不要拔线、不要按手机上的键。完成后必须接着刷入官方完整线刷包。确认后在下方输入 <code>UPGRADE</code>。</p>
          <input className="input mono big" value={word} onChange={(e) => setWord(e.target.value)} placeholder="输入 UPGRADE" />
        </section>
        {errorBox}
      </PageFrame>
    );
  }

  // ---------- 扩容 ----------
  if (tab === 'expand') {
    if (stage === 'confirm' && plan) {
      return (
        <PageFrame
          title="确认扩容方案"
          description="请核对方案。确认后会先备份分区表，再重写分区并清空数据。"
          secondary={<button className="btn" onClick={() => setStage('start')}><ArrowLeft size={15} /> 上一步</button>}
          primary={<button className="btn danger large" disabled={word.trim() !== expandWord} onClick={() => void applyExpand()}>备份并开始扩容</button>}
        >
          {tabs}
          <section className="card">
            <dl className="kv big">
              <div><dt>目标磁盘</dt><dd className="mono">{plan.disk}</dd></div>
              <div><dt>当前 Super</dt><dd className="mono">{gib(plan.current_super_bytes)}</dd></div>
              <div><dt>扩容后 Super</dt><dd className="mono ok">{gib(plan.target_bytes)}</dd></div>
              <div><dt>扩容后 Userdata</dt><dd className="mono">{gib(plan.new_userdata_bytes)}</dd></div>
            </dl>
          </section>
          <section className="card danger-card">
            <div className="card-title"><TriangleAlert size={18} /> 扩容会清空手机上的所有数据</div>
            <p className="muted">确认已备份重要资料后，在下方输入 <code>{expandWord}</code> 继续。</p>
            <input className="input mono big" value={word} onChange={(e) => setWord(e.target.value)} placeholder={`输入 ${expandWord}`} />
          </section>
          {errorBox}
        </PageFrame>
      );
    }
    return (
      <PageFrame
        title="Super 物理扩容"
        description="当刷机包需要的 Super 分区比手机现有的大时，用它扩大分区。"
        secondary={back}
        hint={needImage}
        primary={<button className="btn primary large" disabled={!recovery} onClick={() => void readPlan()}>读取扩容方案 <ArrowRight size={17} /></button>}
      >
        {tabs}
        <div className="callout danger"><TriangleAlert size={16} /><span>扩容会重新划分手机的 GPT 分区表，<b>手机里的全部数据都会被清空</b>。开始前会自动备份分区表，请留好它；万一丢了，还可以用同版布局的官方分区表恢复。</span></div>
        {recoveryCard}
        <section className="card">
          <div className="card-title">流程</div>
          <ol className="steps compact">
            <li>连接手机（开机、Recovery、Fastboot 均可）</li>
            <li>{recKind === 'installed' ? '工具重启到手机现有的 Recovery' : '工具核对真实机型，刷入所选的 Recovery 并重启进去'}，确认有 root 权限后读取分区表、计算方案（不修改分区）</li>
            <li>你确认方案并输入确认词后，才会备份并修改分区</li>
          </ol>
        </section>
        {errorBox}
      </PageFrame>
    );
  }

  // ---------- 恢复 ----------
  const official = way === 'official';
  if (stage === 'confirm' && (official ? gpt : selected)) {
    return (
      <PageFrame
        title="确认恢复"
        description="恢复会把 Super 改回官方大小，并清空手机数据。"
        secondary={<button className="btn" onClick={() => setStage('start')}><ArrowLeft size={15} /> 上一步</button>}
        primary={<button className="btn danger large" disabled={word.trim() !== restoreWord} onClick={() => void restore()}>恢复官方分区表</button>}
      >
        {tabs}
        <section className="card">
          {official && gpt ? (
            <dl className="kv big">
              <div><dt>分区表</dt><dd>{gpt.label}</dd></div>
              <div><dt>机型</dt><dd className="mono">{gpt.device || '文件未写明'}</dd></div>
              <div><dt>恢复后 Super</dt><dd className="mono">{gib(gpt.super_bytes)}</dd></div>
              <div><dt>写入范围</dt><dd>只写 <span className="mono">partition:0</span>，引导和基带不动</dd></div>
            </dl>
          ) : selected && (
            <dl className="kv big">
              <div><dt>备份</dt><dd className="mono">{selected.file_name}</dd></div>
              <div><dt>机型</dt><dd className="mono">{selected.device || '未记录'}</dd></div>
              <div><dt>备份时间</dt><dd>{selected.created || '—'}</dd></div>
              <div><dt>恢复后 Super</dt><dd className="mono">{gib(selected.super_old_bytes)}</dd></div>
            </dl>
          )}
        </section>
        {official && <div className="callout info"><CheckCircle2 size={16} /><span>写入前会逐个核对手机的分区大小。如果手机还是旧版布局，工具会先停下问你要不要升级，不会直接写入。</span></div>}
        <section className="card danger-card">
          <div className="card-title"><TriangleAlert size={18} /> 恢复后必须接着刷入官方完整线刷包</div>
          <p className="muted">恢复会清空手机数据，刷完官方包之前不能开机。确认后在下方输入 <code>{restoreWord}</code>。</p>
          <input className="input mono big" value={word} onChange={(e) => setWord(e.target.value)} placeholder={`输入 ${restoreWord}`} />
        </section>
        {errorBox}
      </PageFrame>
    );
  }
  const ways = config && (
    <div className="choice-grid">
      <button className={`choice ${official ? '' : 'selected'}`} aria-pressed={!official} onClick={() => { setPickedWay('backup'); setError(null); }}>
        <strong>我有扩容前的备份</strong>
        <p>用扩容时自动生成的备份压缩包，原样写回。</p>
      </button>
      <button className={`choice ${official ? 'selected' : ''}`} aria-pressed={official} onClick={() => { setPickedWay('official'); setError(null); }}>
        <strong>没有备份，用官方分区表</strong>
        <p>在 Fastboot 下刷入官方包里的分区表，不需要 Recovery。</p>
      </button>
    </div>
  );
  if (official) {
    return (
      <PageFrame
        title="恢复官方分区表"
        description="把扩容过的 Super 改回官方大小，之后就能刷回官方系统。"
        secondary={back}
        hint={gpt && !gpt.supported ? '这份分区表不能用' : !gpt ? '请先选择官方分区表' : undefined}
        primary={<button className="btn primary large" disabled={!gpt?.supported || inspecting} onClick={() => { setWord(''); setStage('confirm'); }}>下一步 <ArrowRight size={17} /></button>}
      >
        {tabs}
        {ways}
        <div className="backup-list">
          {gpts.length === 0 && <div className="empty-block"><p>工具没有内置这个机型的官方分区表。请选择小米官方线刷包里的 <code>gpt_both0.bin</code>，它在 images 文件夹里。</p></div>}
          {gpts.map((g) => (
            <button key={g.source} className={`backup-item ${gpt?.source === g.source ? 'selected' : ''} ${g.supported ? '' : 'bad'}`} onClick={() => setGpt(g)}>
              <FileCog size={18} />
              <span className="backup-text">
                <strong title={g.source}>{g.label}</strong>
                <small>{[g.device, g.super_bytes && `官方 Super ${gib(g.super_bytes)}`].filter(Boolean).join(' · ') || '无法读取'}</small>
              </span>
              {g.supported ? <span className="badge ok"><CheckCircle2 size={13} /> 可用</span> : <span className="badge bad"><TriangleAlert size={13} /> 不可用</span>}
            </button>
          ))}
        </div>
        {gpt && !gpt.supported && <div className="callout danger"><TriangleAlert size={16} /><span>{gpt.problems.join('；')}</span></div>}
        {gpt?.supported && gpt.warnings.length > 0 && <div className="callout warn"><TriangleAlert size={16} /><span>{gpt.warnings.join('；')}</span></div>}
        <div className="inline-actions">
          <button className="btn" onClick={() => void pickFile('官方分区表', ['bin', 'zip']).then(addGpt)} disabled={inspecting}><FileCog size={15} /> 选择 gpt_both0.bin 或压缩包</button>
          <button className="link-btn" onClick={() => void pickFolder().then(addGpt)} disabled={inspecting}><Folder size={14} /> 选择官方包文件夹</button>
        </div>
        {errorBox}
      </PageFrame>
    );
  }
  return (
    <PageFrame
      title="恢复官方分区表"
      description="把扩容过的 Super 改回官方大小，之后就能刷回官方系统。"
      secondary={back}
      hint={selected && !selected.supported ? '这个备份不能用于当前刷机包' : !selected ? '请先选择备份' : needImage}
      primary={<button className="btn primary large" disabled={!selected?.supported || !recovery || inspecting} onClick={() => { setWord(''); setStage('confirm'); }}>下一步 <ArrowRight size={17} /></button>}
    >
      {tabs}
      {ways}
      <div className="backup-list">
        {backups.length === 0 && <div className="empty-block"><p>刷机包的备份文件夹里没有找到备份。请用下方按钮选择你保存的备份压缩包，或改用官方分区表。</p></div>}
        {backups.map((b) => (
          <button key={b.path} className={`backup-item ${selected?.path === b.path ? 'selected' : ''} ${b.supported ? '' : 'bad'}`} onClick={() => setSelected(b)}>
            {b.kind === 'zip' ? <FileArchive size={18} /> : <Folder size={18} />}
            <span className="backup-text">
              <strong title={b.path}>{b.file_name}</strong>
              <small>{[b.device, b.created, b.super_old_bytes && `扩容前 Super ${gib(b.super_old_bytes)}`].filter(Boolean).join(' · ') || '无法读取备份信息'}</small>
            </span>
            {b.supported ? <span className="badge ok"><CheckCircle2 size={13} /> 可用</span> : <span className="badge bad"><TriangleAlert size={13} /> 不可用</span>}
          </button>
        ))}
      </div>
      {selected && !selected.supported && <div className="callout danger"><TriangleAlert size={16} /><span>{selected.problems.join('；')}</span></div>}
      {selected?.supported && selected.warnings.length > 0 && <div className="callout warn"><TriangleAlert size={16} /><span>{selected.warnings.join('；')}</span></div>}
      <div className="inline-actions">
        <button className="btn" onClick={() => void pickFile('GPT 备份', ['zip']).then(addBackup)} disabled={inspecting}><FileArchive size={15} /> 选择备份压缩包</button>
        <button className="link-btn" onClick={() => void pickFolder().then(addBackup)} disabled={inspecting}><Folder size={14} /> 旧版备份文件夹</button>
      </div>
      {recoveryCard}
      {errorBox}
    </PageFrame>
  );
}
