import { useState } from 'react';
import type { ReactNode } from 'react';
import { BookOpen, Check, ChevronDown, Copy, LifeBuoy, Loader2, ScrollText } from 'lucide-react';
import { storage } from '../lib/storage';
import { WIZARD_STEPS } from '../wizard';
import type { Step } from '../wizard';
import { SafetyCard } from './SafetyCard';
import type { Safety } from './SafetyCard';

/** 侧栏里的进阶工具入口。 */
export interface SidebarTool {
  key: string;
  label: string;
  /** 可用时的说明 */
  hint: string;
  icon: ReactNode;
  /** 不可用时的原因；为空表示可用 */
  unavailable?: string;
  active: boolean;
  onOpen: () => void;
}

interface SidebarProps {
  step: Step;
  /** 每个大步骤下方显示的已选内容，与 WIZARD_STEPS 一一对应。 */
  values: (string | null)[];
  /** 刷入进行中时锁定导航。 */
  locked: boolean;
  safety: Safety;
  /** 手机停在 Fastboot 且没有被改动时可用：放弃刷入，重启回原系统。 */
  onLeave?: () => void;
  leaving: boolean;
  onNavigate: (step: Step) => void;
  onShowLogs: () => void;
  onShowGuide: () => void;
  onShowNotice?: () => void;
  qqGroup?: string;
  /** 正在使用独立工具；此时 step 是进入工具前所在的步骤。 */
  toolActive?: boolean;
  tools: SidebarTool[];
}

export function Sidebar({ step, values, locked, safety, onLeave, leaving, onNavigate, onShowLogs, onShowGuide, onShowNotice, qqGroup, toolActive, tools }: SidebarProps) {
  const [copied, setCopied] = useState(false);
  // 新手用不到这些工具，默认收起；展开过就记住
  const [toolsOpen, setToolsOpen] = useState(() => storage.toolsOpen());
  const showTools = toolsOpen || Boolean(toolActive);
  // 完成页上所有步骤都显示为已完成
  const current = step === 'done' ? WIZARD_STEPS.length : WIZARD_STEPS.findIndex((s) => s.id.includes(step));

  const toggleTools = () => {
    storage.setToolsOpen(!showTools);
    setToolsOpen(!showTools);
  };

  const copyQQ = async () => {
    if (!qqGroup) return;
    try {
      await navigator.clipboard.writeText(qqGroup);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch { setCopied(false); }
  };

  return (
    <aside className="rail">
      <div className="rail-scroll">
        <ol className="rail-steps">
          {WIZARD_STEPS.map((s, i) => {
            const done = i < current;
            // 在工具页里时，当前步骤只是“暂离”，点击即可返回
            const paused = Boolean(toolActive) && i === current;
            const active = i === current && !toolActive;
            const clickable = !locked && step !== 'done' && (done || paused);
            const state = done ? 'done' : active ? 'active' : paused ? 'paused' : 'todo';
            const value = values[i] ?? (paused ? '点击返回' : null);
            return (
              <li key={s.label} className={state}>
                <button className="rail-step" disabled={!clickable} onClick={() => onNavigate(s.id[0])} aria-current={active ? 'step' : undefined}>
                  <span className="rail-dot">
                    {done ? <Check size={12} strokeWidth={3} /> : active && locked ? <Loader2 size={12} className="spin" /> : i + 1}
                  </span>
                  <span className="rail-text">
                    <strong>{s.label}</strong>
                    {value && <small title={value}>{value}</small>}
                  </span>
                </button>
              </li>
            );
          })}
        </ol>

        <SafetyCard safety={safety} onLeave={onLeave} leaving={leaving} />

        <div className="rail-group">
          <button className="rail-toggle" onClick={toggleTools} aria-expanded={showTools} disabled={Boolean(toolActive)}>
            进阶工具 <ChevronDown size={14} className={showTools ? 'open' : ''} />
          </button>
          {showTools && tools.map((tool) => (
            <button
              key={tool.key}
              className={`rail-tool ${tool.active ? 'active' : ''}`}
              onClick={tool.onOpen}
              disabled={locked || Boolean(tool.unavailable)}
              title={tool.unavailable ?? tool.hint}
            >
              {tool.icon}<span>{tool.label}</span>
            </button>
          ))}
        </div>
      </div>

      <div className="rail-foot">
        <div className="rail-actions">
          <button onClick={onShowGuide}><LifeBuoy size={14} /> 帮助</button>
          {onShowNotice && <button onClick={onShowNotice} title="刷机包作者写的说明"><BookOpen size={14} /> 须知</button>}
          <button onClick={onShowLogs}><ScrollText size={14} /> 日志</button>
        </div>
        {qqGroup && (
          <button className="rail-qq" onClick={() => void copyQQ()} title="点击复制群号">
            <span>交流群</span>
            <b className="mono">{qqGroup}</b>
            {copied ? <Check size={12} className="ok" /> : <Copy size={12} />}
          </button>
        )}
      </div>
    </aside>
  );
}
