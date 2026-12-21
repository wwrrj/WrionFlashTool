import type { CSSProperties } from 'react';
import { Reveal, SwapText } from './Motion';
import { detailKey, type DetailRow } from '../hooks/useDetailRow';
import { formatBytes, formatEta, formatSpeed } from '../lib/format';
import type { DetailKind, DetailProgress } from '../types';

const KIND_LABEL: Record<DetailKind, string> = {
  convert: '转换',
  restore: '还原',
  scan: '扫描',
  pack: '压缩',
  verify: '校验',
  send: '发送',
  write: '写入',
};

/** 一行进度明细：小进度条 + “发送 47% · 120 MB / 256 MB · 38.5 MB/s · 还需 4 秒”。 */
function DetailLine({ detail: d }: { detail: DetailProgress }) {
  const label = KIND_LABEL[d.kind] ?? '';
  const complete = d.total > 0 && d.done >= d.total;
  if (d.kind === 'write' && !complete) {
    // 手机写入没有字节进度：有预计用时就按时间推进，否则显示来回流动的光条
    const eta = d.eta_secs && d.eta_secs >= 0.4 ? d.eta_secs : null;
    const style = eta ? ({ '--eta': `${eta.toFixed(2)}s` } as CSSProperties) : undefined;
    return (
      <span className="detail-line">
        <span className={`detail-bar ${eta ? 'expect' : 'sweep'}`} style={style}><span /></span>
        <span className="detail-text">
          <span className="detail-kind">{label}</span> 手机正在写入{eta ? ` · 预计 ${formatEta(eta)}` : '…'}
        </span>
      </span>
    );
  }
  const pct = d.total > 0 ? Math.min(100, (d.done / d.total) * 100) : 0;
  return (
    <span className={`detail-line${complete ? ' complete' : ''}`}>
      <span className="detail-bar"><span style={{ width: `${pct}%` }} /></span>
      <span className="detail-text">
        <span className="detail-kind">{label}</span>
        {complete ? (
          <> 完成 · {formatBytes(d.total)}{d.speed ? ` · ${formatSpeed(d.speed)}` : ''}</>
        ) : (
          <>
            {' '}<b>{Math.floor(pct)}%</b> · {formatBytes(d.done)} / {formatBytes(d.total)} · {d.speed ? formatSpeed(d.speed) : '测速中…'}
            {d.eta_secs != null && d.eta_secs >= 0 ? ` · 还需 ${formatEta(d.eta_secs)}` : ''}
          </>
        )}
      </span>
    </span>
  );
}

/**
 * 大分区的进度明细行：处理大分区时从当前动作下方平滑展开，阶段之间淡入淡出地接续，
 * 这一项结束后先显示“完成”，再平滑收起成一行。展开、收起的时机由 useDetailRow 决定。
 */
export function DetailReveal({ row, className }: { row: DetailRow; className?: string }) {
  const d = row.detail;
  return (
    <Reveal open={row.open && Boolean(d)} className={className}>
      {d && <SwapText className="detail-swap" swapKey={detailKey(row.unit, d)} text={<DetailLine detail={d} />} />}
    </Reveal>
  );
}
