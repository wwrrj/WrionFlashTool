import { useState } from 'react';
import { ArrowLeft, Play } from 'lucide-react';
import { PageFrame } from '../components/PageFrame';
import { PhoneMirror } from '../components/PhoneMirror';
import type { PhoneScreen } from '../components/PhoneMirror';
import { baseName } from '../lib/format';
import type { FlashOptions } from '../wizard';
import type { FlashProfile } from '../types';

interface ReviewPageProps {
  profile: FlashProfile;
  /** 手机代号，例如 shennong。 */
  product?: string;
  options: FlashOptions;
  onBack: () => void;
  onStart: () => void;
}

export function ReviewPage({ profile, product, options, onBack, onStart }: ReviewPageProps) {
  const [word, setWord] = useState('');
  const clean = options.mode === 'clean';
  // 输入法常常打出小写，不为大小写卡住用户
  const canStart = !clean || word.trim().toUpperCase() === profile.confirmation_word.toUpperCase();
  const script = profile.official && (clean ? profile.official.clean_script : profile.official.keep_data_script);

  const scenes: { screen: PhoneScreen; title: string; text: string }[] = [
    { screen: 'fastboot', title: '停在 FASTBOOT', text: '开始写入，屏幕不动是正常的' },
    ...(profile.kind === 'official' ? [] : [{ screen: 'fastbootd' as const, title: '自动切换画面', text: '写入系统，这一段最久' }]),
    options.reboot
      ? { screen: 'boot', title: '自动重启', text: '第一次开机要等几分钟' }
      : { screen: 'fastboot', title: '停住等你', text: '完成后长按电源键开机' },
  ];

  return (
    <PageFrame
      title="最后核对一遍"
      description="点开始之前，手机里的东西都没动过。整个过程通常十几分钟。"
      secondary={<button className="btn" onClick={onBack}><ArrowLeft size={15} /> 上一步</button>}
      hint={canStart ? undefined : `在上方输入 ${profile.confirmation_word} 后可以开始`}
      primary={<button className={`btn large ${clean ? 'danger' : 'primary'}`} disabled={!canStart} onClick={onStart}><Play size={16} /> {clean ? '清空手机并开始刷入' : '开始刷入'}</button>}
    >
      <dl className="kv review">
        <div><dt>把这个系统</dt><dd>{profile.package_name || profile.display_name}</dd></div>
        <div><dt>装到这台手机</dt><dd>{profile.display_name}{product && <small className="mono">{product}</small>}</dd></div>
        <div><dt>手机里的数据</dt><dd className={clean ? 'bad' : 'ok'}>{clean ? '全部清空，无法恢复' : '保留'}{script && <small className="mono">{script}</small>}</dd></div>
        {options.idSource === 'external' && <div><dt>另外刷入</dt><dd>外部 ID 补丁：{baseName(options.idPath)}</dd></div>}
      </dl>

      <section className="storyboard" aria-label="刷入时手机屏幕的变化">
        <h2>开始后，手机会依次变成这样</h2>
        <ol>
          {scenes.map((s) => (
            <li key={s.title}><PhoneMirror screen={s.screen} size="sm" /><div><strong>{s.title}</strong><span>{s.text}</span></div></li>
          ))}
        </ol>
        <p>期间不拔线、不按手机按键。手机电量保持 50% 以上，笔记本接上电源，不要合盖。</p>
      </section>

      {clean ? (
        <label className="confirm-wipe">
          <span><b>确认资料已经备份好了？</b>输入 <code>{profile.confirmation_word}</code>，表示同意清空手机。</span>
          <input className="input mono big" value={word} onChange={(e) => setWord(e.target.value)} placeholder={profile.confirmation_word} autoFocus spellCheck={false} autoComplete="off" />
        </label>
      ) : (
        <p className="hint-line">升级后如果开不了机，可以回来选“第一次装这个系统”重新刷，那样会清空数据。</p>
      )}
    </PageFrame>
  );
}
