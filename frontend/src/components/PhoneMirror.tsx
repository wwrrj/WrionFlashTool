import type { ReactNode } from 'react';
import { Check } from 'lucide-react';

/** 手机此刻大概显示的画面。 */
export type PhoneScreen = 'empty' | 'home' | 'usb' | 'fastboot' | 'fastbootd' | 'recovery' | 'boot' | 'ready';

const SCREEN_LABELS: Record<PhoneScreen, string> = {
  empty: '等待连接的手机',
  home: '手机正常开机的桌面',
  usb: '手机弹出“允许 USB 调试吗？”',
  fastboot: '黑色屏幕上显示橙色 FASTBOOT 字样',
  fastbootd: '黑色屏幕上显示 fastbootd 字样',
  recovery: 'Recovery 正在清除数据',
  boot: '开机画面',
  ready: '新系统已启动',
};

const SCREENS: Record<PhoneScreen, ReactNode> = {
  empty: null,
  home: <><span className="ps-clock">10:08</span><span className="ps-apps">{Array.from({ length: 8 }, (_, i) => <i key={i} />)}</span></>,
  usb: (
    <>
      <span className="ps-clock">10:08</span>
      <span className="ps-dialog"><b>允许 USB 调试吗？</b><small>一律允许使用这台计算机进行调试</small><span><em>取消</em><em className="hit">允许</em></span></span>
    </>
  ),
  fastboot: <span className="ps-fastboot">FASTBOOT</span>,
  fastbootd: <span className="ps-fastboot small">fastbootd</span>,
  recovery: <span className="ps-recovery">正在清除数据<i /></span>,
  boot: <span className="ps-boot"><i /><i /><i /></span>,
  ready: <><span className="ps-clock">10:08</span><span className="ps-ready"><Check size={22} strokeWidth={2.6} /></span></>,
};

interface PhoneMirrorProps {
  screen: PhoneScreen;
  size?: 'lg' | 'sm';
  /** 数据线：plugged 已连接，flowing 正在传输。 */
  cable?: 'none' | 'plugged' | 'flowing';
}

/** 画出手机现在应该有的样子，用户抬头对一眼就知道是否正常。 */
export function PhoneMirror({ screen, size = 'lg', cable = 'none' }: PhoneMirrorProps) {
  return (
    <div className={`phone ${size}`} role="img" aria-label={`示意图：${SCREEN_LABELS[screen]}`}>
      <div className="phone-body"><div key={screen} className={`phone-screen s-${screen}`}>{SCREENS[screen]}</div></div>
      {cable !== 'none' && <div className={`phone-cable ${cable}`} />}
    </div>
  );
}

/** 页面右侧的“手机现在的样子”：示意图 + 一句说明。 */
export function PhoneAside({ screen, cable, title, children }: { screen: PhoneScreen; cable?: PhoneMirrorProps['cable']; title: string; children?: ReactNode }) {
  return (
    <div className="phone-aside">
      <PhoneMirror screen={screen} cable={cable} />
      <strong>{title}</strong>
      {children && <p>{children}</p>}
    </div>
  );
}
