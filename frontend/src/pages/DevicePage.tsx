import { useState } from 'react';
import { ArrowLeft, ArrowRight, CheckCircle2, ChevronDown, Loader2, RefreshCw, ShieldCheck, Smartphone, TriangleAlert, Usb } from 'lucide-react';
import { PageFrame } from '../components/PageFrame';
import { PhoneAside } from '../components/PhoneMirror';
import { explainError } from '../lib/explain';
import { modeLabel, shortSerial } from '../lib/format';
import type { useDevices } from '../hooks/useDevices';
import { useUsbDriver } from '../hooks/useUsbDriver';
import type { DeviceSummary, FlashProfile } from '../types';

interface DevicePageProps {
  devices: ReturnType<typeof useDevices>;
  profile: FlashProfile;
  /** 正在读取手机信息（机型、Super 容量、防回滚、解锁状态）。 */
  checking: boolean;
  checkError: string | null;
  /** 用户选择“先不刷了”之后的结果说明。 */
  leaveNote: { ok: boolean; text: string } | null;
  onBack: () => void;
  /** 检查手机，通过后进入下一步。 */
  onCheck: () => void;
}

type Way = 'on' | 'fastboot';

/** 手机已插上，但还需要用户在手机上操作，工具暂时控制不了它。 */
const needsAttention = (d?: DeviceSummary) => (d?.mode === 'unauthorized' || d?.mode === 'offline' ? d.mode : null);

