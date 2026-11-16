import { useEffect, useState } from 'react';
import { CheckCircle2, Copy, FolderOpen, FolderInput, ShieldAlert, TriangleAlert } from 'lucide-react';
import { Modal } from './Modal';
import { api, pickFolder } from '../lib/api';
import { baseName, errorMessage } from '../lib/format';

/** 至少停留这么久才能点继续，保证用户看过说明。 */
const READ_SECONDS = 10;

interface BackupGuardModalProps {
  /** 扩容生成的备份压缩包完整路径。 */
  backupPath: string;
  /** 已另存成功的副本路径。 */
  copies: string[];
  onCopied: (path: string) => void;
  onDone: () => void;
}

const dirOf = (path: string) => path.slice(0, Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))) || path;

/**
 * 扩容完成后强制弹出且无法关闭：用户必须把备份另存到刷机包以外的位置（工具会读回校验），
 * 并确认知道不能删除，才能继续刷机。
 */
export function BackupGuardModal({ backupPath, copies, onCopied, onDone }: BackupGuardModalProps) {
  const [left, setLeft] = useState(READ_SECONDS);
  const [agreed, setAgreed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (left <= 0) return;
    const t = window.setTimeout(() => setLeft((n) => n - 1), 1000);
    return () => window.clearTimeout(t);
  }, [left]);

  const reveal = (path: string) => void api.revealPath(path).catch((e) => setError(errorMessage(e)));

  const copyPath = async () => {
    try {
      await navigator.clipboard.writeText(backupPath);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const saveCopy = async () => {
    const dir = await pickFolder();
    if (!dir) return;
    setSaving(true);
    setError(null);
    try {
      onCopied(await api.saveBackupCopy(backupPath, dir));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  const saved = copies.length > 0;
  const ready = saved && agreed && left <= 0;
  const hint = !saved ? '请先完成第 1 步：另存一份备份' : !agreed ? '请勾选第 2 步' : left > 0 ? `请阅读说明（${left} 秒）` : '';

  return (
    <Modal
      title="继续之前，必须先保存分区表备份"
      tone="danger"
      icon={<ShieldAlert size={18} />}
      width={660}
      locked
      onClose={() => undefined}
      footer={<>
        {hint && <span className="guard-hint">{hint}</span>}
        <button className="btn danger" disabled={!ready} onClick={onDone}>
          <CheckCircle2 size={15} /> 我已保存好，继续{left > 0 ? `（${left}）` : ''}
        </button>
      </>}
    >
      <div className="guard-alarm">
        <TriangleAlert size={26} />
        <div>
          <strong>这个备份是恢复官方分区表的唯一凭证，丢了就再也找不回来</strong>
          <p>手机里的分区表已经被改写，扩容前的版本只存在于这个压缩包里，工具无法重新生成。以后想恢复官方分区表时必须用到它。</p>
        </div>
      </div>

      <section className="guard-file">
        <dl className="kv">
          <div><dt>备份文件</dt><dd className="mono guard-path">{baseName(backupPath)}</dd></div>
          <div><dt>所在文件夹</dt><dd className="mono guard-path">{dirOf(backupPath)}</dd></div>
          <div><dt>完整路径</dt><dd className="mono guard-path">{backupPath}</dd></div>
        </dl>
        <div className="inline-actions">
          <button className="btn" onClick={() => reveal(backupPath)}><FolderOpen size={15} /> 打开备份所在位置</button>
          <button className="btn" onClick={() => void copyPath()}><Copy size={14} /> {copied ? '已复制' : '复制完整路径'}</button>
        </div>
      </section>

      <div className="callout danger">
        <TriangleAlert size={16} />
        <span>它现在放在刷机包的文件夹里。<b>删除刷机包、解压新版本覆盖、清理电脑或重装系统时，它都会被一起删掉。</b></span>
      </div>

      <section className={`guard-step ${saved ? 'done' : ''}`}>
        <div className="guard-step-head">
          <span className="guard-num">{saved ? <CheckCircle2 size={16} /> : 1}</span>
          <strong>另存一份到刷机包以外的位置（必须）</strong>
        </div>
        <p className="muted">推荐 U 盘、另一块磁盘或网盘同步文件夹，可以多存几份。工具会写入后读回校验。</p>
        {copies.map((c) => (
          <div key={c} className="guard-copy">
            <CheckCircle2 size={15} className="ok" />
            <span className="mono" title={c}>{c}</span>
            <button className="link-btn" onClick={() => reveal(c)}>打开位置</button>
          </div>
        ))}
        <div className="inline-actions">
          <button className={`btn ${saved ? '' : 'primary'}`} onClick={() => void saveCopy()} disabled={saving}>
            <FolderInput size={15} /> {saving ? '正在保存…' : saved ? '再存一份到其他位置' : '选择保存位置…'}
          </button>
        </div>
        {error && <pre className="error-text">{error}</pre>}
      </section>

      <label className={`check-row guard-agree ${agreed ? 'on' : ''}`}>
        <input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} />
        <span><b>2.</b> 我知道这个备份文件<b>永远不能删除</b>，换电脑或重装系统时也要带走它。</span>
      </label>
    </Modal>
  );
}
