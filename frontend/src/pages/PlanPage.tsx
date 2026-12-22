import { useState } from 'react';
import { ArrowLeft, ArrowRight, Check, ChevronDown, FolderOpen, HardDrive, Minus, Sparkles, TriangleAlert } from 'lucide-react';
import { PageFrame } from '../components/PageFrame';
import { pickFile } from '../lib/api';
import { baseName, formatGiB } from '../lib/format';
import type { FlashOptions } from '../wizard';
import type { EnvReport, FlashProfile } from '../types';

interface PlanPageProps {
  profile: FlashProfile;
  /** 刚才检查手机的结果；从别处直接回到这一步时可能为空。 */
  report: EnvReport | null;
  options: FlashOptions;
  onChange: (patch: Partial<FlashOptions>) => void;
  onBack: () => void;
  onNext: () => void;
  onOpenExpand: () => void;
}

export function PlanPage({ profile, report, options, onChange, onBack, onNext, onOpenExpand }: PlanPageProps) {
  const hasId = Boolean(profile.post_flash_id || profile.dynamic_partitions.some((p) => p.name.toLowerCase() === 'mi_ext'));
  const hasExpand = Boolean(profile.expansion?.enabled);
  const [advanced, setAdvanced] = useState(options.idSource === 'external');
  // 官方包只有包里带了对应脚本才能选
  const official = profile.kind === 'official' ? profile.official : null;
  const canClean = !official || Boolean(official.clean_script);
  const canUpdate = !official || Boolean(official.keep_data_script);

  const missingFile = options.idSource === 'external' && !options.idPath.trim() ? '请选择外部 ID 补丁文件' : null;
  const hint = !options.mode ? '选一种情况后继续' : missingFile ?? undefined;

  const browse = async (name: string, exts: string[], apply: (p: string) => void) => {
    const picked = await pickFile(name, exts);
    if (picked) apply(picked);
  };

  return (
    <PageFrame
      title="你是哪种情况？"
      description="选好后还会让你核对一遍，现在不会开始刷入。"
      secondary={<button className="btn" onClick={onBack}><ArrowLeft size={15} /> 上一步</button>}
      hint={hint}
      primary={<button className="btn primary large" disabled={Boolean(hint)} onClick={onNext}>下一步：核对 <ArrowRight size={17} /></button>}
    >
      {report && <CheckStrip report={report} />}
      {(report?.link?.level === 'slow' || report?.link?.level === 'unstable') && (
        <div className="callout warn"><TriangleAlert size={16} /><span>{report.link.message}<b>现在换还来得及</b>：换好后点“上一步”重新检查手机。开始刷入后就不能再拔线了。</span></div>
      )}

      <div className="choice-grid">
        <button className={`choice ${options.mode === 'clean' ? 'selected' : ''}`} aria-pressed={options.mode === 'clean'} disabled={!canClean} onClick={() => onChange({ mode: 'clean' })}>
          <strong>第一次装这个系统</strong>
          <p>从别的系统换过来，或者想彻底重装。</p>
          <span className="fate lost"><b>会清空手机</b>照片、应用、聊天记录都会删除</span>
          <small>{canClean ? '即“完整线刷”' : '这个刷机包不支持'}</small>
        </button>
        <button className={`choice ${options.mode === 'update' ? 'selected' : ''}`} aria-pressed={options.mode === 'update'} disabled={!canUpdate} onClick={() => onChange({ mode: 'update' })}>
          <strong>已经在用，只想升级</strong>
          <p>手机上现在就是这个系统的旧版本。</p>
          <span className="fate kept"><b>数据保留</b>照片、应用和文件都还在</span>
          <small>{canUpdate ? '即“保留数据更新”' : '这个刷机包不支持'}</small>
        </button>
      </div>
      <p className="hint-line">拿不准就看手机现在的系统：和刷机包不是同一个，就选“第一次装这个系统”。换系统却保留数据，多半会开不了机。</p>

      <section className="advanced">
        <button className="advanced-toggle" onClick={() => setAdvanced((v) => !v)} aria-expanded={advanced}>
          <ChevronDown size={16} className={advanced ? 'open' : ''} /> 高级选项 <small>一般不用改</small>
        </button>
        {advanced && <div className="advanced-body">
          <label className="opt reboot-row">
            <input type="checkbox" checked={options.reboot} onChange={(e) => onChange({ reboot: e.target.checked })} />
            <span>刷入完成后自动重启手机</span>
          </label>
          {hasId && (
            <div className="opt">
              <div className="opt-head"><Sparkles size={17} /><div><strong>ID 补丁（mi_ext）</strong><small>默认使用刷机包自带的</small></div></div>
              <div className="segmented">
                <button className={options.idSource === 'package' ? 'on' : ''} onClick={() => onChange({ idSource: 'package' })}>使用包内自带</button>
                <button className={options.idSource === 'external' ? 'on' : ''} onClick={() => onChange({ idSource: 'external' })}>使用外部文件</button>
              </div>
              {options.idSource === 'external' && <FileRow value={options.idPath} placeholder="选择 ID 补丁 .zip 或 .img" onPick={() => void browse('ID 补丁', ['zip', 'img'], (p) => onChange({ idPath: p }))} onChange={(v) => onChange({ idPath: v })} />}
            </div>
          )}
          {hasExpand && (
            <div className="opt">
              <div className="opt-head"><HardDrive size={17} /><div><strong>Super 物理扩容</strong><small>重划分区表以扩大 super，会清空数据</small></div>
                <button className="btn small" onClick={onOpenExpand}>打开</button></div>
            </div>
          )}
        </div>}
      </section>
    </PageFrame>
  );
}

/** 检查结果：逐项告诉用户哪些已经确认没问题；没读到的如实说明，不算通过。 */
function CheckStrip({ report }: { report: EnvReport }) {
  const items = [
    { ok: true, text: `机型匹配（${report.product}）` },
    { ok: report.unlocked === true, text: report.unlocked === true ? '已解锁' : report.unlocked === false ? '手机报告未解锁' : '没读到解锁状态' },
    { ok: true, text: `系统分区够用（${formatGiB(report.super_bytes)}）` },
    { ok: true, text: report.anti_package == null ? '无防回滚限制' : '版本可以刷入' },
    ...(report.link && report.link.level !== 'unknown' ? [{ ok: report.link.level === 'good', text: report.link.level === 'good' ? '数据线正常' : '数据线不太稳' }] : []),
  ];
  return (
    <ul className="check-strip" aria-label="手机检查结果">
      {items.map(({ ok, text }) => <li key={text} className={ok ? 'ok' : 'unknown'}>{ok ? <Check size={14} strokeWidth={2.8} /> : <Minus size={14} strokeWidth={2.8} />}{text}</li>)}
    </ul>
  );
}

function FileRow({ value, placeholder, onPick, onChange }: { value: string; placeholder: string; onPick: () => void; onChange: (v: string) => void }) {
  return (
    <div className="dest-row">
      <input className="input mono" value={value} placeholder={placeholder} title={value ? baseName(value) : undefined} onChange={(e) => onChange(e.target.value.replace(/["']/g, ''))} />
      <button className="btn" onClick={onPick}><FolderOpen size={15} /> 选择</button>
    </div>
  );
}