export function DevicePage({ devices, profile, checking, checkError, leaveNote, onBack, onCheck }: DevicePageProps) {
  const { devices: list, current, scanning, scanError } = devices;
  const [way, setWay] = useState<Way>('on');
  const driver = useUsbDriver(list.length === 0 && !checking);
  const missingDriver = driver.needed && (driver.status?.missing_devices.length ?? 0) > 0;
  // FlashProfile 刷机包刷入时要切换到 Fastbootd：它和 Fastboot 是两个 USB 设备，驱动要另外匹配
  const suggestDriver = driver.needed && profile.kind !== 'official' && driver.status?.installed === false && !driver.result;
  const installDriver = () => void driver.install().then(() => devices.scan());
  const matches = (product?: string | null) => !product || profile.codenames.includes(product);
  // 只有 Bootloader 报告的机型才能判定“不匹配”；系统里的机型会被 ColorOS 等第三方系统改掉
  const mismatch = current ? !matches(current.product) && Boolean(current.model_certain) : false;
  const unsure = current ? !matches(current.product) && !current.model_certain : false;
  const attention = needsAttention(current);
  const ready = Boolean(current) && !mismatch && !attention;
  const inFastboot = current?.mode === 'fastboot' || current?.mode === 'fastbootd';

  const hint = checking
    ? '检查期间请勿拔线'
    : !current ? '连上手机后就能继续'
      : attention === 'unauthorized' ? '请先在手机上点“允许”'
        : attention ? '请重新插拔数据线'
          : mismatch ? '手机和刷机包对不上' : undefined;

  const aside = checking
    ? <PhoneAside screen="fastboot" cable="plugged" title="手机会变成这样">黑底橙字是正常的，停着不动也正常。</PhoneAside>
    : attention === 'unauthorized'
      ? <PhoneAside screen="usb" cable="plugged" title="在手机上点“允许”">没看到弹窗就解锁屏幕，再重新插一次线。</PhoneAside>
      : current
        ? <PhoneAside screen={inFastboot ? 'fastboot' : current.mode === 'recovery' ? 'boot' : 'home'} cable="plugged" title="已连接">{inFastboot ? '手机停在 FASTBOOT 画面，等待下一步。' : '保持亮屏，不用操作手机。'}</PhoneAside>
        : way === 'on'
          ? <PhoneAside screen="usb" title="手机会弹出这个">勾选“一律允许”，再点“允许”。</PhoneAside>
          : <PhoneAside screen="fastboot" title="看到这个就对了">不同手机的画面略有差别。</PhoneAside>;

  const driverResult = (
    <>
      {driver.result && <div className="callout info"><CheckCircle2 size={16} /><span>{driver.result.message}{driver.result.reboot_required ? '。' : list.length ? '，可以继续下一步。' : '，请重新插拔数据线。'}</span></div>}
      {driver.error && <div className="callout danger"><TriangleAlert size={16} /><span className="pre">{driver.error}</span></div>}
    </>
  );
  const checkAdvice = checkError && !checking ? explainError(checkError) : null;

  return (
    <PageFrame
      title={checking ? '正在检查手机' : attention ? '手机插上了，还差一步' : mismatch ? '这个刷机包不适合这台手机' : list.length ? '找到手机了' : '连接手机'}
      description={checking
        ? '正在核对机型、解锁状态、系统分区和数据线。这一步只读取信息，不会写入任何内容。'
        : attention || mismatch ? '手机没有被改动，处理好下面的问题再继续。'
          : list.length ? '下一步会检查这台手机能不能刷入这个包，只读取信息，不会改动手机。' : '用数据线把手机连到电脑，连好后这里会自动识别。'}
      aside={aside}
      secondary={<button className="btn" onClick={onBack} disabled={checking}><ArrowLeft size={15} /> 上一步</button>}
      hint={hint}
      primary={<button className="btn primary large" disabled={!ready || checking} onClick={onCheck}>
        {checking ? <><Loader2 size={16} className="spin" /> 正在检查…</> : <>检查手机 <ArrowRight size={17} /></>}
      </button>}
    >
      {leaveNote && !checking && <div className={`callout ${leaveNote.ok ? 'safe' : 'danger'}`}>{leaveNote.ok ? <CheckCircle2 size={16} /> : <TriangleAlert size={16} />}<span className="pre">{leaveNote.text}</span></div>}
      {devices.flapping && !checking && (
        <div className="callout warn"><TriangleAlert size={16} /><span><b>手机和电脑的连接断断续续，多半是数据线接触不良。</b>换一根线或换一个 USB 口（不要用扩展坞），插紧后再继续。如果是你自己插拔的，不用管这条提示。</span></div>
      )}
      {checkAdvice && (
        <section className="card problem-card">
          <div className="problem-head"><TriangleAlert size={18} /><div><strong>{checkAdvice.title}</strong><p>检查没有通过，手机没有被写入任何内容。</p></div></div>
          <ol className="steps compact">{checkAdvice.steps.map((s) => <li key={s}>{s}</li>)}</ol>
          <details className="tips"><summary><ChevronDown size={14} /> 技术详情</summary><pre className="error-text">{checkError}</pre></details>
        </section>
      )}
      {checking ? (
        <ol className="plain-steps">
          <li><b>手机可能会自动重启一次</b><span>开机状态的手机会切换到 FASTBOOT 画面，不需要你操作。</span></li>
          <li><b>读取手机信息，试一下数据线</b><span>往手机内存里传几份数据，看会不会断，不写入手机。通常不到一分钟，读完自动进入下一步。</span></li>
        </ol>
      ) : list.length === 0 ? (
        <>
          <div className="segmented wide" role="group" aria-label="手机现在的状态">
            <button className={way === 'on' ? 'on' : ''} aria-pressed={way === 'on'} onClick={() => setWay('on')}>手机能正常开机</button>
            <button className={way === 'fastboot' ? 'on' : ''} aria-pressed={way === 'fastboot'} onClick={() => setWay('fastboot')}>开不了机，或找不到手机</button>
          </div>
          {way === 'on' ? (
            <ol className="plain-steps">
              <li><b>打开 USB 调试</b><span>小米手机：设置 → 我的设备 → 全部参数与信息，连点“OS 版本”或“MIUI 版本”7 次；再到 更多设置 → 开发者选项，打开“USB 调试”。</span></li>
              <li><b>插上数据线</b><span>用原装或能传数据的线，直接插电脑，不用扩展坞。</span></li>
              <li><b>在手机上点“允许”</b><span>解锁屏幕，弹窗出现后点允许，右边就是它的样子。</span></li>
            </ol>
          ) : (
            <ol className="plain-steps">
              <li><b>把手机关机</b><span>关不掉就长按电源键约 10 秒，等屏幕熄灭。</span></li>
              <li><b>同时按住 音量下 + 电源键</b><span>看到橙色 FASTBOOT 字样再松手。</span></li>
              <li><b>插上数据线</b><span>还是找不到，就换一根线或换一个 USB 口。</span></li>
            </ol>
          )}
          <div className="searching"><Loader2 size={15} className="spin" /> 正在等待手机，连上后会自动识别</div>
          {missingDriver && !driver.result ? (
            <div className="driver-alert">
              <TriangleAlert size={18} />
              <div>
                <strong>手机已插上，但电脑缺少 USB 驱动</strong>
                <span>安装时 Windows 会弹出授权窗口，请点“是”。装好后重新插拔数据线。</span>
              </div>
              <button className="btn primary" onClick={installDriver} disabled={driver.installing}>
                {driver.installing ? <><Loader2 size={15} className="spin" /> 正在安装…</> : <><Usb size={15} /> 安装驱动</>}
              </button>
            </div>
          ) : way === 'fastboot' && driver.needed && (
            <div className="driver-row">
              <ShieldCheck size={16} />
              <span>
                <strong>Android USB 驱动</strong>
                <small>{driver.status?.installed ? '这台电脑已安装' : '电脑靠它识别手机，找不到手机时建议安装'}</small>
              </span>
              <button className="btn small" onClick={installDriver} disabled={driver.installing}>
                {driver.installing ? <Loader2 size={13} className="spin" /> : null}{driver.status?.installed ? '重新安装' : '安装驱动'}
              </button>
            </div>
          )}
          {driverResult}
          {scanError && <small className="bad">{scanError}</small>}
        </>
      ) : (
        <div className="device-list">
          {list.map((d) => {
            const selected = d.serial === current?.serial;
            const ok = matches(d.product);
            const bad = !ok && Boolean(d.model_certain);
            const wait = needsAttention(d);
            return (
              <button key={d.serial} className={`device-card ${selected ? 'selected' : ''} ${bad ? 'bad' : ''}`} aria-pressed={selected} onClick={() => devices.setSelectedSerial(d.serial)}>
                <span className="device-icon"><Smartphone size={20} /></span>
                <span className="device-text">
                  <strong>{ok && d.product ? profile.display_name : bad && d.product ? d.product : '已连接的手机'}</strong>
                  <small>{[d.product, modeLabel(d.mode), shortSerial(d.serial)].filter(Boolean).join(' · ')}</small>
                </span>
                {/* 读不到机型时不能说“匹配”，留给下一步检查 */}
                {wait
                  ? <span className="badge warn"><TriangleAlert size={13} /> {wait === 'unauthorized' ? '等待授权' : '连接不稳定'}</span>
                  : !d.product || (!ok && !bad)
                    ? <span className="badge">机型待检查</span>
                    : ok
                      ? <span className="badge ok"><CheckCircle2 size={13} /> 与刷机包匹配</span>
                      : <span className="badge bad"><TriangleAlert size={13} /> 机型不匹配</span>}
              </button>
            );
          })}
          <button className="link-btn rescan" onClick={() => void devices.scan()} disabled={scanning}>
            {scanning ? <Loader2 size={14} className="spin" /> : <RefreshCw size={14} />} 重新查找
          </button>
          {attention === 'unauthorized' && (
            <div className="callout warn"><TriangleAlert size={16} /><span><b>还差一步：在手机上点“允许”。</b>解锁手机屏幕，勾选“一律允许使用这台计算机进行调试”，再点“允许”。点完后这里会自动更新。</span></div>
          )}
          {attention === 'offline' && (
            <div className="callout warn"><TriangleAlert size={16} /><span><b>电脑和手机暂时没有连通。</b>重新插拔数据线，或换一个 USB 口；仍然不行就重启手机再试。</span></div>
          )}
          {unsure && !attention && (
            <div className="callout warn"><TriangleAlert size={16} /><span><b>手机现在的系统报告机型为 <span className="mono">{current?.product}</span>，和刷机包不一致。</b>刷过 ColorOS 等第三方系统后这是正常的，可以继续：点“检查手机”会核对真实机型，对不上就不会刷入。</span></div>
          )}
          {mismatch && (
            <div className="callout danger"><TriangleAlert size={16} /><span><b>刷机包不是给这台手机的，不能继续。</b>这台手机是 <b className="mono">{current?.product}</b>，刷机包适用于 <b className="mono">{profile.codenames.join(' / ')}</b>。刷错机型会让手机无法开机，请换成对应的刷机包。</span></div>
          )}
          {ready && !inFastboot && (
            <div className="callout info"><Smartphone size={16} /><span><b>点“检查手机”后，手机会自动重启，</b>屏幕变黑并出现橙色 FASTBOOT 字样。这是正常的，数据不会丢；随时可以让它重启回原来的系统。</span></div>
          )}
          {suggestDriver && !mismatch && (
            <div className="driver-alert">
              <Usb size={18} />
              <div>
                <strong>建议先安装 USB 驱动</strong>
                <span>刷入中途手机会切换模式，电脑需要这份驱动才能继续识别它。</span>
              </div>
              <button className="btn" onClick={installDriver} disabled={driver.installing}>
                {driver.installing ? <><Loader2 size={15} className="spin" /> 正在安装…</> : '安装驱动'}
              </button>
            </div>
          )}
          {driverResult}
        </div>
      )}
    </PageFrame>
  );
}
