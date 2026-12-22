import { ArrowLeft, ChevronDown, RotateCw, ScrollText, ShieldCheck, TriangleAlert } from 'lucide-react';
import { explainError } from '../lib/explain';
import { Modal } from './Modal';

interface ErrorModalProps {
  message: string;
  /** 这台手机已经开始写入过（包括之前失败的那次）。 */
  touched: boolean;
  onBack: () => void;
  onRetry?: () => void;
  onViewLogs: () => void;
}

/** 刷入失败：先说清手机现在处于什么状态，再说怎么办，原始报错收在最后。 */
export function ErrorModal({ message, touched, onBack, onRetry, onViewLogs }: ErrorModalProps) {
  const { title, steps, replug } = explainError(message);
  // 刷入失败后必须选择下一步，不能直接关掉弹窗停留在进度页
  return (
    <Modal
      title={title}
      tone={touched ? 'danger' : 'default'}
      icon={<TriangleAlert size={17} />}
      locked
      onClose={onBack}
      footer={<>
        <button className="btn" onClick={onViewLogs}><ScrollText size={15} /> 查看日志</button>
        <button className="btn" onClick={onBack}><ArrowLeft size={15} /> 返回上一步</button>
        {onRetry && <button className="btn primary" onClick={onRetry}><RotateCw size={15} /> 重试</button>}
      </>}
    >
      {touched
        ? <div className="callout danger"><TriangleAlert size={16} /><span><b>{replug ? '不要关机，也不要重启手机。' : '先别拔线，也不要关机或重启手机。'}</b>写入停在了半路，这不等于手机坏了：通常处理好下面的问题后点“重试”，从头再刷一遍就能恢复。</span></div>
        : <div className="callout safe"><ShieldCheck size={16} /><span><b>手机没有被改动。</b>问题出在开始写入之前，可以放心重试或退出。</span></div>}
      <ol className="steps compact">{steps.map((s) => <li key={s}>{s}</li>)}</ol>
      <details className="tips">
        <summary><ChevronDown size={14} /> 技术详情</summary>
        <pre className="error-text">{message}</pre>
      </details>
    </Modal>
  );
}
