import { useEffect, useRef, useState } from 'react';
import { Minus, Square, X, Zap } from 'lucide-react';
import { getVersion } from '@tauri-apps/api/app';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ask } from '@tauri-apps/plugin-dialog';
import { isTauri } from '../lib/api';
import { isMac } from '../lib/platform';

const win = () => (isTauri() ? getCurrentWindow() : null);

export function Titlebar({ busy }: { busy: boolean }) {
  // 版本号取自 tauri.conf.json，发版时不用再改这里
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    if (isTauri()) getVersion().then(setVersion).catch(() => setVersion(null));
  }, []);

  // 刷入中关闭窗口前先确认。放在“关闭请求”里统一处理：自绘的关闭按钮、
  // macOS 的红色关闭按钮、Alt+F4 都会经过这里
  const busyRef = useRef(busy);
  useEffect(() => { busyRef.current = busy; }, [busy]);
  useEffect(() => {
    const w = win();
    if (!w) return;
    const sub = w.onCloseRequested(async (event) => {
      if (!busyRef.current) return;
      const sure = await ask('正在刷入中，现在关闭可能导致手机无法开机。确定要关闭吗？', { title: '正在刷入', kind: 'warning', okLabel: '仍然关闭', cancelLabel: '继续刷入' });
      if (!sure) event.preventDefault();
    });
    return () => { void sub.then((off) => off()).catch(() => undefined); };
  }, []);

  return (
    // macOS 使用系统自带的红绿灯按钮（悬浮在左上角），这里只留出位置
    <header className={`titlebar ${isMac ? 'mac' : ''}`}>
      <div
        className="titlebar-drag"
        onMouseDown={(e) => { if (e.button === 0) void win()?.startDragging(); }}
        onDoubleClick={() => { if (isMac) void win()?.toggleMaximize(); }}
      >
        <span className="brand-mark">W</span>
        <strong>Wrion</strong>
        <span className="brand-tool"><Zap size={10} strokeWidth={2.8} />FlashTool</span>
        {version && <small>v{version}</small>}
      </div>
      {!isMac && (
        <div className="titlebar-actions">
          <button className="win-btn" onClick={() => void win()?.minimize()} aria-label="最小化"><Minus size={15} /></button>
          <button className="win-btn" onClick={() => void win()?.toggleMaximize()} aria-label="最大化"><Square size={11} /></button>
          <button className="win-btn close" onClick={() => void win()?.close()} aria-label="关闭"><X size={15} /></button>
        </div>
      )}
    </header>
  );
}
