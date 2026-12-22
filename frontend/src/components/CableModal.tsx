import { Cable } from 'lucide-react';
import { Modal } from './Modal';

/** 检查手机时试传数据中途断开：刷入时也会断，先换线。留一个继续的出口，避免误判把人卡住。 */
export function CableModal({ onRetry, onIgnore, onClose }: { onRetry: () => void; onIgnore: () => void; onClose: () => void }) {
  return (
    <Modal
      title="数据线接触不良"
      icon={<Cable size={17} />}
      onClose={onClose}
      footer={<>
        <button className="btn" onClick={onIgnore}>不管它，继续</button>
        <button className="btn primary" onClick={onRetry}>换好了，重新检测</button>
      </>}
    >
      <p>刚才往手机试传数据时，连接中途断开了。刷到一半再断，手机可能暂时开不了机，所以工具先停在这里。<b>手机没有被改动。</b></p>
      <ol className="steps compact">
        <li>换一根能传数据的线，最好用手机原装线</li>
        <li>直接插电脑本身的 USB 口，台式机插机箱背面，不要用扩展坞或延长线</li>
        <li>两头插紧，手机平放，刷入期间不要碰它</li>
      </ol>
    </Modal>
  );
}
