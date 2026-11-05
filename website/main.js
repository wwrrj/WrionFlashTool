(() => {
  'use strict';

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  /* ================= 导航栏滚动边框 ================= */

  const nav = $('#top-nav');
  const onScroll = () => nav.classList.toggle('scrolled', window.scrollY > 8);
  window.addEventListener('scroll', onScroll, { passive: true });
  onScroll();

  /* ================= 复制反馈 ================= */

  async function copyWithFeedback(btn, text, idleLabel) {
    try {
      await navigator.clipboard.writeText(text);
      btn.textContent = '已复制';
    } catch {
      btn.textContent = '复制失败';
    }
    setTimeout(() => { btn.textContent = idleLabel; }, 1400);
  }

  $$('[data-copy-text]').forEach((btn) => {
    btn.addEventListener('click', () => copyWithFeedback(btn, btn.dataset.copyText, '复制'));
  });

  const copyPwdBtn = $('#copy-pwd');
  if (copyPwdBtn) {
    copyPwdBtn.addEventListener('click', () => {
      const pwdEl = $('#dl-pwd');
      const pwd = pwdEl ? pwdEl.textContent.trim() : copyPwdBtn.dataset.pwd;
      if (!pwd) return;
      copyPwdBtn.dataset.pwd = pwd;
      navigator.clipboard.writeText(pwd).then(
        () => { copyPwdBtn.textContent = '已复制'; },
        () => { copyPwdBtn.textContent = pwd; },
      );
      setTimeout(() => { copyPwdBtn.innerHTML = `<span id="dl-pwd">${pwd}</span>`; }, 1400);
    });
  }

  /* ================= 同步 version.json ================= */

  fetch('version.json', { cache: 'no-cache' })
    .then((r) => (r.ok ? r.json() : null))
    .then((rel) => {
      if (!rel) return;

      if (rel.version) {
        $('#dl-badge').textContent = `v${rel.version} · Windows 10 / 11`;
        $('#dl-drawer-label').textContent = `v${rel.version} 更新说明与 SHA256 校验`;
      }

      if (rel.date) {
        const dateEl = $('#dl-date');
        dateEl.textContent = rel.date;
        dateEl.setAttribute('datetime', rel.date);
      }

      const label = rel.download_label || '123 云盘';
      $('#dl-meta').textContent = `${label} · 单文件无需安装`;

      if (/^https:\/\//.test(rel.download_url || '')) {
        $('#dl-btn').href = rel.download_url;
        $('#nav-dl-btn').href = rel.download_url;

        const pwdWrap = $('#dl-pwd-wrap');
        try {
          const pwd = new URL(rel.download_url).searchParams.get('pwd');
          if (pwd && pwdWrap) {
            $('#dl-pwd').textContent = pwd;
            pwdWrap.hidden = false;
          } else if (pwdWrap) {
            pwdWrap.hidden = true;
          }
        } catch {
          if (pwdWrap) pwdWrap.hidden = true;
        }
      }

      if (Array.isArray(rel.notes)) {
        const block = $('#dl-notes-block');
        const list = $('#dl-notes');
        if (rel.notes.length > 0) {
          block.hidden = false;
          list.innerHTML = '';
          rel.notes.forEach((n) => {
            const li = document.createElement('li');
            li.textContent = n;
            list.appendChild(li);
          });
        } else {
          block.hidden = true;
        }
      }

      if (Array.isArray(rel.files) && rel.files.length > 0) {
        const list = $('#dl-hashes');
        list.innerHTML = '';
        rel.files.forEach((f) => {
          const li = document.createElement('li');
          li.innerHTML = '<span class="hash-name"></span><code class="hash-val"></code><button type="button" class="copy-btn">复制</button>';
          li.querySelector('.hash-name').textContent = f.name;
          const codeEl = li.querySelector('.hash-val');
          codeEl.title = f.sha256;
          codeEl.textContent = f.sha256;
          li.querySelector('.copy-btn').addEventListener('click', (e) => copyWithFeedback(e.currentTarget, f.sha256, '复制'));
          list.appendChild(li);
        });
      }
    })
    .catch(() => undefined);

  /* ================= 软件界面展示（单 iframe + 胶囊切换） ================= */

  const TOURS = [
    {
      label: '选择刷机包',
      src: '?step=package',
      title: '选择刷机包',
      text: '拖入 .zip 刷机包或已解压的文件夹，也支持小米官方线刷包目录。点“选择 .zip 刷机包”，体验读取包信息与解压。',
    },
    {
      label: '连接手机',
      src: '?preview=ready&step=device&devices=none&driver=missing',
      title: '连接手机与 USB 驱动',
      text: '自动识别 ADB / Fastboot 设备并核对机型；手机已插上但缺少 Android USB 驱动时，页面直接给出一键安装入口。',
    },
    {
      label: '开始刷入',
      src: '?preview=ready&step=plan',
      auto: 'flash',
      title: '开始刷入',
      text: '自动演示一次“保留数据更新”：预检通过后依次写入固件、启动链和系统分区，分区进度与日志实时更新。',
    },
    {
      label: '读取主板 ID',
      src: '?preview=ready&step=boardid',
      title: '读取主板 ID',
      text: '分步检查 ADB、授权和读取权限，遇到系统限制读不出来时直接告诉原因和解决办法。',
    },
    {
      label: 'Root 修补',
      src: '?preview=ready&step=roottool',
      title: 'Root 修补刷入',
      text: 'KernelSU 修补 init_boot，APatch 修补 boot，不选刷机包也能单独选择镜像修补刷入。',
    },
    {
      label: 'Super 扩容',
      src: '?preview=ready&step=expand',
      title: 'Super 扩容 / 恢复',
      text: 'Super 容量不足时扩大分区。扩容前备份 GPT 并校验，之后才修改分区；也可以用备份恢复官方分区表。',
    },
    {
      label: '官方线刷包',
      src: '?preview=official&step=package',
      title: '小米官方线刷包',
      text: '识别包含 flash_all.bat 的官方目录，逐条解析脚本语句执行，遇到无法识别的内容直接拒绝。',
    },
  ];

  const tabList = $('#tour-tabs');
  const frame = $('#app-frame');
  const wrap = $('#window-wrap');
  const win = $('#app-window');
  const loading = $('#window-loading');
  const titleEl = $('#tour-title');
  const textEl = $('#tour-text');
  const resetBtn = $('#tour-reset');

  let current = -1;
  let tourToken = 0;
  let spinTimer = 0;

  const tabs = TOURS.map((tour, i) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'category-tab';
    btn.setAttribute('role', 'tab');
    btn.setAttribute('aria-selected', 'false');
    btn.textContent = tour.label;
    btn.addEventListener('click', () => selectTour(i));
    btn.addEventListener('keydown', (e) => {
      if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
      e.preventDefault();
      const next = (i + (e.key === 'ArrowRight' ? 1 : -1) + TOURS.length) % TOURS.length;
      tabs[next].focus();
      selectTour(next);
    });
    tabList.appendChild(btn);
    return btn;
  });

  function selectTour(i, forceReload = false) {
    if (i === current && !forceReload) return;
    current = i;
    const tour = TOURS[i];
    const token = ++tourToken;

    tabs.forEach((t, idx) => {
      const active = idx === i;
      t.classList.toggle('is-active', active);
      t.setAttribute('aria-selected', String(active));
      t.tabIndex = active ? 0 : -1;
    });

    titleEl.textContent = tour.title;
    textEl.textContent = tour.text;

    clearTimeout(spinTimer);
    loading.classList.remove('on');
    spinTimer = setTimeout(() => {
      if (token === tourToken) loading.classList.add('on');
    }, 180);

    frame.onload = () => {
      clearTimeout(spinTimer);
      if (token === tourToken) loading.classList.remove('on');
      if (tour.auto === 'flash') void autoFlash(token);
    };

    const nextUrl = `app/index.html${tour.src}`;
    if (forceReload && frame.getAttribute('src') === nextUrl && frame.contentWindow) {
      frame.contentWindow.location.reload();
    } else {
      frame.src = nextUrl;
    }
  }

  resetBtn.addEventListener('click', () => {
    if (current >= 0) selectTour(current, true);
  });

  async function waitFor(token, sel, match = () => true, timeout = 6000) {
    const end = performance.now() + timeout;
    while (performance.now() < end) {
      if (token !== tourToken) return null;
      const doc = frame.contentDocument;
      const el = doc && $$(sel, doc).find(match);
      if (el) return el;
      await sleep(60);
    }
    return null;
  }

  const hasText = (t) => (el) => el.textContent.includes(t);

  async function autoFlash(token) {
    const choice = await waitFor(token, '.choice', hasText('保留数据更新'));
    if (!choice) return;
    await sleep(650);
    if (token !== tourToken) return;
    choice.click();
    const next = await waitFor(token, '.page-foot .btn.primary', (b) => !b.disabled);
    await sleep(600);
    if (!next || token !== tourToken) return;
    next.click();
    const start = await waitFor(token, '.page-foot .btn.primary', hasText('开始更新'));
    await sleep(800);
    if (!start || token !== tourToken) return;
    start.click();
  }

  // 大屏分栏时：窗口同时受右栏宽度和一屏高度限制；窄屏时只按宽度缩放
  const heroGrid = $('#hero-grid');
  const heroCopy = $('.hero-copy');
  const toolbar = $('.tour-toolbar');
  const tourFoot = $('#tour-foot');
  const splitMQ = window.matchMedia('(min-width: 1024px) and (min-height: 640px)');
  const NAV_H = 64;
  const FOOT_H = 70; // 说明文字固定按两行预留，切换页面时窗口大小不跳

  function fitWindow() {
    let scale;
    if (splitMQ.matches) {
      const gap = parseFloat(getComputedStyle(heroGrid).columnGap) || 48;
      const availW = heroGrid.clientWidth - heroCopy.getBoundingClientRect().width - gap - 2;
      const heroCs = getComputedStyle(heroGrid.closest('.hero'));
      const padY = parseFloat(heroCs.paddingTop) + parseFloat(heroCs.paddingBottom);
      const chrome = toolbar.offsetHeight + parseFloat(getComputedStyle(toolbar).marginBottom)
        + FOOT_H + parseFloat(getComputedStyle(tourFoot).marginTop);
      const availH = window.innerHeight - NAV_H - padY - chrome - 2;
      scale = Math.max(0.4, Math.min(1, availW / 980, availH / 660));
      heroGrid.style.setProperty('--demo-w', `${Math.floor(980 * scale) + 2}px`);
    } else {
      heroGrid.style.removeProperty('--demo-w');
      scale = Math.min(1, wrap.clientWidth / 980);
    }
    win.style.transform = scale === 1 ? '' : `scale(${scale})`;
    // 外框有上下各 1px 边框
    wrap.style.height = `${Math.round(660 * scale) + 2}px`;
  }

  const pillScroll = $('.pill-scroll');
  const markPills = () => {
    const more = pillScroll.scrollLeft + pillScroll.clientWidth < pillScroll.scrollWidth - 2;
    pillScroll.classList.toggle('fade-end', more);
  };
  pillScroll.addEventListener('scroll', markPills, { passive: true });

  new ResizeObserver(() => { fitWindow(); markPills(); }).observe(heroGrid);
  window.addEventListener('resize', fitWindow);
  fitWindow();
  markPills();
  selectTour(0);

  /* ================= 更新说明浮层：点外面或按 Esc 收起 ================= */

  const drawer = $('.release-drawer');
  if (drawer) {
    drawer.addEventListener('toggle', () => {
      drawer.classList.remove('drop-up');
      if (!drawer.open || !splitMQ.matches) return;
      const panel = $('.release-panel', drawer);
      if (panel.getBoundingClientRect().bottom > window.innerHeight - 12) drawer.classList.add('drop-up');
    });
    document.addEventListener('click', (e) => {
      if (drawer.open && splitMQ.matches && !drawer.contains(e.target)) drawer.open = false;
    });
    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && drawer.open) drawer.open = false;
    });
  }

  /* ================= 右侧页码：当前页高亮，点击跳到对应整页 ================= */

  const pages = $$('.snap-page');
  const dotsNav = $('#page-dots');
  const dots = pages.map((page) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'page-dot';
    btn.setAttribute('aria-label', page.dataset.page);
    btn.innerHTML = '<i></i><span></span>';
    btn.querySelector('span').textContent = page.dataset.page;
    btn.addEventListener('click', () => page.scrollIntoView({ behavior: 'smooth' }));
    dotsNav.appendChild(btn);
    return btn;
  });
  const markPage = () => {
    const y = window.scrollY + window.innerHeight * 0.45;
    let idx = 0;
    pages.forEach((page, i) => { if (page.getBoundingClientRect().top + window.scrollY <= y) idx = i; });
    dots.forEach((d, i) => d.classList.toggle('on', i === idx));
  };
  window.addEventListener('scroll', markPage, { passive: true });
  window.addEventListener('resize', markPage);
  markPage();
})();
