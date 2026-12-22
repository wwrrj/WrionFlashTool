import { useState } from 'react';
import { ArrowRight, Check, ChevronDown, LifeBuoy } from 'lucide-react';

/** 只让用户确认工具查不到的事；机型、解锁状态等由工具连接手机后检查。 */
const CHECKS = [
  {
    text: '重要资料已经备份，或者手机里没有要留的东西',
    how: '怎么备份？',
    detail: '把照片、视频复制到电脑或云端；微信可以在“设置 → 聊天 → 聊天记录迁移与备份”里备份到电脑。第一次装别的系统一定会清空手机。',
  },
  {
    text: '数据线插得稳，刷入时我不会拔线，也不碰手机',
    how: '为什么要这样？',
    detail: '写入系统时断线或断电，是刷机最主要的风险。建议用原装数据线直接插电脑，不用扩展坞；手机电量保持在 50% 以上，笔记本接上电源。',
  },
];

const TOOL_CHECKS = ['刷机包是不是给这台手机的', '手机有没有解锁 Bootloader（启动锁）', '手机的系统分区够不够大', '刷机包版本会不会太旧'];

export function WelcomePage({ onAgree, onShowGuide }: { onAgree: () => void; onShowGuide: () => void }) {
  const [checked, setChecked] = useState<boolean[]>(CHECKS.map(() => false));
  const all = checked.every(Boolean);

  return (
    <main className="page center-page">
      <div className="welcome">
        <div className="welcome-main">
          <h1>第一次刷机？<br />准备好两件事就行</h1>
          <p className="lead">选刷机包、连接手机、检查手机，都不会改动你的手机。真正写入之前，工具会再问你一次。</p>
          <div className="check-list">
            {CHECKS.map(({ text, how, detail }, i) => (
              <div key={text} className={`check-row ${checked[i] ? 'on' : ''}`}>
                <label>
                  <input type="checkbox" checked={checked[i]} onChange={() => setChecked((prev) => prev.map((v, j) => (j === i ? !v : v)))} />
                  <span>{text}</span>
                </label>
                <details className="tips"><summary><ChevronDown size={13} /> {how}</summary><p>{detail}</p></details>
              </div>
            ))}
          </div>
          <div className="welcome-actions">
            <button className="btn primary large" disabled={!all} onClick={onAgree}>准备好了，开始 <ArrowRight size={17} /></button>
            <button className="link-btn" onClick={onShowGuide}><LifeBuoy size={14} /> 会变砖吗？先看新手帮助</button>
          </div>
        </div>
        <aside className="welcome-side">
          <h2>这些不用你判断</h2>
          <p>连上手机后，工具会自动检查：</p>
          <ul>{TOOL_CHECKS.map((t) => <li key={t}><Check size={15} strokeWidth={2.6} />{t}</li>)}</ul>
          <p>发现问题会停下来，告诉你怎么处理。</p>
        </aside>
      </div>
    </main>
  );
}
