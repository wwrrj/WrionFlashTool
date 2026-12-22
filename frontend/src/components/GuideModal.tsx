import { ChevronDown, LifeBuoy } from 'lucide-react';
import { Modal } from './Modal';

const QUESTIONS: { q: string; a: string }[] = [
  { q: '点到哪一步才会真的改动手机？', a: '只有第 4 步点“开始刷入”之后。在那之前，选刷机包、连接手机、检查手机都只读取信息，最多让手机重启到 FASTBOOT 画面。左侧的状态会一直告诉你手机有没有被改动。' },
  { q: '手机黑屏，只有橙色的 FASTBOOT，坏了吗？', a: '没有。这是手机专门用来接收新系统的模式，刷入时就应该停在这里。想退出时，长按电源键约 10 秒，手机会重启回原来的系统。' },
  { q: '会不会变砖？', a: '主要风险来自写入过程中断线、断电，或刷了别的机型的包。工具会检查机型和防回滚版本，不会执行锁定 Bootloader 的命令；你要做的是插稳数据线，中途不碰它。如果真的中断了，只要手机还能进入 FASTBOOT，通常重新刷一遍就能恢复。' },
  { q: '刷到一半失败了怎么办？', a: '别关机，也别重启手机，除非弹窗让你重新插线，否则也别拔线。按弹窗里的提示处理后点“重试”，工具会从头再刷一遍。' },
  { q: '照片和聊天记录会丢吗？', a: '“完整线刷”会全部清空，“保留数据更新”会保留。无论选哪种，都建议先把重要资料备份到电脑或云端。' },
  { q: '刷完后一直停在开机画面？', a: '第一次开机要整理数据，几分钟是正常的。如果超过 15 分钟仍没有变化，长按音量上 + 电源键进入 Recovery，清除数据后重启；用“保留数据更新”刷的，可以改用“完整线刷”再刷一次。' },
];

const TERMS: [string, string][] = [
  ['Bootloader', '手机的启动锁。解锁后才能安装别的系统'],
  ['Fastboot', '手机接收新系统的模式，黑底橙字'],
  ['Fastbootd', 'Fastboot 的另一种形式，写入系统分区时会自动切换过去'],
  ['Super 分区', '手机里存放系统的那块空间'],
  ['防回滚', '手机记录的最低系统版本，刷入更旧的底层会无法开机'],
  ['Recovery', '手机自带的恢复菜单，可以清除数据'],
];

export function GuideModal({ onClose }: { onClose: () => void }) {
  return (
    <Modal title="新手帮助" icon={<LifeBuoy size={17} />} width={580} onClose={onClose} footer={<button className="btn primary" onClick={onClose}>知道了</button>}>
      <div className="faq">
        {QUESTIONS.map(({ q, a }, i) => (
          <details key={q} open={i === 0}><summary>{q}<ChevronDown size={15} /></summary><p>{a}</p></details>
        ))}
      </div>
      <h3 className="guide-sub">常见名词</h3>
      <dl className="terms">{TERMS.map(([t, d]) => <div key={t}><dt>{t}</dt><dd>{d}</dd></div>)}</dl>
    </Modal>
  );
}
