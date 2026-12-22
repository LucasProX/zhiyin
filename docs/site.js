(() => {
  'use strict';
  const $ = (sel) => document.querySelector(sel);
  const $$ = (sel) => [...document.querySelectorAll(sel)];
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const words = $$('[data-en]').map(el => [el, el.textContent]);
  let english = false;
  const t = (zh, en) => english ? en : zh;
  const nav = $('#navlinks'), menu = $('#menu');
  const contributors = $('#contributors');
  function expand(open) {
    menu.setAttribute('aria-expanded', String(open));
    nav.classList.toggle('open', open);
  }
  menu.onclick = () => expand(!nav.classList.contains('open'));
  document.addEventListener('click', event => {
    if (!menu.contains(event.target)) expand(false);
    if (contributors?.open && !contributors.contains(event.target)) contributors.open = false;
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && contributors?.open) {
      contributors.open = false;
      contributors.querySelector('summary').focus();
    }
    if (event.key === 'Escape' && nav.classList.contains('open')) {
      expand(false);
      menu.focus();
    }
  });

  // The searchable catalog is a static snapshot of the published build.
  const dialog = $('#catalog'), search = $('#search-input'), list = $('#results');
  const display = Intl.DisplayNames && new Intl.DisplayNames('en', {type: 'language'});
  const normalize = value => value.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').trim();
  function languageName(entry) {
    try { return display?.of(entry.code) || entry.native; }
    catch { return entry.native; }
  }
  const catalog = ZHIYIN_LANGUAGES.map(item => {
    const en = languageName(item);
    return {...item, en, key: normalize([item.name, item.native, item.code, en].join(' '))};
  });
  let filter = 'output';
  function fillList() {
    const query = normalize(search.value);
    const items = catalog.filter(item => item[filter] && item.key.includes(query));
    $('#count').textContent = t(items.length + ' 种', String(items.length));
    const rows = items.map(item => {
      const row = document.createElement('li');
      const label = document.createElement('div');
      const name = document.createElement('b');
      name.textContent = t(item.name, item.en);
      const local = document.createElement('small');
      local.textContent = item.native + ' · ' + item.code.toUpperCase();
      label.append(name, local);
      const kind = document.createElement('em');
      if (item.personal) {
        kind.textContent = t('支持本人音色', 'Personal voice');
        kind.className = 'yes';
      } else if (!item.output) {
        kind.textContent = t('仅输入', 'Input only');
      } else if (item.system) {
        kind.textContent = t('Windows 语音', 'Windows voice');
      } else {
        kind.textContent = t('默认音色', 'Default voice');
      }
      row.append(label, kind);
      return row;
    });
    if (!rows.length) {
      const row = document.createElement('li');
      row.textContent = t('这一类里没有匹配的语言，试试其他分类或名称。', 'No matches here. Try another tab or language name.');
      rows.push(row);
    }
    list.replaceChildren(...rows);
    list.scrollTop = 0;
  }
  $('#open-list').onclick = () => {
    search.value = '';
    fillList();
    dialog.showModal();
    if (!matchMedia('(pointer: coarse)').matches) search.focus({preventScroll:true});
  };
  $('#close-list').onclick = () => dialog.close();
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return;
    const box = dialog.getBoundingClientRect();
    if (event.clientX < box.left || event.clientX > box.right ||
        event.clientY < box.top || event.clientY > box.bottom) dialog.close();
  });
  search.oninput = fillList;
  for (const tab of $$('.filters button')) {
    tab.onclick = () => {
      filter = tab.dataset.filter;
      for (const el of $$('.filters button')) el.setAttribute('aria-pressed', String(el === tab));
      fillList();
    };
  }

  const demo = $('#demo'), language = $('#language'), live = $('#demo-live');
  const message = $('#audio-problem'), translation = $('#translation');
  let audio, source, sequence = 0, playing = false, progress = 0, level = 0;
  const samples = new Map();
  function syncTarget() {
    translation.lang = language.value;
    translation.textContent = language.value === 'en' ? 'Watch your left!' : '¡Cuidado a la izquierda!';
    $('#target').textContent = language.selectedOptions[0].textContent;
  }
  function syncButton() {
    demo.setAttribute('aria-pressed', String(playing));
    demo.querySelector('use').setAttribute('href', playing ? '#stop' : '#play');
    demo.querySelector('span').textContent = playing ? t('停止试听', 'Stop demo') : t('试听翻译效果', 'Hear a demo');
    if (!message.hidden) message.textContent = t('试听加载失败，请检查网络后重试。', 'Could not load the demo. Check your connection and retry.');
  }
  function stop() {
    ++sequence;
    if (source) {
      source.onended = null;
      source.stop();
      source.disconnect();
      source = null;
    }
    playing = false;
    progress = level = 0;
    for (const bubble of $$('.bubble')) bubble.classList.remove('active');
    live.textContent = '';
    syncButton();
  }
  async function sample(id) {
    if (!samples.has(id)) {
      const response = await fetch('./audio/' + id + '.wav');
      if (!response.ok) throw new Error('Demo unavailable');
      const decoded = await audio.decodeAudioData(await response.arrayBuffer());
      samples.set(id, decoded);
    }
    return samples.get(id);
  }
  // Schedule both clips from one user gesture. No live microphone or external service.
  demo.onclick = async () => {
    if (playing) { stop(); return; }
    const current = ++sequence;
    playing = true;
    message.hidden = true;
    syncButton();
    try {
      audio ??= new (window.AudioContext || window.webkitAudioContext)();
      await audio.resume();
      if (current !== sequence) return;
      const [a, b] = await Promise.all([sample('zh'), sample(language.value)]);
      if (current !== sequence) return;
      const split = a.length + Math.round(audio.sampleRate * .26);
      const sound = audio.createBuffer(1, split + b.length, audio.sampleRate);
      sound.copyToChannel(a.getChannelData(0), 0);
      sound.copyToChannel(b.getChannelData(0), 0, split);
      source = audio.createBufferSource();
      source.buffer = sound;
      source.connect(audio.destination);
      const start = audio.currentTime;
      const data = sound.getChannelData(0);
      source.onended = () => { if (current === sequence) stop(); };
      source.start(start);
      let phase = -1;
      function timecode() {
        if (current !== sequence) return;
        const index = Math.floor((audio.currentTime - start) * audio.sampleRate);
        progress = Math.min(1, index / sound.length);
        const next = index < a.length ? 0 : index < split ? 1 : 2;
        if (next !== phase) {
          phase = next;
          $('.from').classList.toggle('active', phase === 0);
          $('.to').classList.toggle('active', phase === 2);
          live.textContent = [t('中文示例，小心左边！', 'Chinese demo, 小心左边！'), '', translation.textContent][phase];
        }
        let energy = 0;
        for (let i = index; i < Math.min(index + 960, data.length); i += 4) energy += data[i] * data[i];
        level = level * .52 + .48 * Math.min(1, Math.sqrt(energy / 240) * 10);
        requestAnimationFrame(timecode);
      }
      timecode();
    } catch {
      if (current !== sequence) return;
      message.hidden = false;
      stop();
    }
  };
  language.onchange = () => { stop(); syncTarget(); };
  window.addEventListener('pagehide', stop);
  function setLocale(en) {
    english = en;
    document.documentElement.lang = en ? 'en' : 'zh-CN';
    document.title = t('知音 zhiyin · 各说各的话，听懂彼此。', 'zhiyin · Speak your language. Play together.');
    for (const [el, zh] of words) el.textContent = t(zh, el.dataset.en);
    $('#locale span').textContent = t('EN', '中文');
    for (const [sel, zh, label] of [
      ['#locale', 'Switch to English', '切换到中文'], ['#menu', '菜单', 'Menu'],
      ['#navlinks', '站点导航', 'Navigation'], ['#scene', '游戏语音翻译演示', 'Voice chat demo'],
      ['#language', '选择试听语言', 'Demo language'], ['.up', '返回顶部', 'Back to top'],
      ['#close-list', '关闭', 'Close'], ['#search-input', '搜索语言', 'Search languages']
    ]) $(sel).setAttribute('aria-label', t(zh, label));
    search.placeholder = t('输入中文名、当地名称或语言代码', 'Search by language name or code');
    syncTarget();
    syncButton();
    if (dialog.open) fillList();
  }
  $('#locale').onclick = () => {
    setLocale(!english);
    try { localStorage.setItem('zhiyin-locale', document.documentElement.lang); } catch {}
  };
  try { english = localStorage.getItem('zhiyin-locale') === 'en'; } catch {}
  setLocale(english);

  if ('IntersectionObserver' in window && !reduced.matches) {
    const reveal = new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        entry.target.classList.remove('waiting');
        reveal.unobserve(entry.target);
      }
    }, {rootMargin:'0px 0px 40px'});
    for (const el of $$('.reveal')) {
      if (el.getBoundingClientRect().top > innerHeight) el.classList.add('waiting');
      reveal.observe(el);
    }
  }

  // Ink strokes stretch into a ribbon, carrying a pulse from one player to the other.
  const canvas = $('#signal'), ctx = canvas.getContext('2d');
  let w, h, visible = false, frame = 0, hover = -1000;
  const tau = Math.PI * 2;
  const bell = x => Math.exp(-x*x);
  function drawSignal(now) {
    const time = reduced.matches ? 1 : now * .001;
    const mid = w / 2, cy = h / 2;
    const radius = Math.min(30, Math.max(14, w * .043), h * .25);
    const pulse = playing && !reduced.matches ? progress * w * .923 : -2000;
    const unit = Math.min(1, w / 510);
    ctx.clearRect(0, 0, w + 1, h + 1);
    ctx.lineCap = 'round';
    ctx.fillStyle = '#cb5835';
    ctx.strokeStyle = '#ca502c';
    const gap = radius * 1.5;
    for (let side of [-1, 1]) {
      const run = mid - gap - (side === 1 ? w * .077 : 0);
      const x0 = side === 1 ? mid + gap : 0;
      const strands = unit < .7 ? 6 : 11;
      const dx = Math.max(1, run / 215);
      for (let line = 0; line < strands; line++) {
        const k = (line / (strands - 1) - .5) * 2;
        ctx.lineWidth = (.74 + unit * .54) * (line === 0 || line === strands-1 ? 1.12 : 1);
        ctx.globalAlpha = .57 + .36 * Math.abs(k);
        ctx.beginPath();
        for (let i = 0; i <= run + dx/2; i += dx) {
          const u = i / run;
          const x = x0 + i;
          const a = side === -1 ? u : 1-u;
          const envelope = .13 * bell((a-.19)/.14) + .89 * bell((a-.46)/.158) +
            .53 * bell((a-.77)/.125) + .04;
          const motion = time * 1.8;
          const wave = Math.sin(u*14 + k*1.25 - motion + side) * .77 +
            Math.sin(u*23 - k*.58 + time*1.21) * .23;
          const boost = bell((x-pulse)/(w*.115)) * (1.0 + level*1.6) + .65 * bell((x-hover)/(w*.095));
          const amp = h * Math.min(.36, .22 + boost*.085) * envelope;
          const y = cy + amp * (wave + k*.36) + 2 * unit * Math.sin(tau*u+time+side);
          ctx.lineTo(x, y);
        }
        ctx.stroke();
      }
      ctx.globalAlpha = .86;
      const space = Math.max(4, unit * 6.5);
      for(let i = space; i < run-space/2; i += space) {
        const x = x0 + i;
        const peak = bell((x-pulse)/(w*.085));
        const r = Math.max(.75, unit*1.07) + peak*1.65;
        ctx.beginPath();
        ctx.arc(x, cy + Math.sin(x/24 - time) * 1.5, r, 0, tau);
        ctx.fill();
      }
    }
    ctx.globalAlpha = 1;
    ctx.save();
    ctx.translate(mid, cy);
    const breathe = reduced.matches ? 1 : 1 + .02*Math.sin(time*2) + level*.11;
    ctx.scale(breathe, breathe);
    function circle(r) { ctx.beginPath(); ctx.arc(0,0,r,0,tau); }
    ctx.save();
    ctx.rotate(time * .19);
    ctx.setLineDash([1.8, 4]);
    ctx.lineWidth = .95;
    ctx.globalAlpha = .68;
    circle(radius * 1.31);
    ctx.stroke();
    ctx.restore();
    circle(radius);
    ctx.fill();
    ctx.strokeStyle = '#fffaf0';
    ctx.lineWidth = Math.max(1.15, radius*.057);
    const g = radius * .63;
    ctx.rotate(-.22);
    circle(g);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(-g,0);
    ctx.lineTo(g,0);
    for(let j=0; j<2; j++) {
      const rot = j * Math.PI / 2 + time*.39 + (reduced.matches ? 0 : progress * 2.1);
      ctx.moveTo(0,-g);
      ctx.bezierCurveTo(g*1.31*Math.sin(rot),-g*.72,g*1.31*Math.sin(rot),g*.72,0,g);
      ctx.bezierCurveTo(-g*1.31*Math.sin(rot),g*.72,-g*1.31*Math.sin(rot),-g*.72,0,-g);
    }
    ctx.stroke();
    ctx.restore();
    if (pulse > 0 && Math.abs(mid - pulse) > gap) {
      ctx.beginPath();
      ctx.arc(pulse,cy,Math.max(3,unit*5),0,tau);
      ctx.fill();
    }
  }
  function loop(now) {
    drawSignal(now);
    frame = requestAnimationFrame(loop);
  }
  function refresh() {
    cancelAnimationFrame(frame);
    frame = 0;
    if (!visible || document.hidden) return;
    if (reduced.matches) drawSignal(0);
    else frame = requestAnimationFrame(loop);
  }
  function resize() {
    const rect = canvas.getBoundingClientRect();
    const dpr = Math.min(2, Math.max(1.5, devicePixelRatio || 1));
    w = rect.width;
    h = rect.height;
    canvas.width = Math.ceil(w*dpr);
    canvas.height = Math.ceil(h*dpr);
    ctx.setTransform(dpr,0,0,dpr,0,0);
    refresh();
  }
  $('#scene').onpointermove = event => {
    if (reduced.matches || event.pointerType === 'touch') return;
    const rect = canvas.getBoundingClientRect();
    hover = event.clientY > rect.top && event.clientY < rect.bottom ? event.clientX - rect.left : -1000;
  };
  $('#scene').onpointerleave = () => { hover = -1000; };
  new ResizeObserver(resize).observe(canvas);
  new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; refresh(); }).observe(canvas);
  document.addEventListener('visibilitychange', refresh);
  reduced.addEventListener('change', refresh);
  resize();
})();
