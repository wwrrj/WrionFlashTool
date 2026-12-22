import { useCallback, useEffect, useState } from 'react';
import { DriverPromptModal } from './components/DriverPromptModal';
import { ErrorModal } from './components/ErrorModal';
import { GuideModal } from './components/GuideModal';
import { CableModal } from './components/CableModal';
import { LockedModal } from './components/LockedModal';
import { LogDrawer } from './components/LogDrawer';
import { NoticeModal } from './components/NoticeModal';
import type { Safety } from './components/SafetyCard';
import { Sidebar } from './components/Sidebar';
import type { SidebarTool } from './components/Sidebar';
import { Cpu, HardDrive, KeyRound, Sparkles } from 'lucide-react';
import { SuperShortModal } from './components/SuperShortModal';
import { Titlebar } from './components/Titlebar';
import { UpdateModal } from './components/UpdateModal';
import { useDevices } from './hooks/useDevices';
import { useFlashEvents } from './hooks/useFlashEvents';
import { useRomPackage } from './hooks/useRomPackage';
import { api, isTauri } from './lib/api';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { errorMessage, formatGiB, modeLabel } from './lib/format';
import { storage } from './lib/storage';
import { BoardIdPage } from './pages/BoardIdPage';
import { DonePage } from './pages/DonePage';
import { ExpandPage } from './pages/ExpandPage';
import { IdPage } from './pages/IdPage';
import { DevicePage } from './pages/DevicePage';
import { PackagePage } from './pages/PackagePage';
import { PlanPage } from './pages/PlanPage';
import { ReviewPage } from './pages/ReviewPage';
import { RootPage } from './pages/RootPage';
import { RunPage } from './pages/RunPage';
import { WelcomePage } from './pages/WelcomePage';
import { DEFAULT_OPTIONS } from './wizard';
import type { FlashOptions, Step } from './wizard';
import type { EnvReport, FlashProfile, UpdateInfo, WipeOutcome } from './types';
import './styles/app.css';

