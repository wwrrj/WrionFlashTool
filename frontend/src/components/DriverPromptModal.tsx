import { CheckCircle2, Loader2, TriangleAlert, Usb } from 'lucide-react';
import { Modal } from './Modal';
import { useUsbDriver } from '../hooks/useUsbDriver';
import type { DriverMissingEvent } from '../types';

interface DriverPromptModalProps {
  info: DriverMissingEvent;
  /** 关闭提示；后端仍在等待手机，驱动装好后会自动继续。 */
  onDismiss: () => void;
}

/**
 * 刷入过程中手机切换了模式（通常是进入 Fastbootd），但电脑没有对应的 USB 驱动。
 * 后端此时暂停等待；这里引导用户一键安装，手机被识别后弹窗会自动关闭。
 */
export function DriverPromptModal({ info, onDismiss }: DriverPromptModalProps) {
  const driver = useUsbDriver(false);
  const mode = info.mode === 'fastbootd' ? 'Fastbootd' : 'Fastboot';
  const installed = Boolean(driver.result);

  return (
    <Modal
      title="电脑缺少 USB 驱动"
      icon={<Usb size={17} />}
      onClose={onDismiss}
      footer={<>
        <button className="btn" onClick={onDismiss}>{installed ? '关闭' : '暂不安装，继续等待'}</button>
        {!installed && (
          <button className="btn primary" onClick={() => void driver.install()} disabled={driver.installing}>
            {driver.installing ? <><Loader2 size={15} className="spin" /> 正在安装…</> : <><Usb size={15} /> 一键安装驱动</>}
          </button>
        )}
      </>}
    >
      <p>手机已经进入 <b>{mode}</b> 模式，但电脑还没有这个模式的 USB 驱动，所以识别不到它。</p>
      <p><b>刷入已暂停等待，没有失败。</b>请不要拔线，也不要操作手机。安装驱动后会自动继续，不需要重新开始。</p>
      {!installed && !driver.error && <p className="muted">安装时 Windows 会弹出“用户账户控制”窗口，请点“是”。</p>}
      {installed && (
        <div className="callout info">
          <CheckCircle2 size={16} />
          <span>{driver.result?.message}。{driver.result?.reboot_required
            ? '这台电脑需要重启后驱动才能生效，本次刷入可能会超时；重启电脑后重新刷入即可。'
            : '正在等待电脑识别手机，识别后这个窗口会自动关闭。如果半分钟后仍没有反应，请重新插拔一次数据线。'}</span>
        </div>
      )}
      {driver.error && <div className="callout danger"><TriangleAlert size={16} /><span style={{ whiteSpace: 'pre-wrap' }}>{driver.error}</span></div>}
    </Modal>
  );
}
