import { LockKeyhole } from 'lucide-react';
import { Modal } from './Modal';

/** 检查发现 Bootloader 没有解锁：说明原因和办法。极少数手机会误报，留一个继续的出口。 */
export function LockedModal({ onCancel, onIgnore }: { onCancel: () => void; onIgnore: () => void }) {
  return (
    <Modal
      title="手机还没有解锁"
      icon={<LockKeyhole size={17} />}
      onClose={onCancel}
      footer={<>
        <button className="btn" onClick={onIgnore}>我确定已解锁，继续</button>
        <button className="btn primary" onClick={onCancel}>我知道了</button>
      </>}
    >
      <p>手机报告 Bootloader（手机的启动锁）仍是锁定状态。锁定时手机会拒绝写入新系统，所以工具先停在这里。<b>手机没有被改动。</b></p>
      <ol className="steps compact">
        <li>先备份资料：<b>解锁会清空手机数据</b></li>
        <li>按手机厂商的官方流程解锁。小米手机在“开发者选项 → 设备解锁状态”里绑定账号，再用官方解锁工具操作</li>
        <li>解锁完成后重新连接手机，回到这一步</li>
      </ol>
    </Modal>
  );
}
