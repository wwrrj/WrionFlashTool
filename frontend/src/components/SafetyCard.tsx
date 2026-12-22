import { Loader2, Undo2 } from 'lucide-react';

export interface Safety {
  /** safe：手机没有被改动；writing：正在写入；danger：写入中断；neutral：其他 */
  tone: 'safe' | 'writing' | 'danger' | 'neutral';
  title: string;
  text: string;
}

interface SafetyCardProps {
  safety: Safety;
  /** 手机停在 Fastboot 且没有被改动时，可以直接重启回原系统。 */
  onLeave?: () => void;
  leaving?: boolean;
}

/** 侧栏里一直可见的安全状态：手机有没有被改动、现在能不能停下来。 */
export function SafetyCard({ safety, onLeave, leaving }: SafetyCardProps) {
  return (
    <section className={`safety ${safety.tone}`} aria-live="polite">
      <strong><i />{safety.title}</strong>
      <p>{safety.text}</p>
      {onLeave && (
        <button onClick={onLeave} disabled={leaving}>
          {leaving ? <Loader2 size={13} className="spin" /> : <Undo2 size={13} />} 先不刷了，重启回原系统
        </button>
      )}
    </section>
  );
}