export function App() {
  const [step, setStep] = useState<Step>(() => {
    // 浏览器预览可用 ?step=device 等直接打开某一页，方便调界面
    const previewStep = !isTauri() && new URLSearchParams(window.location.search).get('step');
    if (previewStep) return previewStep as Step;
    return storage.agreed() ? 'package' : 'welcome';
  });
  const [profile, setProfile] = useState<FlashProfile | null>(null);
  const [profileError, setProfileError] = useState<string | null>(null);
  const [options, setOptions] = useState<FlashOptions>(DEFAULT_OPTIONS);
  const [preparing, setPreparing] = useState(true);
  const [extraLabel, setExtraLabel] = useState<string | null>(null);
  /** 刷入结束时手机是否真的重启了（用于完成页提示）。 */
  const [rebooted, setRebooted] = useState(false);
  /** 用户数据的清除结果；failed 时完成页提供“重试清除数据”。 */
  const [wipe, setWipe] = useState<WipeOutcome>('skipped');
  const [wiping, setWiping] = useState(false);
  const [wipeError, setWipeError] = useState<string | null>(null);
  /** 本次刷入开始的时间，用于显示已用时。 */
  const [startedAt, setStartedAt] = useState(() => Date.now());
  const [error, setError] = useState<string | null>(null);
  const [logsOpen, setLogsOpen] = useState(false);
  const [noticeOpen, setNoticeOpen] = useState(false);
  const [guideOpen, setGuideOpen] = useState(false);
  /** 进入扩容工具前所在的步骤，退出工具时回到这里。 */
  const [returnStep, setReturnStep] = useState<Step>('device');
  /** 工具页（扩容 / 刷入 ID / 读取主板 ID）正在执行，期间锁定导航。 */
  const [toolBusy, setToolBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  /** 预检发现 super 容量不足时的报告，非空即弹出扩容提示。 */
  const [superShort, setSuperShort] = useState<EnvReport | null>(null);
  /** 预检发现 Bootloader 没有解锁；值为检查通过后要继续的操作。 */
  const [locked, setLocked] = useState<{ proceed: () => void } | null>(null);
  /** 试传数据时断开；retry 重新检测，proceed 不管它继续。 */
  const [badCable, setBadCable] = useState<{ retry: () => void; proceed: () => void } | null>(null);
  /** 最近一次通过的检查结果。有值说明手机正停在 Fastboot。 */
  const [report, setReport] = useState<EnvReport | null>(null);
  /** 这台手机已经写入过内容：flash 写入中断，flashed 刷入成功，tool 用进阶工具操作过。有值就不能再说“没有被改动”。 */
  const [touched, setTouched] = useState<'flash' | 'tool' | 'flashed' | null>(null);
  /** 被写入过的那台手机；换一台手机后标记作废。 */
  const [touchedSerial, setTouchedSerial] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);
  const [leaveNote, setLeaveNote] = useState<{ ok: boolean; text: string } | null>(null);
  /** 启动时检查到的新版本，非空即弹出更新提示。 */
  const [update, setUpdate] = useState<UpdateInfo | null>(null);

  const events = useFlashEvents();
  const { addLog } = events;

  const loadProfile = useCallback(async () => {
    try {
      setProfile(await api.getProfile());
      setProfileError(null);
    } catch (e) {
      setProfile(null);
      setProfileError(errorMessage(e));
    }
  }, []);

  useEffect(() => { void loadProfile(); }, [loadProfile]);

  // 启动时检查一次更新；网络不通时只记日志，不打扰刷机
  useEffect(() => {
    api.checkUpdate()
      .then((info) => {
        if (!info.available) return;
        addLog(`[更新] 发现新版本 v${info.latest}（当前 v${info.current}）`);
        if (info.required || storage.skippedVersion() !== info.latest) setUpdate(info);
      })
      .catch((e) => addLog(`[更新] 检查更新失败：${errorMessage(e)}`));
  }, [addLog]);

  const openDownload = async () => {
    if (!update) return;
    try {
      await api.openDownload(update.download_url);
      if (!update.required) setUpdate(null);
    } catch (e) {
      // 弹窗保持打开，用户可以复制里面的下载地址
      addLog(`[更新] 无法打开下载页：${errorMessage(e)}`);
    }
  };

  const pkg = useRomPackage(step === 'package', (root) => {
    addLog(`[刷机包] 已启用：${root}`);
    void loadProfile();
  });
  // 检查手机时设备会重启，暂停自动检测以免干扰
  const devices = useDevices(Boolean(profile), step === 'device' && !checking);

  // 阶段 2 起开始写入。标记一旦设上就保留：失败重试时阶段会清零，但手机已经不是原样了
  const writing = step === 'run' && (events.stage?.stage ?? 0) >= 2;
  const { selectedSerial } = devices;
  useEffect(() => {
    if (!writing) return;
    setTouched('flash');
    setTouchedSerial(selectedSerial);
  }, [writing, selectedSerial]);
  // 读取主板 ID 不改动手机，其他工具都会写入
  const toolWriting = toolBusy && step !== 'boardid';
  useEffect(() => {
    if (!toolWriting) return;
    setTouched((prev) => prev ?? 'tool');
    setTouchedSerial(selectedSerial);
  }, [toolWriting, selectedSerial]);

  const patchOptions = useCallback((patch: Partial<FlashOptions>) => setOptions((prev) => ({ ...prev, ...patch })), []);

  /**
   * 读取机型、super 容量和防回滚版本，不写入任何内容。
   * super 不足或没有解锁时弹出说明并返回 null；防回滚不通过时抛出错误。
   * onUnlockedAnyway：用户确定手机已解锁（误报）时继续的操作。
   * onBadCable：试传数据断开时弹窗里的两个操作；为空表示用户已选择不管它。
   */
  const precheck = async (ignoreLock: boolean, onUnlockedAnyway: () => void, onBadCable: { retry: () => void; proceed: () => void } | null): Promise<EnvReport | null> => {
    addLog('>>> 检查手机：机型、Super 容量、防回滚…');
    const report = await api.diagnostics(devices.selectedSerial);
    if (!report.super_ready) {
      addLog(`[检查未通过] Super 容量 ${formatGiB(report.super_bytes)}，刷机包需要 ${formatGiB(report.super_required)}`);
      setSuperShort(report);
      return null;
    }
    if (!report.anti_ok) {
      throw new Error(`防回滚检查未通过：手机的防回滚版本是 ${report.anti ?? '?'}，刷机包是 ${report.anti_package ?? '?'}。\n刷入防回滚版本更低的系统会导致手机无法开机，请换用更新的刷机包。`);
    }
    if (report.unlocked === false && !ignoreLock) {
      addLog('[检查未通过] 手机报告 Bootloader 未解锁');
      setLocked({ proceed: onUnlockedAnyway });
      return null;
    }
    if (report.link) addLog(`[数据线] ${report.link.message}`);
    if (report.link?.level === 'unstable' && onBadCable) {
      setBadCable(onBadCable);
      return null;
    }
    addLog(`[检查通过] ${report.product} · Super ${formatGiB(report.super_bytes)}`);
    return report;
  };

  const checkDevice = async (ignoreLock = false, ignoreCable = false) => {
    setChecking(true);
    setCheckError(null);
    setLeaveNote(null);
    setReport(null);
    try {
      const next = await precheck(ignoreLock, () => void checkDevice(true, ignoreCable), ignoreCable ? null : { retry: () => void checkDevice(ignoreLock), proceed: () => void checkDevice(ignoreLock, true) });
      if (next) {
        if (touchedSerial && touchedSerial !== selectedSerial) setTouched(null);
        setReport(next);
        setStep('plan');
      }
    } catch (e) {
      const message = errorMessage(e);
      addLog(`[检查失败] ${message}`);
      setCheckError(message);
    } finally {
      setChecking(false);
    }
  };

  /** 不刷了：手机还没有被改动，让它从 Fastboot 重启回原来的系统。 */
  const leave = async () => {
    setLeaving(true);
    try {
      await api.boardIdFix('reboot_system', report?.serial && isTauri() ? report.serial : devices.selectedSerial);
      addLog('[退出] 已让手机重启回原系统');
      setLeaveNote({ ok: true, text: '手机正在重启回原来的系统，数据和系统都没有被改动。看到桌面后就可以拔线了。' });
    } catch (e) {
      const message = errorMessage(e);
      addLog(`[退出] 重启失败：${message}`);
      setLeaveNote({ ok: false, text: '没能让手机自动重启。手机没有被改动，长按电源键约 10 秒就能回到原来的系统。' });
    } finally {
      setLeaving(false);
      setReport(null);
      setCheckError(null);
      setStep('device');
    }
  };

  const start = async (ignoreCable = false) => {
    if (!profile || !options.mode) return;
    const preserveData = options.mode === 'update';
    const serial = devices.selectedSerial;
    const external = options.idSource === 'external';
    const reboot = options.reboot;
    setError(null);
    setPreparing(true);
    setExtraLabel(null);
    setWipeError(null);
    setStartedAt(Date.now());
    events.resetProgress();
    setStep('run');
    try {
      // 刷入前再检查一次（手机可能已更换或重新连接），不通过就不会写入任何内容
      // 解锁状态在“连接手机”里已经确认过（含用户确认的误报），这里不再拦
      if (!(await precheck(true, () => undefined, ignoreCable ? null : { retry: () => void start(), proceed: () => void start(true) }))) {
        setStep('plan');
        return;
      }
      setPreparing(false);
      addLog(preserveData ? '>>> 开始系统更新（保留数据）…' : '>>> 开始完整线刷（清空数据）…');
      // 只在最后一步重启：后面还有 ID 补丁时，主流程不重启
      let outcome = await api.runFlash({
        chosenSerial: serial,
        preserveData,
        confirmWord: preserveData ? profile.update_confirmation_word || 'UPDATE' : profile.confirmation_word || 'WIPE',
        reboot: !external && reboot,
      });
      addLog(`[主流程完成] 日志保存于 ${outcome.log_path}`);
      let wipeResult = outcome.wipe;
      if (external) {
        // 刷 ID 要再进一次 Fastbootd，会冲掉“让 Recovery 清除数据”的指令；这种情况下刷完 ID 再清除一次
        const wipeAgain = wipeResult === 'via_recovery' || wipeResult === 'failed';
        setExtraLabel('正在刷入 ID 补丁…');
        addLog('>>> 开始刷入 ID 补丁…');
        outcome = await api.runIdFlash({ chosenSerial: serial, idFile: options.idPath, reboot: reboot && !wipeAgain });
        addLog(`[ID 补丁完成] 日志保存于 ${outcome.log_path}`);
        if (wipeAgain) {
          setExtraLabel('正在清除用户数据…');
          addLog('>>> 重新清除用户数据…');
          outcome = await api.wipeData({ chosenSerial: serial, reboot });
          wipeResult = outcome.wipe;
        }
      }
      setWipe(wipeResult);
      setTouched('flashed');
      setRebooted(outcome.rebooted);
      if (wipeResult === 'failed') addLog('[注意] 系统已刷入，但数据没有清除成功，手机停在 Fastboot');
      else if (reboot && !outcome.rebooted) addLog('[提示] 手机没有自动重启，请长按电源键手动重启');
      setStep('done');
    } catch (e) {
      const message = errorMessage(e);
      addLog(`[失败] ${message}`);
      setError(message);
    }
  };

  /** 完成页上的“重试清除数据”：只重做清除这一步，不重新刷入系统。 */
  const retryWipe = async () => {
    setWiping(true);
    setWipeError(null);
    addLog('>>> 重试清除用户数据…');
    try {
      const outcome = await api.wipeData({ chosenSerial: devices.selectedSerial, reboot: options.reboot });
      setWipe(outcome.wipe);
      setRebooted(outcome.rebooted);
      if (outcome.wipe === 'failed') setWipeError('还是没有清除成功。请按上面的第 2 步进入 Recovery 手动清除数据；失败原因见日志。');
    } catch (e) {
      const message = errorMessage(e);
      addLog(`[清除数据失败] ${message}`);
      setWipeError(message);
    } finally {
      setWiping(false);
    }
  };

  const openLogsFolder = () => {
    if (!profile) return;
    void api.openFolder(profile.logs_dir).catch((e) => addLog(`[打开目录失败] ${errorMessage(e)}`));
  };

  const agree = () => { storage.setAgreed(); setStep('package'); };
  const again = () => {
    setOptions(DEFAULT_OPTIONS);
    events.resetProgress();
    setReport(null);
    setTouched(null);
    setLeaveNote(null);
    setStep('device');
  };

  const device = devices.current;
  const showLogs = () => setLogsOpen(true);
  const running = step === 'run' && !error;
  const inTool = step === 'expand' || step === 'idtool' || step === 'boardid' || step === 'roottool';
  const openTool = (tool: Step) => {
    if (!inTool) setReturnStep(step);
    setStep(tool);
  };
  const openExpand = () => openTool('expand');
  const exitExpand = (expanded: boolean) => {
    if (expanded) {
      // 扩容会清空数据，之后只能完整线刷；回到连接手机重新检查容量
      patchOptions({ mode: 'clean' });
      setCheckError(null);
      setStep('device');
    } else {
      setStep(returnStep);
    }
  };
  const busy = running || toolBusy || wiping;
  const inFastboot = step === 'device'
    ? device?.mode === 'fastboot' || device?.mode === 'fastbootd'
    : Boolean(report);
  /** 系统报告的机型和刷机包对不上，但还没有经过 Bootloader 核对，不能当成真实机型显示。 */
  const modelUnsure = Boolean(device?.product && !device.model_certain && profile && !profile.codenames.includes(device.product));
  const canLeave = !touched && inFastboot && !busy && !checking && !inTool && (step === 'device' || step === 'plan' || step === 'review');

  const safety: Safety = (() => {
    if (touched === 'flashed' && !toolBusy) {
      return wipe === 'failed'
        ? { tone: 'danger', title: '先别重启手机', text: '新系统已写入，旧数据还没清除。' }
        : { tone: 'safe', title: '新系统已写入', text: rebooted ? '等手机自己开机就行。' : '长按电源键就能开机。' };
    }
    if (toolWriting) return { tone: 'writing', title: '正在操作手机', text: '不要拔线，也不要按手机按键。' };
    if (running && (writing || touched)) return { tone: 'writing', title: '正在写入手机', text: '不要拔线，也不要按手机按键。' };
    if (touched === 'flash') return { tone: 'danger', title: '写入没有完成', text: '先别关机、别重启手机。重新刷一遍通常就能恢复。' };
    if (touched === 'tool') return { tone: 'neutral', title: '你用工具操作过手机', text: '手机现在的状态，以工具页给出的提示为准。' };
    if (inFastboot) return { tone: 'safe', title: '手机没有被改动', text: '它只是停在 FASTBOOT 画面，系统和数据都在。' };
    return { tone: 'safe', title: '手机没有被改动', text: '点“开始刷入”之前，随时可以停下来。' };
  })();
  const isOfficial = profile?.kind === 'official';
  const tools: SidebarTool[] = [
    {
      // 不依赖刷机包：还没有 ID 补丁的用户正需要先读出主板 ID
      key: 'boardid',
      label: '读取主板 ID',
      hint: '制作 ID 补丁需要的序列号',
      icon: <Cpu size={15} />,
      active: step === 'boardid',
      onOpen: () => openTool('boardid'),
    },
    {
      // 默认可用：选了刷机包时用包里的镜像，没选时让用户选择镜像
      key: 'roottool',
      label: 'Root 修补刷入',
      hint: 'KernelSU · init_boot / APatch · boot',
      icon: <KeyRound size={15} />,
      active: step === 'roottool',
      onOpen: () => openTool('roottool'),
    },
    {
      key: 'idtool',
      label: '刷入 ID 补丁',
      hint: '更换 mi_ext 中的 ID',
      icon: <Sparkles size={15} />,
      unavailable: !profile ? '需要先选择刷机包' : isOfficial ? '官方线刷包不需要 ID 补丁' : undefined,
      active: step === 'idtool',
      onOpen: () => openTool('idtool'),
    },
    {
      key: 'expand',
      label: 'Super 扩容 / 恢复',
      hint: '分区容量不足时使用',
      icon: <HardDrive size={15} />,
      unavailable: !profile ? '需要先选择刷机包' : undefined,
      active: step === 'expand',
      onOpen: openExpand,
    },
  ];

  const railValues = [
    profile ? profile.package_name || profile.display_name : null,
    device ? `${report?.product || (modelUnsure ? null : device.product) || '机型待检查'} · ${report ? 'Fastboot' : modeLabel(device.mode)}` : null,
    options.mode ? (options.mode === 'clean' ? '全新安装，清空数据' : '升级，保留数据') : null,
    step === 'done' ? '已完成' : step === 'run' ? (error ? '没有完成' : preparing ? '正在检查' : '正在刷入') : null,
    step === 'done' ? (wipe === 'failed' ? '数据未清除' : '刷入成功') : null,
  ];

  return (
    <div className="app">
      <Titlebar busy={busy} />

      {step === 'welcome' ? <WelcomePage onAgree={agree} onShowGuide={() => setGuideOpen(true)} /> : (
      <div className="shell">
      <Sidebar
        step={inTool ? returnStep : step}
        toolActive={inTool}
        tools={tools}
        values={railValues}
        locked={busy || checking}
        safety={safety}
        onLeave={canLeave ? () => void leave() : undefined}
        leaving={leaving}
        onNavigate={setStep}
        onShowLogs={showLogs}
        onShowGuide={() => setGuideOpen(true)}
        onShowNotice={profile ? () => setNoticeOpen(true) : undefined}
        qqGroup={profile?.qq_group}
      />
      <div className="content">
      {step === 'package' && (
        <PackagePage key={profile?.rom_root ?? 'none'} pkg={pkg} profile={profile} profileError={profileError} onNext={() => setStep('device')} onShowNotice={() => setNoticeOpen(true)} />
      )}
      {step === 'device' && profile && (
        <DevicePage devices={devices} profile={profile} checking={checking} checkError={checkError} leaveNote={leaveNote} onBack={() => setStep('package')} onCheck={() => void checkDevice()} />
      )}
      {step === 'plan' && profile && (
        <PlanPage profile={profile} report={report} options={options} onChange={patchOptions} onBack={() => setStep('device')} onNext={() => setStep('review')} onOpenExpand={openExpand} />
      )}
      {step === 'review' && profile && <ReviewPage profile={profile} product={report?.product ?? device?.product} options={options} onBack={() => setStep('plan')} onStart={() => void start()} />}
      {step === 'run' && (
        <RunPage
          preparing={preparing} extraLabel={extraLabel} official={isOfficial} stage={events.stage} step={events.step} percent={events.percent}
          activity={events.activity} startedAt={startedAt} logs={events.logs} onShowLogs={showLogs}
          onInstallDriver={() => events.setDriverMissing({ mode: 'fastbootd', devices: [] })}
        />
      )}
      {step === 'done' && (
        <DonePage
          rebootWanted={options.reboot} rebooted={rebooted} wipe={wipe} wiping={wiping} wipeError={wipeError}
          onRetryWipe={() => void retryWipe()} onAgain={again} onClose={() => { if (isTauri()) void getCurrentWindow().close(); }} onShowLogs={showLogs} onOpenLogsFolder={openLogsFolder}
        />
      )}
      {step === 'expand' && profile && (
        <ExpandPage profile={profile} serial={devices.selectedSerial} logs={events.logs} onShowLogs={showLogs} onLog={addLog} onBusyChange={setToolBusy} onExit={exitExpand} />
      )}
      {step === 'boardid' && (
        <BoardIdPage onShowLogs={showLogs} onLog={addLog} onBusyChange={setToolBusy} onExit={() => setStep(returnStep)} />
      )}
      {step === 'roottool' && (
        <RootPage key={profile?.rom_root ?? 'none'} profile={profile} serial={devices.selectedSerial} logs={events.logs} onShowLogs={showLogs} onLog={addLog} onBusyChange={setToolBusy} onExit={() => setStep(returnStep)} />
      )}
      {step === 'idtool' && profile && (
        <IdPage serial={devices.selectedSerial} logs={events.logs} onShowLogs={showLogs} onLog={addLog} onBusyChange={setToolBusy} onExit={() => setStep(returnStep)} />
      )}
      </div>
      </div>
      )}

      {logsOpen && <LogDrawer logs={events.logs} onClose={() => setLogsOpen(false)} onClear={() => events.setLogs([])} onOpenFolder={openLogsFolder} />}
      {guideOpen && <GuideModal onClose={() => setGuideOpen(false)} />}
      {badCable && (
        <CableModal
          onClose={() => setBadCable(null)}
          onRetry={() => { setBadCable(null); badCable.retry(); }}
          onIgnore={() => { setBadCable(null); badCable.proceed(); }}
        />
      )}
      {locked && <LockedModal onCancel={() => setLocked(null)} onIgnore={() => { setLocked(null); locked.proceed(); }} />}
      {noticeOpen && profile && <NoticeModal profile={profile} onClose={() => setNoticeOpen(false)} />}
      {update && (
        <UpdateModal
          info={update}
          onDownload={() => void openDownload()}
          onSkip={() => { storage.setSkippedVersion(update.latest); setUpdate(null); }}
          onClose={() => setUpdate(null)}
        />
      )}
      {superShort && (
        <SuperShortModal
          current={superShort.super_bytes}
          required={superShort.super_required}
          canExpand={Boolean(profile?.expansion?.enabled)}
          onExpand={() => { setSuperShort(null); openExpand(); }}
          onCancel={() => { setSuperShort(null); setStep('device'); }}
        />
      )}
      {/* 手机切换模式后电脑缺驱动：后端在等待，这里引导安装；识别到手机后后端会让它自动关闭 */}
      {events.driverMissing && <DriverPromptModal info={events.driverMissing} onDismiss={() => events.setDriverMissing(null)} />}
      {/* 查看日志时暂时收起错误弹窗，关掉日志后回到这里，仍然可以重试 */}
      {error && !logsOpen && (
        <ErrorModal
          message={error}
          touched={touched === 'flash'}
          onBack={() => { setError(null); setStep('plan'); }}
          onRetry={() => void start()}
          onViewLogs={() => setLogsOpen(true)}
        />
      )}
    </div>
  );
}

export default App;
