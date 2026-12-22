import { useState } from 'react';
import {
  ArrowRight, BookOpen, CheckCircle2, ChevronDown, FileArchive, Folder, FolderOpen, Loader2, PackageCheck, TriangleAlert, UploadCloud,
} from 'lucide-react';
import { PageFrame } from '../components/PageFrame';
import { ProgressBar } from '../components/ProgressBar';
import { api, pickFile, pickFolder } from '../lib/api';
import { baseName, formatGiB, GIB } from '../lib/format';
import { storage } from '../lib/storage';
import { isZipPath } from '../hooks/useRomPackage';
import type { useRomPackage } from '../hooks/useRomPackage';
import type { FlashProfile } from '../types';

interface PackagePageProps {
  pkg: ReturnType<typeof useRomPackage>;
  profile: FlashProfile | null;
  profileError: string | null;
  onNext: () => void;
  onShowNotice: () => void;
}

export function PackagePage({ pkg, profile, profileError, onNext, onShowNotice }: PackagePageProps) {
  const [changing, setChanging] = useState(false);
  const { phase, info, dest, freeBytes, progress, error, dragging } = pkg;
  const [lastPackage] = useState(() => storage.lastPackage());


  const browseZip = async () => {
    const zip = await pickFile('刷机包', ['zip']);
    if (zip) void pkg.inspect(zip);
  };
  const browseDir = async () => {
    const dir = await pickFolder();
    if (dir && (await pkg.activateDir(dir))) setChanging(false);
  };
  const openRecent = async (path: string) => {
    if (await pkg.open(path)) setChanging(false);
  };
  const browseDest = async () => {
    const folder = await pickFolder();
    if (folder) void pkg.changeDest(folder);
  };

  const showCurrent = profile && !changing && phase === 'idle';
  const needed = info ? info.total_bytes + GIB / 2 : 0;
  const lowSpace = info && !info.already_extracted && freeBytes != null && freeBytes < needed;
  const percent = progress && progress.total_bytes > 0 ? (progress.done_bytes / progress.total_bytes) * 100 : 0;

  let body;
  if (phase === 'extracting' && info) {
    body = (
      <section className="card">
        <div className="card-title"><Loader2 size={18} className="spin" /> 正在解压刷机包</div>
        <p className="muted">第一次使用需要解压，约占用 {formatGiB(info.total_bytes)}。请保持软件打开；中途关闭也没关系，下次选择同一个包会接着解压。</p>
        <ProgressBar
          percent={percent}
          label={progress?.current ? `正在解压 ${baseName(progress.current)}` : '正在准备…'}
          detail={`${Math.floor(percent)}% · ${formatGiB(progress?.done_bytes)} / ${formatGiB(info.total_bytes)}`}
        />
        <div className="card-actions"><button className="btn" onClick={() => void api.cancelExtract()}>取消解压</button></div>
      </section>
    );
  } else if (phase === 'ready' && info) {
    body = (
      <section className="card">
        <PackageSummary name={info.package_name || info.display_name} device={info.display_name} codenames={info.codenames} meta={`${info.file_count} 个文件 · 解压后 ${formatGiB(info.total_bytes)}`} />
        <div className="dest-block">
          <label className="field-label">解压到</label>
          <div className="dest-row">
            <input className="input mono" value={dest} onChange={(e) => void pkg.changeDest(e.target.value.replace(/["']/g, ''))} />
            <button className="btn" onClick={() => void browseDest()}><FolderOpen size={15} /> 更改</button>
          </div>
          <small className={lowSpace ? 'bad' : 'muted'}>
            {info.already_extracted
              ? '这个刷机包已经解压过，直接使用即可。'
              : lowSpace
                ? `磁盘剩余 ${formatGiB(freeBytes)}，不够解压（约需 ${formatGiB(needed)}）。请更改到空间更大的磁盘。`
                : `需要约 ${formatGiB(needed)} 可用空间${freeBytes != null ? `，当前剩余 ${formatGiB(freeBytes)}` : ''}。中途中断可从断点继续。`}
          </small>
        </div>
        <div className="card-actions">
          <button className="btn" onClick={pkg.reset}>重新选择</button>
          <button className="btn primary" disabled={!dest.trim() || Boolean(lowSpace)} onClick={() => void pkg.extract().then((ok) => { if (ok) setChanging(false); })}>
            {info.already_extracted ? '使用此刷机包' : '解压并使用'} <ArrowRight size={16} />
          </button>
        </div>
      </section>
    );
  } else if (showCurrent) {
    body = (
      <section className="card current">
        <div className="badge-row">
          <div className="ready-badge"><CheckCircle2 size={15} /> 刷机包已就绪</div>
          {profile.kind === 'official' && <span className="kind-badge">小米官方线刷包</span>}
          {profile.cloud && <span className="kind-badge" title={profile.cloud.notes.join('\n')}>已应用云端方案</span>}
        </div>
        <PackageSummary name={profile.package_name || profile.display_name} device={profile.display_name} codenames={profile.codenames} meta={[profile.author, profile.build_date].filter(Boolean).join(' · ')} />
        {profile.cloud && <p className="muted">云端方案：{profile.cloud.title}{profile.cloud.profile_replaced ? '（已替换刷机方案）' : ''}{profile.cloud.files.length > 0 ? `，补充 ${profile.cloud.files.length} 个文件` : ''}</p>}
        <div className="card-actions">
          <button className="link-btn" onClick={onShowNotice}><BookOpen size={14} /> 刷入须知</button>
          <button className="btn" onClick={() => setChanging(true)}>更换刷机包</button>
        </div>
      </section>
    );
  } else {
    body = (
      <>
        <div className={`dropzone ${dragging ? 'over' : ''}`}>
          {phase === 'inspecting'
            ? <><Loader2 size={30} className="spin" /><strong>正在读取刷机包…</strong><small>大文件可能需要几秒</small></>
            : <>
                <UploadCloud size={32} />
                <strong>把下载好的刷机包拖到这里</strong>
                <small>一般是一个几 GB 的 .zip 文件，不用自己解压</small>
                <div className="dropzone-actions">
                  <button className="btn primary" onClick={() => void browseZip()}><FileArchive size={15} /> 选择 .zip 文件</button>
                  <button className="btn" onClick={() => void browseDir()}><Folder size={15} /> 选择已解压的文件夹</button>
                </div>
              </>}
        </div>
        {lastPackage && phase !== 'inspecting' && (
          <button className="recent" onClick={() => void openRecent(lastPackage)}>
            {isZipPath(lastPackage) ? <FileArchive size={16} /> : <Folder size={16} />}
            <span><small>上次使用{isZipPath(lastPackage) ? '' : '（已解压的文件夹）'}</small>{baseName(lastPackage)}</span>
            <ArrowRight size={15} />
          </button>
        )}
        {profile && <button className="link-btn" onClick={() => setChanging(false)}>返回当前刷机包</button>}
        <details className="tips">
          <summary><ChevronDown size={14} /> 支持哪些刷机包？</summary>
          <ul>
            <li>包内带有 flash_profile.toml 的刷机包：直接选 .zip，或选解压后的文件夹</li>
            <li>小米官方线刷包：先解压，再选含有 flash_all.bat 的那个文件夹</li>
            <li>卡刷包（在手机系统更新里安装的那种）不能用在这里</li>
          </ul>
        </details>
        {!profile && profileError && !profileError.includes('未找到') && !error && <div className="callout danger"><TriangleAlert size={16} /><span>{profileError}</span></div>}
      </>
    );
  }

  return (
    <PageFrame
      title={showCurrent ? '刷机包准备好了' : '选择刷机包'}
      description={showCurrent ? '核对一下，适用机型应该和你的手机一致。' : '就是你下载的新系统文件。选错也没关系，工具会核对它是不是给你手机的。'}
      primary={showCurrent ? <button className="btn primary large" onClick={onNext}>下一步：连接手机 <ArrowRight size={17} /></button> : undefined}
    >
      {body}
      {error && <div className="callout danger"><TriangleAlert size={16} /><span style={{ whiteSpace: 'pre-wrap' }}>{error}</span></div>}
    </PageFrame>
  );
}

function PackageSummary({ name, device, codenames, meta }: { name: string; device: string; codenames: string[]; meta: string }) {
  return (
    <div className="pkg-summary">
      <div className="pkg-icon"><PackageCheck size={24} /></div>
      <div>
        <strong>{name}</strong>
        <span>适用机型：{device} <em className="mono">({codenames.join(' / ')})</em></span>
        {meta && <small>{meta}</small>}
      </div>
    </div>
  );
}
