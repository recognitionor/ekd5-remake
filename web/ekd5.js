// ekd5 웹 글루: WASM 엔진 구동, 입력, 파일 받기, 소리.
(async () => {
  const DATA = "data/";
  const BUILD_VER = "dev";
  const VER_Q = BUILD_VER === "dev" ? "" : "?v=" + BUILD_VER;
  const TICK_MS = 1000 / 30;
  const KEY = { DECIDE: 0x20, CANCEL: 0x40, UP: 0x1000, RIGHT: 0x2000, DOWN: 0x4000, LEFT: 0x8000 };
  const KEYMAP = {
    ArrowUp: KEY.UP, ArrowDown: KEY.DOWN, ArrowLeft: KEY.LEFT, ArrowRight: KEY.RIGHT,
    Enter: KEY.DECIDE, Space: KEY.DECIDE, KeyZ: KEY.DECIDE, Escape: KEY.CANCEL, KeyX: KEY.CANCEL, Backspace: KEY.CANCEL,
  };
  const status = document.getElementById("status");
  const canvas = document.getElementById("screen");
  const ctx = canvas.getContext("2d");
  // 선명하게: 640×480 원본을 화면 실제 화소 이상이 되도록 정수배 (가장 가까운 화소) 로 키운 뒤, 브라우저가 부드럽게 줄임 (sharp bilinear).
  // 정수배가 아닌 배율을 화소 그대로 늘리면 획 굵기가 들쭉날쭉해 글자가 뭉개져 보임
  const base = document.createElement("canvas"); base.width = 640; base.height = 480;
  const bctx = base.getContext("2d");
  const img = bctx.createImageData(640, 480);
  let scaleK = 0;
  // 선명한 글자: 엔진이 가려지지 않은 글자를 비트맵에서 지우고 (x, y, 칸 폭, 색, 그림자, 글자) 목록으로 넘김 → 실제 화소 크기로 글꼴을 그림.
  // 칸 (한글 16×14, 반각 8×16) 가운데에 맞추고, 넓으면 가로로 줄임. 그림자는 원작처럼 오른쪽 아래 1화소
  const FONT_FAM = '"Apple SD Gothic Neo","Noto Sans KR","Noto Sans CJK KR","Malgun Gothic","Nanum Gothic",sans-serif';
  const widthCache = new Map();
  // 큰 글자 (전투 이름·작전개시·턴 표시·일기토 이름 등): 원작은 굴림체 굵게를 0/1 모양으로 찍어 확대하면 계단이 짐 → 실제 화소 크기로 층마다 그림.
  // 배치는 textMask 와 같게 (반각 h/2, 전각 h 칸 가운데, 넓으면 가로로 줄임)
  function drawBig() {
    if (!w.big_len) return;
    const n = w.big_len();
    if (!n) return;
    const p = w.big_ptr();
    const lines = dec.decode(mem().slice(p, p + n)).split("\n");
    const k = canvas.width / 640;
    ctx.save();
    ctx.textBaseline = "middle"; ctx.textAlign = "center";
    for (const ln of lines) {
      if (!ln) continue;
      const [xs, ys, ws, hs, sz, ls, text] = ln.split("\t");
      const rawW = +ws, mh = +hs, mw = Math.min(rawW, 536);
      const x = rawW > 536 ? (320 - mw / 2) : +xs, y = +ys;
      const h = Math.min(+sz || mh, Math.round(mh * mw / Math.max(1, rawW)));
      const chars = [...text];
      const cells = chars.map((ch) => (ch.charCodeAt(0) < 0x80 ? h / 2 : h));
      const total = cells.reduce((a, b) => a + b, 0) || 1;
      const fx = mw / total;
      ctx.font = `800 ${Math.round(h * k * 0.94)}px ${FONT_FAM}`;
      const layers = ls.split(";").map((t) => t.split(",").map(Number));
      for (const [off, r, g, bl] of layers) {
        ctx.fillStyle = `rgb(${r},${g},${bl})`;
        let cx = x + off;
        chars.forEach((ch, i) => {
          const cw = cells[i] * fx;
          if (ch !== " ") {
            const m = ctx.measureText(ch).width, lim = cw * k * 0.98;
            const sx = m > lim ? lim / m : 1;
            ctx.setTransform(sx, 0, 0, 1, (cx + cw / 2) * k, (y + off + mh / 2 + h * 0.04) * k);
            ctx.fillText(ch, 0, 0);
          }
          cx += cw;
        });
      }
      ctx.setTransform(1, 0, 0, 1, 0, 0);
    }
    ctx.restore();
  }
  function drawText() {
    if (!w.text_len) return;
    const n = w.text_len();
    if (!n) return;
    const p = w.text_ptr();
    const b = mem().subarray(p, p + n);
    const dv = new DataView(b.buffer, b.byteOffset, n);
    const k = canvas.width / 640;
    const size = Math.round(14.5 * k);
    ctx.save();
    ctx.font = `600 ${size}px ${FONT_FAM}`;
    ctx.textBaseline = "middle"; ctx.textAlign = "center";
    for (let o = 0; o + 16 <= n; o += 16) {
      const x = dv.getInt16(o, true), y = dv.getInt16(o + 2, true), cw = b[o + 4];
      const ch = String.fromCodePoint(dv.getUint32(o + 12, true));
      let m = widthCache.get(ch + size);
      if (m === undefined) { m = ctx.measureText(ch).width; widthCache.set(ch + size, m); }
      const cellW = cw * k, lim = cellW * 0.94, cx = (x + cw / 2) * k, cy = (y + 7.5) * k;
      const sx = m > lim ? lim / m : 1;
      const put = (dx, dy, col) => {
        ctx.fillStyle = col;
        if (sx < 1) { ctx.setTransform(sx, 0, 0, 1, cx + dx, cy + dy); ctx.fillText(ch, 0, 0); ctx.setTransform(1, 0, 0, 1, 0, 0); }
        else ctx.fillText(ch, cx + dx, cy + dy);
      };
      const mode = b[o + 8];
      if (mode === 1) {
        const d = Math.max(1, k * 0.65);
        put(d, d, `rgb(${b[o + 9]},${b[o + 10]},${b[o + 11]})`);
      } else if (mode === 2) {
        const d = Math.max(1, Math.round(k * 0.85));
        const ecol = `rgb(${b[o + 9]},${b[o + 10]},${b[o + 11]})`;
        for (const [ox, oy] of [[-d, 0], [d, 0], [0, -d], [0, d], [-d, -d], [d, -d], [-d, d], [d, d]]) put(ox, oy, ecol);
      }
      put(0, 0, `rgb(${b[o + 5]},${b[o + 6]},${b[o + 7]})`);
    }
    ctx.restore();
    if (widthCache.size > 4000) widthCache.clear();
  }
  function fitCanvas() {
    const r = canvas.getBoundingClientRect();
    const need = Math.max(r.width, r.height) * (window.devicePixelRatio || 1) / 640;
    const k = Math.max(1, Math.min(4, Math.ceil(need - 0.05)));
    if (k !== scaleK) { scaleK = k; canvas.width = 640 * k; canvas.height = 480 * k; }
  }
  const setStatus = (t) => { status.textContent = t; };

  const { instance } = await WebAssembly.instantiateStreaming(fetch("ekd5_web.wasm" + VER_Q), {});
  const w = instance.exports;
  // 난수 씨앗 (원작은 전투마다 시각으로 정함)
  w.seed(((Date.now() ^ (Math.random() * 0x7fffffff)) >>> 0) || 1);
  const mem = () => new Uint8Array(w.memory.buffer);
  const enc = new TextEncoder(), dec = new TextDecoder();
  function putBytes(bytes) { const p = w.alloc(bytes.length); mem().set(bytes, p); return p; }
  function withStr(s, f) { const b = enc.encode(s); const p = putBytes(b); const r = f(p, b.length); w.dealloc(p, b.length); return r; }
  function readOut(ptr) { const n = w.out_len(); return n ? dec.decode(mem().slice(ptr, ptr + n)) : ""; }

  // ---------- 파일 ----------
  const inflight = new Set();
  let loading = 0;
  // 큰 글자 (일기토 이름·VS·승부): 원작은 굴림체 굵게 (CreateFont 높이 h, 반각 폭 h/2) → 캔버스로 그려 0/1 모양으로 줌
  async function textMask(h, text) {
    const fam = '"GulimChe","굴림체","Gulim","굴림","Nanum Gothic Coding","D2Coding",monospace';
    try { await document.fonts.load(`bold ${h}px "Nanum Gothic Coding"`, text); } catch (_) {}
    const half = (ch) => ch.charCodeAt(0) < 0x80;
    const w = [...text].reduce((a, ch) => a + (half(ch) ? h / 2 : h), 0) | 0;
    const cv = document.createElement("canvas"); cv.width = Math.max(1, w); cv.height = h;
    const c = cv.getContext("2d");
    c.fillStyle = "#fff"; c.textBaseline = "middle"; c.font = `bold ${h}px ${fam}`;
    let x = 0;
    for (const ch of text) {
      const cw = half(ch) ? h / 2 : h;
      c.save(); c.translate(x + cw / 2, h / 2);
      const m = c.measureText(ch).width; if (m > cw) c.scale(cw / m, 1);
      c.textAlign = "center"; c.fillText(ch, 0, h * 0.04); c.restore();
      x += cw;
    }
    const d = c.getImageData(0, 0, cv.width, h).data;
    const out = new Uint8Array(4 + cv.width * h);
    out[0] = cv.width & 255; out[1] = cv.width >> 8; out[2] = h & 255; out[3] = h >> 8;
    for (let i = 0; i < cv.width * h; i++) out[4 + i] = d[i * 4 + 3] > 110 ? 1 : 0;
    return out;
  }
  async function fetchFile(name) {
    if (inflight.has(name)) return;
    inflight.add(name); loading++;
    // 엔진이 파일 이름을 대문자로 바꿔 요청하므로 "@TXT/" 로 옴 (예전에는 이 검사에 걸리지 않아 서버에 404 요청 → 비트맵 글꼴로 대신 그렸음)
    if (/^@txt\//i.test(name)) {
      try {
        const [, h, ...rest] = name.split("/");
        const b = await textMask(parseInt(h, 10), rest.join("/"));
        const p = putBytes(b);
        withStr(name, (np, nl) => w.provide(np, nl, p, b.length));
      } catch (e) { withStr(name, (np, nl) => w.missing(np, nl)); }
      finally { inflight.delete(name); loading--; }
      return;
    }
    try {
      const r = await fetch(DATA + name + VER_Q);
      if (!r.ok) throw new Error(r.status);
      const b = new Uint8Array(await r.arrayBuffer());
      const p = putBytes(b);
      withStr(name, (np, nl) => w.provide(np, nl, p, b.length));
    } catch (e) {
      withStr(name, (np, nl) => w.missing(np, nl));
    } finally {
      inflight.delete(name); loading--;
    }
  }

  // ---------- 소리 ----------
  // 효과음은 Web Audio: 파일마다 한 번만 받아 풀어 두고 바로 재생 (매번 new Audio 로 받으면 늦고 버벅임)
  let audioOk = false, actx = null;
  const sfx = new Map();
  function sfxBuffer(name) {
    let p = sfx.get(name);
    if (!p) {
      p = fetch(DATA + name).then((r) => { if (!r.ok) throw new Error(r.status); return r.arrayBuffer(); })
        .then((b) => new Promise((ok, no) => actx.decodeAudioData(b, ok, no)));
      p.catch(() => sfx.delete(name));
      sfx.set(name, p);
    }
    return p;
  }
  function sfxPlay(name, vol, loop) {
    const h = { src: null, stopped: false, stop() { this.stopped = true; if (this.src) try { this.src.stop(); } catch (_) {} } };
    sfxBuffer(name).then((buf) => {
      if (h.stopped) return;
      const g = actx.createGain(); g.gain.value = vol; g.connect(actx.destination);
      const s = actx.createBufferSource(); s.buffer = buf; s.loop = !!loop; s.connect(g); s.start();
      h.src = s;
    }).catch(() => {});
    return h;
  }
  // 소리 설정 (기억): 배경음악·효과음 켜고 끄기, 음량, 다른 앱 소리와 같이 듣기
  let bgmOn = true, sfxOn = true, mixOn = true, vol = 0.5;
  try {
    bgmOn = localStorage.getItem("ekd5-bgm") !== "0"; sfxOn = localStorage.getItem("ekd5-sfx") !== "0";
    mixOn = localStorage.getItem("ekd5-mix") !== "0";
    const v = parseFloat(localStorage.getItem("ekd5-vol")); if (v > 0 && v <= 1) vol = v;
  } catch (_) {}
  // 기본 음량: 예전 (음악 0.8 · 효과음 0.7, 아이폰은 음악 음량 조절이 안 돼 1.0) 보다 작게. 전체 음량 × 종류별 기준
  const BGM_BASE = 0.6, SFX_BASE = 1.0;
  function playWav(name, v = 1) {
    if (!audioOk || !actx || !sfxOn) return;
    sfxPlay(name, v * vol * SFX_BASE, false);
  }
  // 반복 효과음 (원작 op23 방식 0) 과 배경음악 (원작 CD 트랙 → data/BGMnn.m4a, 반복)
  // 배경음악도 Web Audio 로 (예전 <audio> 는 아이폰에서 음량이 안 바뀌고, 안드로이드에서 유튜브 등 다른 앱 소리를 멈추게 함)
  let loopFx = null, loopWant = null, bgmTrack = -1, bgmWant = -1;
  let bgmNode = null, bgmGain = null, bgmStartAt = 0, bgmOffset = 0;
  const bgmBufs = new Map();
  function setLoop(name) {
    loopWant = name || null;
    if (loopFx) { loopFx.stop(); loopFx = null; }
    if (name && audioOk && actx && sfxOn) loopFx = sfxPlay(name, 0.6 * vol * SFX_BASE, true);
  }
  function bgmBuffer(n) {
    let p = bgmBufs.get(n);
    if (!p) {
      p = fetch(DATA + "BGM" + String(n).padStart(2, "0") + ".m4a").then((r) => { if (!r.ok) throw new Error(r.status); return r.arrayBuffer(); })
        .then((b) => new Promise((ok, no) => actx.decodeAudioData(b, ok, no)));
      p.catch(() => bgmBufs.delete(n));
      bgmBufs.set(n, p);
      // 풀어 둔 음악은 메모리를 많이 써서 최근 두 곡만 둠
      while (bgmBufs.size > 2) bgmBufs.delete(bgmBufs.keys().next().value);
    }
    return p;
  }
  // 지금 곡 멈춤 (keep: 이어서 틀 자리 기억)
  function bgmStop(keep) {
    if (!bgmNode) return;
    if (keep && actx) bgmOffset = Math.max(0, actx.currentTime - bgmStartAt);
    try { bgmNode.stop(); } catch (_) {}
    try { bgmGain.disconnect(); } catch (_) {}
    bgmNode = null; bgmGain = null;
  }
  function bgmStart(retry = 0) {
    if (!audioOk || !bgmOn || !actx || bgmTrack < 0 || bgmNode) return;
    const n = bgmTrack;
    bgmBuffer(n).then((buf) => {
      if (n !== bgmTrack || bgmNode || !actx || !bgmOn) return;
      const g = actx.createGain(); g.gain.value = vol * BGM_BASE; g.connect(actx.destination);
      const s = actx.createBufferSource(); s.buffer = buf; s.loop = true; s.connect(g);
      const off = buf.duration > 0 ? bgmOffset % buf.duration : 0;
      s.start(0, off);
      bgmStartAt = actx.currentTime - off; bgmNode = s; bgmGain = g;
    }).catch(() => { if (retry < 2 && n === bgmTrack) setTimeout(() => bgmStart(retry + 1), 800); });
  }
  function setMusic(n) {
    bgmWant = n;
    if (!audioOk || !bgmOn) { bgmStop(false); bgmTrack = -1; return; }
    if (n !== bgmTrack) { bgmStop(false); bgmOffset = 0; bgmTrack = n; }
    if (n >= 0) bgmStart();
  }
  function applyVolume() {
    if (bgmGain) bgmGain.gain.value = vol * BGM_BASE;
    setLoop(loopWant);
  }
  // 아이폰 소리 방식 (배경음악 켜고 끄기와 따로):
  //  - 같이 듣기 켬 (기본) = ambient: 유튜브 등 다른 앱 소리와 같이 남. 대신 무음 스위치를 켜 두면 게임 소리도 꺼짐 (iOS 규칙)
  //  - 같이 듣기 끔 = playback: 무음 스위치와 상관없이 남. 대신 다른 앱 소리는 멈춤
  // (예전에는 배경음악을 끄면 ambient 로 바뀌어, 무음 스위치가 켜진 아이폰에서는 효과음까지 전부 안 났음)
  function setSession() { try { if (navigator.audioSession) navigator.audioSession.type = mixOn ? "ambient" : "playback"; } catch (_) {} }
  setSession();
  // 아이폰은 AudioContext 도 터치 안에서 만들거나 다시 깨워야 소리가 남
  // 아이폰은 앱 전환·화면 잠금·전화 뒤 AudioContext 가 멈춘 채(interrupted, 또는 running 인데 소리 없음) 남는 일이 있음
  // → 화면에 다시 돌아온 뒤 첫 터치 때 새로 만듦 (풀어 둔 소리 버퍼는 그대로 씀)
  let ctxStale = false;
  // 화면을 끄거나 다른 앱으로 가면 음악·동영상을 멈추고, 돌아오면 이어서
  const onHide = () => {
    ctxStale = true;
    bgmStop(true);
    if (actx && actx.state === "running") actx.suspend().catch(() => {});
    const mv = document.getElementById("movie");
    if (mv && !mv.paused) mv.pause();
  };
  const onShow = () => {
    if (actx && actx.state !== "closed") actx.resume().then(() => bgmStart()).catch(() => {});
    const mv = document.getElementById("movie");
    if (mv && mv.classList.contains("on") && mv.paused) mv.play().catch(() => {});
  };
  document.addEventListener("visibilitychange", () => { if (document.hidden) onHide(); else onShow(); });
  addEventListener("pagehide", onHide);
  addEventListener("pageshow", () => { if (!document.hidden) onShow(); });
  function newCtx() {
    const old = actx;
    bgmStop(true);
    try { actx = new (window.AudioContext || window.webkitAudioContext)(); } catch (_) { actx = null; }
    if (old) try { old.close().catch(() => {}); } catch (_) {}
    if (actx && actx.state !== "running") actx.resume().catch(() => {});
    if (loopWant) setLoop(loopWant);
    bgmStart();
  }
  const unlockAudio = () => {
    if (!actx || ctxStale || actx.state === "closed" || actx.state === "interrupted") { ctxStale = false; newCtx(); }
    else if (actx.state !== "running") actx.resume().then(() => { if (actx.state !== "running") newCtx(); }).catch(newCtx);
    if (!audioOk) { audioOk = true; if (bgmWant >= 0) setMusic(bgmWant); }
  };

  // ---------- 입력 ----------
  let held = 0, mouse = null, click = 0, pulse = 0, pulseTicks = 0, started = true;
  addEventListener("keydown", (e) => { const b = KEYMAP[e.code]; if (b) { held |= b; e.preventDefault(); } unlockAudio(); started = true; });
  addEventListener("keyup", (e) => { const b = KEYMAP[e.code]; if (b) held &= ~b; });
  function toGame(e) {
    const r = canvas.getBoundingClientRect();
    const cx = (v) => Math.min(639, Math.max(0, Math.floor(v)));
    const cy = (v) => Math.min(479, Math.max(0, Math.floor(v)));
    // 앱을 돌려 그렸으면 (세로 폰에서 가로 고정 등) 좌표도 돌림
    if (document.body.classList.contains("rotcw"))
      return [cx((e.clientY - r.top) * 640 / r.height), cy((r.right - e.clientX) * 480 / r.width)];
    if (document.body.classList.contains("rotccw"))
      return [cx((r.bottom - e.clientY) * 640 / r.height), cy((e.clientX - r.left) * 480 / r.width)];
    return [cx((e.clientX - r.left) * 640 / r.width), cy((e.clientY - r.top) * 480 / r.height)];
  }
  // 누르고 있는 동안 결정 키를 계속 누른 것으로 보냄 (전장 끌어서 스크롤)
  let ptrDown = 0;
  // 정보 보기 (원작 오른쪽 클릭): 오른쪽 단추 또는 길게 누르기 (0.45초, 거의 안 움직이면)
  let alt = 0, hover = 0, longT = null, longAt = null;
  const stopLong = () => { if (longT) { clearTimeout(longT); longT = null; } };
  canvas.addEventListener("pointermove", (e) => {
    mouse = toGame(e);
    if (e.pointerType === "mouse") hover = 1;
    if (longT && longAt && Math.abs(mouse[0] - longAt[0]) + Math.abs(mouse[1] - longAt[1]) > 12) stopLong();
  });
  // 터치 기기에서 링크로 들어왔으면 첫 터치 때 자동 전체 화면 (브라우저는 사용자 동작이 있어야 허락)
  const standalone = matchMedia("(display-mode: fullscreen), (display-mode: standalone)").matches || navigator.standalone;
  // 홈 화면 앱으로 실행했으면 전체화면 버튼 필요 없음 (전체 화면 API 의 fullscreen 과 구별하려고 시작 때 한 번만 판정)
  if (standalone) document.getElementById("full").style.display = "none";
  let autoFull = !standalone && matchMedia("(pointer: coarse)").matches && !!document.documentElement.requestFullscreen;
  function tryAutoFull() {
    if (!autoFull || document.fullscreenElement || (window.ekd5Install && window.ekd5Install.isOpen)) return;
    document.documentElement.requestFullscreen({ navigationUI: "hide" })
      .then(() => { autoFull = false; screen.orientation && screen.orientation.lock && screen.orientation.lock("landscape").catch(() => {}); })
      .catch(() => {});
  }
  // 터치는 손을 뗄 때(pointerup)에야 '사용자 동작'으로 인정됨
  canvas.addEventListener("pointerup", tryAutoFull);
  addEventListener("touchend", () => { if (audioOk) unlockAudio(); }, { capture: true });
  addEventListener("touchend", tryAutoFull, { capture: true });
  addEventListener("click", tryAutoFull, { capture: true });
  canvas.addEventListener("pointerdown", (e) => {
    e.preventDefault(); unlockAudio(); started = true;
    mouse = toGame(e);
    try { canvas.setPointerCapture(e.pointerId); } catch (_) {}
    hover = e.pointerType === "mouse" ? 1 : 0;
    stopLong();
    if (e.button === 2) { pulse = KEY.CANCEL; pulseTicks = 3; alt = 1; } else {
      ptrDown = KEY.DECIDE; click = 1; pulse = KEY.DECIDE; pulseTicks = 2;
      longAt = mouse;
      longT = setTimeout(() => { longT = null; if (ptrDown) alt = 1; }, 450);
    }
  });
  const ptrUp = (e) => { if (e) mouse = toGame(e); ptrDown = 0; stopLong(); };
  canvas.addEventListener("pointerup", ptrUp);
  canvas.addEventListener("pointercancel", () => ptrUp());
  canvas.addEventListener("contextmenu", (e) => e.preventDefault());
  // 마우스 휠·트랙패드 스크롤 → 위·아래 방향 입력 단계로 변환 (책략·도구·장수 목록 등 모든 스크롤 창 지원)
  let wheelAcc = 0, wheelSteps = 0, wheelGap = false;
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    mouse = toGame(e);
    const dy = e.deltaMode === 1 ? e.deltaY * 32 : e.deltaMode === 2 ? e.deltaY * 240 : e.deltaY;
    wheelAcc += dy;
    while (Math.abs(wheelAcc) >= 32) {
      const s = wheelAcc > 0 ? 1 : -1;
      wheelAcc -= s * 32;
      wheelSteps = Math.max(-16, Math.min(16, wheelSteps + s));
    }
  }, { passive: false });
  function holdBtn(id, bit) {
    const b = document.getElementById(id);
    if (!b) return;
    b.addEventListener("pointerdown", (e) => { e.preventDefault(); unlockAudio(); b.classList.add("on"); held |= bit; });
    const up = () => { b.classList.remove("on"); held &= ~bit; };
    b.addEventListener("pointerup", up); b.addEventListener("pointercancel", up); b.addEventListener("pointerleave", up);
  }
  holdBtn("cancel", KEY.CANCEL);
  // 전투 메뉴 (원작 메뉴 막대: 장수·아이템·지형 일람, 승리 조건, 미실행 부대 검색, 턴 종료)
  document.getElementById("menu").addEventListener("click", (e) => { e.preventDefault(); w.open_menu(); });
  // 화면 맞춤: 비율 유지 ↔ 꽉 채우기 (기억)
  const fitBtn = document.getElementById("fit");
  let fill = false;
  try { fill = localStorage.getItem("ekd5-fill") === "1"; } catch (_) {}
  const applyFit = () => { document.body.classList.toggle("fill", fill); fitBtn.textContent = "화면 맞춤: " + (fill ? "꽉 채우기" : "비율 유지"); };
  applyFit();
  fitBtn.addEventListener("click", (e) => { e.preventDefault(); fill = !fill; applyFit(); try { localStorage.setItem("ekd5-fill", fill ? "1" : "0"); } catch (_) {} });
  // 화면 방향: 자동 (폰 방향대로) / 세로 고정 / 가로 고정. 폰이 고정을 못 하면 (아이폰 등) 앱을 90도 돌려 그림
  // 글자: 선명 (기본, 고해상도 글꼴) / 원작 (비트맵 그대로)
  const fontBtn = document.getElementById("fontBtn");
  let hires = true;
  try { hires = localStorage.getItem("ekd5-font") !== "orig"; } catch (_) {}
  const applyFont = () => { w.set_hires(hires ? 1 : 0); fontBtn.textContent = "글자: " + (hires ? "선명하게" : "원작 그대로"); };
  applyFont();
  fontBtn.addEventListener("click", (e) => { e.preventDefault(); hires = !hires; applyFont(); try { localStorage.setItem("ekd5-font", hires ? "new" : "orig"); } catch (_) {} });
  const orientBtn = document.getElementById("orient");
  let orient = "auto";
  try { orient = localStorage.getItem("ekd5-orient") || "auto"; } catch (_) {}
  function applyOrient() {
    const devPort = innerHeight > innerWidth;
    const want = orient === "auto" ? (devPort ? "port" : "land") : orient;
    const devWant = want === "port" ? devPort : !devPort;
    let rot = "";
    if (!devWant) {
      // 전체 화면이면 진짜 방향 고정을 먼저 시도 (안드로이드)
      try { screen.orientation && screen.orientation.lock && screen.orientation.lock(want === "port" ? "portrait" : "landscape").catch(() => {}); } catch (_) {}
      rot = devPort ? "rotcw" : "rotccw";
    }
    const b = document.body.classList;
    b.toggle("port", want === "port");
    b.toggle("rotcw", rot === "rotcw");
    b.toggle("rotccw", rot === "rotccw");
    // 돌릴 때는 실제 창 크기로 (100vh 가 주소창 등으로 실제와 다를 수 있음)
    const app = document.getElementById("app"), bs = document.body.style;
    if (rot) {
      const W = innerWidth, H = innerHeight;
      // 폰의 노치·홈 막대 여백 (env safe-area) 을 돌린 앱의 네 변에 옮겨 넣음 — 안 넣으면 노치 쪽 변 (가로로 든 폰의 세로 고정이면 앱 위쪽) 이 잘림
      const cs = getComputedStyle(document.getElementById("safeProbe"));
      const [st, sr, sb, sl] = ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"].map((k) => parseFloat(cs[k]) || 0);
      // rotcw: 앱 위 = 폰 오른쪽, 아래 = 왼쪽, 왼쪽 = 위, 오른쪽 = 아래 / rotccw: 앱 위 = 폰 왼쪽, 아래 = 오른쪽, 왼쪽 = 아래, 오른쪽 = 위
      const [pt, pr, pb, pl] = rot === "rotcw" ? [sr, sb, sl, st] : [sl, st, sr, sb];
      app.style.padding = `${pt}px ${pr}px ${pb}px ${pl}px`;
      app.style.width = H + "px"; app.style.height = W + "px";
      app.style.left = rot === "rotcw" ? W + "px" : "0px"; app.style.top = rot === "rotcw" ? "0px" : H + "px";
      bs.setProperty("--vw", (H - pl - pr) + "px"); bs.setProperty("--vh", (W - pt - pb) + "px");
    } else {
      // 실제로 보이는 영역 (visualViewport) 에 맞춰 놓고 그 안에서 가운데 — 100vh·100dvh 는 아이폰 사파리·홈 화면 앱에서 실제와 어긋남
      const vv = window.visualViewport;
      const W = vv ? vv.width : innerWidth, H = vv ? vv.height : innerHeight;
      const cs = getComputedStyle(document.getElementById("safeProbe"));
      const [st, sr, sb, sl] = ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"].map((k) => parseFloat(cs[k]) || 0);
      app.style.padding = "";
      app.style.left = (vv ? vv.offsetLeft : 0) + "px"; app.style.top = (vv ? vv.offsetTop : 0) + "px";
      app.style.width = W + "px"; app.style.height = H + "px";
      bs.setProperty("--vw", (W - sl - sr) + "px"); bs.setProperty("--vh", (H - st - sb) + "px");
    }
    orientBtn.textContent = "화면 방향: " + ({ auto: "자동 (폰 방향대로)", port: "세로 고정", land: "가로 고정" })[orient];
  }
  applyOrient();
  addEventListener("resize", applyOrient);
  if (window.visualViewport) { visualViewport.addEventListener("resize", applyOrient); visualViewport.addEventListener("scroll", applyOrient); }
  addEventListener("orientationchange", () => setTimeout(applyOrient, 200));
  orientBtn.addEventListener("click", () => {
    orient = ({ auto: "land", land: "port", port: "auto" })[orient];
    try { localStorage.setItem("ekd5-orient", orient); } catch (_) {}
    applyOrient();
  });
  // 홈 화면 앱 (PWA)
  if ("serviceWorker" in navigator) { navigator.serviceWorker.register("sw.js").catch(() => {}); }
  // 빨리 감기: 4배 속도 + 대사·자막 자동 넘김 (선택지·전투 조작은 그대로)
  // 속도: 누를 때마다 1 → 1.5 → 2 → 4 배 (기억). 4배는 대사도 자동으로 넘김
  const SPEEDS = [1, 1.5, 2, 4];
  let speed = 1, fastTick = 0;
  try { const v = parseFloat(localStorage.getItem("ekd5-speed") || (localStorage.getItem("ekd5-fast") === "1" ? "4" : "1")); if (SPEEDS.includes(v)) speed = v; } catch (_) {}
  const fastBtn = document.getElementById("fast");
  const showSpeed = () => { fastBtn.classList.toggle("on", speed > 1); fastBtn.innerHTML = speed > 1 ? `×${speed}<br>▶▶` : "속도<br>×1"; };
  showSpeed();
  const toggleFast = () => { speed = SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length]; showSpeed(); try { localStorage.setItem("ekd5-speed", String(speed)); } catch (_) {} };
  fastBtn.addEventListener("click", (e) => { e.preventDefault(); toggleFast(); });
  addEventListener("keydown", (e) => { if (e.code === "KeyF") toggleFast(); });
  // 전체 지도 (원작 미니맵 창)
  const mapBtn = document.getElementById("map");
  const toggleMap = () => { const on = w.toggle_minimap(); mapBtn.classList.toggle("on", !!on); };
  mapBtn.addEventListener("click", (e) => { e.preventDefault(); toggleMap(); });
  addEventListener("keydown", (e) => { if (e.code === "KeyM") toggleMap(); });
  holdBtn("skip", KEY.DECIDE);
  document.getElementById("full").addEventListener("click", async () => {
    try {
      if (!document.fullscreenElement) { await document.documentElement.requestFullscreen({ navigationUI: "hide" }); try { await screen.orientation.lock("landscape"); } catch (_) {} }
      else await document.exitFullscreen();
    } catch (_) {}
  });

  // ---------- 소리 설정 창 ----------
  const sndPanel = document.getElementById("sndPanel"), sndBgm = document.getElementById("sndBgm"), sndSfx = document.getElementById("sndSfx");
  const sndVol = document.getElementById("sndVol"), sndMix = document.getElementById("sndMix");
  const sndLabels = () => {
    sndBgm.textContent = "배경음악: " + (bgmOn ? "켜짐 🔊" : "꺼짐 🔇"); sndSfx.textContent = "효과음: " + (sfxOn ? "켜짐 🔊" : "꺼짐 🔇");
    if (sndVol) sndVol.textContent = "음량: " + Math.round(vol * 100) + "%";
    if (sndMix) sndMix.textContent = "다른 앱 소리와 같이 듣기: " + (mixOn ? "켜짐" : "꺼짐");
  };
  sndLabels();
  document.getElementById("snd").addEventListener("click", (e) => { e.preventDefault(); unlockAudio(); sndPanel.style.display = sndPanel.style.display === "flex" ? "none" : "flex"; });
  document.getElementById("sndClose").addEventListener("click", () => { sndPanel.style.display = "none"; });
  const testToolBtn = document.getElementById("testToolBtn");
  if (testToolBtn) testToolBtn.addEventListener("click", () => { location.href = "test.html"; });
  // 홈 화면 설치 안내 다시 보기 (설치된 앱으로 열었으면 숨김)
  const installBtn = document.getElementById("installBtn");
  if (!window.ekd5Install || window.ekd5Install.standalone) installBtn.style.display = "none";
  else installBtn.addEventListener("click", () => { sndPanel.style.display = "none"; window.ekd5Install.open(); });
  sndBgm.addEventListener("click", () => {
    bgmOn = !bgmOn; try { localStorage.setItem("ekd5-bgm", bgmOn ? "1" : "0"); } catch (_) {}
    unlockAudio(); setMusic(bgmWant); sndLabels();
  });
  sndSfx.addEventListener("click", () => {
    sfxOn = !sfxOn; try { localStorage.setItem("ekd5-sfx", sfxOn ? "1" : "0"); } catch (_) {}
    unlockAudio(); setLoop(loopWant); sndLabels();
  });
  // 음량: 25 → 50 (기본) → 75 → 100 → 25 %
  if (sndVol) sndVol.addEventListener("click", () => {
    const steps = [0.25, 0.5, 0.75, 1];
    vol = steps[(steps.findIndex((s) => Math.abs(s - vol) < 0.01) + 1) % steps.length];
    try { localStorage.setItem("ekd5-vol", String(vol)); } catch (_) {}
    unlockAudio(); applyVolume(); sndLabels();
    if (audioOk) playWav("SE02.WAV");
  });
  // 아이폰 오디오 세션 바꾸기 — 바꾼 뒤 AudioContext 를 새로 만들어야 확실히 적용됨 (지금 누른 동작 안에서)
  if (sndMix) sndMix.addEventListener("click", () => {
    mixOn = !mixOn; try { localStorage.setItem("ekd5-mix", mixOn ? "1" : "0"); } catch (_) {}
    setSession(); ctxStale = true; unlockAudio(); sndLabels();
  });

  // ---------- 새 버전 알림 (홈 화면 앱은 새로고침 단추가 없음) ----------
  // 배포 때 version.txt 가 바뀌고, 같은 번호가 BUILD_VER 로 이 파일에도 새겨짐 (scripts/deploy.sh).
  // 켤 때 한 번: 서버 번호와 다르면 (옛 화면이 남아 있음) 바로 새로고침 — 아직 게임을 시작하기 전이라 안전. 한 번만 시도.
  // 그 뒤 10분마다·앱으로 돌아올 때: 바뀌었으면 단추를 띄움 (누를 때만 새로고침 — 하던 게임은 먼저 저장)
  const updBtn = document.getElementById("update");
  let myVer = BUILD_VER === "dev" ? null : BUILD_VER;
  async function checkVer(first) {
    try {
      const v = (await (await fetch("version.txt", { cache: "no-store" })).text()).trim();
      if (!v) return;
      if (myVer === null) { myVer = v; return; }
      if (v === myVer) return;
      let tried = null;
      try { tried = sessionStorage.getItem("ekd5-ver-reload"); } catch (_) {}
      if (first && tried !== v) {
        try { sessionStorage.setItem("ekd5-ver-reload", v); } catch (_) {}
        location.reload();
      } else {
        updBtn.style.display = "block";
      }
    } catch (_) {}
  }
  checkVer(true);
  setInterval(() => checkVer(false), 600000);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) checkVer(false); });
  updBtn.addEventListener("click", () => location.reload());

  // ---------- 회차 공통 기록 (엔딩·보물도감) ----------
  try { const c = localStorage.getItem("ekd5-common"); if (c) withStr(c, (p, n) => w.set_common(p, n)); } catch (_) {}

  // ---------- 저장 슬롯 (그 화면 그대로: 전투 중 내 차례·본진) — 5칸 + 단계 시작 자동 저장 ----------
  const toastEl = document.getElementById("toast");
  let toastTimer = 0;
  function toast(t) { toastEl.textContent = t; toastEl.style.display = "block"; clearTimeout(toastTimer); toastTimer = setTimeout(() => toastEl.style.display = "none", 1800); }
  const NSLOT = 5;
  const ls = { get: (k) => { try { return localStorage.getItem(k); } catch (_) { return null; } },
    set: (k, v) => { try { localStorage.setItem(k, v); return true; } catch (_) { return false; } },
    del: (k) => { try { localStorage.removeItem(k); } catch (_) {} } };
  // 예전 한 칸 저장 → 1번 칸
  if (ls.get("ekd5-quick") && !ls.get("ekd5-slot-1")) {
    ls.set("ekd5-slot-1", ls.get("ekd5-quick")); ls.set("ekd5-slot-1-time", ls.get("ekd5-quick-time") || "");
    ls.del("ekd5-quick"); ls.del("ekd5-quick-time");
  }
  function slotInfo(i) {
    const q = ls.get("ekd5-slot-" + i);
    if (!q) return null;
    let d = "";
    try { const j = JSON.parse(q); const where = j.battle ? (j.battle.objective ? "전투 · " + j.battle.objective : "전투") : (j.place && (j.place[1] || j.place[0])) || "본진"; d = `${j.stage}단계 · ${where}`; } catch (_) { d = "?"; }
    return { text: d, time: ls.get("ekd5-slot-" + i + "-time") || "" };
  }
  let paused = false;
  const slotsEl = document.getElementById("slots"), slotList = document.getElementById("slotList"), slotTitle = document.getElementById("slotTitle");
  const slotExtra = document.getElementById("slotExtra");
  function closeSlots() { slotsEl.style.display = "none"; paused = false; }
  // mode: "save" | "load" | "start"
  function openSlots(mode) {
    paused = true;
    slotTitle.textContent = mode === "save" ? "어느 칸에 저장할까요?" : "어느 칸을 불러올까요?";
    slotList.innerHTML = "";
    for (let i = 1; i <= NSLOT; i++) {
      const info = slotInfo(i);
      const b = document.createElement("button");
      b.className = "slot";
      b.innerHTML = `<b>${i}</b> ${info ? info.text + "<small>" + info.time + "</small>" : "<span style='opacity:.5'>비어 있음</span>"}`;
      if (mode !== "save" && !info) b.disabled = true;
      b.addEventListener("click", () => {
        if (mode === "save") {
          const s = readOut(w.quick_save());
          if (!s) { toast("지금은 저장할 수 없습니다 (전투 중 내 차례 · 본진에서 저장)"); return; }
          if (info && !confirm(`${i}번 칸에 덮어쓸까요?`)) return;
          if (ls.set("ekd5-slot-" + i, s)) { ls.set("ekd5-slot-" + i + "-time", new Date().toLocaleString("ko-KR")); toast(`${i}번 칸에 저장했습니다`); closeSlots(); }
          else toast("저장 실패 (브라우저 저장소)");
        } else if (mode === "start") {
          withStr(ls.get("ekd5-slot-" + i), (p, n) => w.quick_restore(p, n));
          closeSlots();
        } else {
          // 게임 도중 불러오기: 처음부터 다시 띄워서 그 칸으로
          try { sessionStorage.setItem("ekd5-load", String(i)); } catch (_) {}
          location.reload();
        }
      });
      slotList.appendChild(b);
    }
    slotExtra.innerHTML = "";
    const add = (label, fn) => { const b = document.createElement("button"); b.className = "slot small"; b.textContent = label; b.addEventListener("click", fn); slotExtra.appendChild(b); };
    if (mode === "save") add("불러오기로", () => openSlots("load"));
    if (mode === "load") add("저장으로", () => openSlots("save"));
    const auto = ls.get("ekd5-save");
    if (mode !== "save" && auto && !/^[123];0;/.test(auto)) {
      // 본진 이어하기 저장은 중간 저장 형식 (JSON, 단계 = 출진 전 이야기 단계)
      let label = auto.split(";")[1] + "단계 시작";
      if (auto[0] === "{") { try { label = (JSON.parse(auto).stage + 1) + "단계 출진 전 본진"; } catch (_) { label = "본진"; } }
      add(`자동 저장 (${label})`, () => {
        if (mode === "start") { withStr(auto, (p, n) => w.restore(p, n)); closeSlots(); }
        else { try { sessionStorage.setItem("ekd5-load", "auto"); } catch (_) {} location.reload(); }
      });
    }
    // 사실·가상 갈림길 저장 (64단계 시작, 다른 자동 저장에 덮이지 않음) — 한 루트를 깬 뒤 다른 루트로
    const branch = ls.get("ekd5-branch");
    if (mode !== "save" && branch) {
      add("사실·가상 갈림길 (64단계)", () => {
        if (mode === "start") { withStr(branch, (p, n) => w.restore(p, n)); closeSlots(); }
        else { try { sessionStorage.setItem("ekd5-load", "branch"); } catch (_) {} location.reload(); }
      });
    }
    // 회차 이어하기: 엔딩을 본 뒤 갈림길부터, 엔딩 때 장수·장비·창고·돈 그대로 (적 레벨 상한 없음)
    const carry = ls.get("ekd5-carry");
    if (mode !== "save" && branch && carry) {
      add("갈림길부터 이어하기 (엔딩 때 장수 그대로)", () => {
        if (mode === "start") { withStr(branch, (p, n) => w.restore(p, n)); withStr(carry, (p, n) => w.set_carry(p, n)); closeSlots(); }
        else { try { sessionStorage.setItem("ekd5-load", "carry"); } catch (_) {} location.reload(); }
      });
    }
    if (mode === "start") add("처음부터", closeSlots);
    else add("닫기", closeSlots);
    slotsEl.style.display = "flex";
  }
  document.getElementById("save").addEventListener("click", (e) => { e.preventDefault(); openSlots("save"); });
  // 시작: 도중에 고른 칸이 있으면 그것, 아니면 저장이 있을 때 고르기 창
  // 재정비 저장 대신: 자동 저장이 출진 직전 본진이면 엔진에 알려 둠 (새로고침해도 패배 뒤 재정비 가능. 엔진이 단계를 맞춰 봄)
  { const a = ls.get("ekd5-save"); if (a && a[0] === "{") withStr(a, (p, n) => w.set_regroup(p, n)); }
  const urlParams = new URLSearchParams(location.search);
  const testBattle = urlParams.has("battle") ? parseInt(urlParams.get("battle"), 10) : null;
  const isTestMode = testBattle !== null && !Number.isNaN(testBattle);
  let testAutoTitle = false, testSkipIntro = false, testPulse = 0;
  if (isTestMode) {
    const testMap = parseInt(urlParams.get("map") || "0", 10) || 0;
    const rosterIds = (urlParams.get("roster") || "0,1,2,3,4,5,6,7,8,9,10,11,12,13,14").split(",").map(Number).filter((x) => !Number.isNaN(x));
    const lv = Math.min(45, Math.max(5, 5 + Math.round(testMap * 0.7)));
    const offs = rosterIds.map((id) => `${id}:${lv}:0:255.0:255.0:255:0:0`).join(",");
    const snap = `3;${testBattle};;${rosterIds.join(",")};${offs};50000;87.1,87.1,88.1,89.1;50;0;0;;-;-;15;0;0`;
    withStr(snap, (p, n) => w.restore(p, n));
    testAutoTitle = true;
    testSkipIntro = urlParams.get("skip") === "1";
    const backBtn = document.getElementById("testBackBtn");
    if (backBtn) { backBtn.href = "test.html#map=" + testMap; backBtn.style.display = "block"; }
  } else {
    let want = null;
    try { want = sessionStorage.getItem("ekd5-load"); sessionStorage.removeItem("ekd5-load"); } catch (_) {}
    if (want === "auto" && ls.get("ekd5-save")) withStr(ls.get("ekd5-save"), (p, n) => w.restore(p, n));
    else if (want === "branch" && ls.get("ekd5-branch")) withStr(ls.get("ekd5-branch"), (p, n) => w.restore(p, n));
    else if (want === "carry" && ls.get("ekd5-branch") && ls.get("ekd5-carry")) { withStr(ls.get("ekd5-branch"), (p, n) => w.restore(p, n)); withStr(ls.get("ekd5-carry"), (p, n) => w.set_carry(p, n)); }
    else if (want && ls.get("ekd5-slot-" + want)) withStr(ls.get("ekd5-slot-" + want), (p, n) => w.quick_restore(p, n));
    else {
      const any = [...Array(NSLOT)].some((_, k) => ls.get("ekd5-slot-" + (k + 1)));
      const auto = ls.get("ekd5-save");
      if (any || ls.get("ekd5-branch") || (auto && !/^[123];0;/.test(auto))) openSlots("start");
    }
  }

  // ---------- 동영상 (원작 LOGO/OPEN/END.AVI → mp4). 탭하면 건너뜀 ----------
  const movie = document.getElementById("movie");
  function endMovie() {
    if (!movie.classList.contains("on")) return;
    movie.pause(); movie.removeAttribute("src"); movie.load(); movie.classList.remove("on");
    if (bgmTrack >= 0 && bgmOn) bgmStart();
    w.movie_done();
  }
  function playMovie(name) {
    bgmStop(true);
    movie.src = DATA + name; movie.muted = !audioOk; movie.volume = vol; movie.classList.add("on");
    movie.play().catch(() => { movie.muted = true; movie.play().catch(endMovie); });
  }
  movie.addEventListener("ended", endMovie);
  movie.addEventListener("error", endMovie);
  movie.addEventListener("pointerdown", (e) => { e.preventDefault(); unlockAudio(); endMovie(); });
  if (!isTestMode) w.enable_movies();

  // ---------- 사실·가상 게이지 (원작 FUN_00478905 / FUN_0040d717): 가로 200, 채움(빨강) = 사실×2, 나머지(파랑) = 가상, MARK 무늬
  // 채움 0x00 (16 미만이면 0x40), 나머지 0xC0 (85 이상이면 0x40). 바뀔 때 다섯 번에 나눠 깜빡이며 움직임
  const fameEl = document.getElementById("fame"), fameCv = document.getElementById("fameCv"), fameTopN = document.getElementById("fameTopN"), fameBotN = document.getElementById("fameBotN");
  const fctx = fameCv.getContext("2d");
  let fameShown = -1, fameStep = 0, fameDrawn = -2, gcol = null, gcolAge = 0;
  function drawFame(v) {
    if (!gcol || gcol.length < 72) { const p = w.gauge_colors(); const n = w.out_len(); if (n >= 72) gcol = mem().slice(p, p + 72); else return; }
    const row = (k, y) => `rgb(${gcol[k * 24 + y * 3]},${gcol[k * 24 + y * 3 + 1]},${gcol[k * 24 + y * 3 + 2]})`;
    const fill = Math.max(1, v * 2), a = v < 16 ? 2 : 0, b = v >= 85 ? 2 : 1;
    for (let y = 0; y < 8; y++) {
      fctx.fillStyle = row(a, y); fctx.fillRect(0, y, fill, 1);
      fctx.fillStyle = row(b, y); fctx.fillRect(fill, y, 200 - fill, 1);
    }
  }
  function updateFame(v) {
    if (fameShown < 0) fameShown = v;
    if (fameShown !== v) {
      if (++fameStep >= 3) { fameStep = 0; fameShown += Math.sign(v - fameShown) * Math.max(1, Math.ceil(Math.abs(v - fameShown) / 5)); }
      fameEl.classList.toggle("blink", Math.floor(performance.now() / 120) % 2 === 0);
    } else fameEl.classList.remove("blink");
    // 장면마다 팔레트가 바뀌니 색을 가끔 새로 받음
    if (++gcolAge > 30) { gcolAge = 0; gcol = null; fameDrawn = -2; }
    if (fameDrawn !== fameShown || !gcol) { drawFame(fameShown); fameDrawn = fameShown; }
    fameBotN.textContent = fameShown; fameTopN.textContent = 100 - fameShown;
  }

  // ---------- 루프 ----------
  let last = performance.now(), acc = 0;
  function step() {
    const pulseBits = pulseTicks > 0 ? pulse : 0;
    if (pulseTicks > 0) pulseTicks--;
    const m = mouse || [0, 0];
    // 빨리 감기 중 대사 대기면 8틱마다 결정 키
    let auto = 0;
    if (testAutoTitle || (testSkipIntro && w.waiting_text())) { if (++testPulse % 3 === 0) auto = KEY.DECIDE; }
    else if (speed >= 4 && w.waiting_text()) { if (++fastTick >= 8) { fastTick = 0; auto = KEY.DECIDE; } } else fastTick = 0;
    let wheelBit = 0;
    if (wheelSteps !== 0) {
      if (!wheelGap) {
        wheelBit = wheelSteps > 0 ? KEY.DOWN : KEY.UP;
        wheelSteps += wheelSteps > 0 ? -1 : 1;
        wheelGap = true;
      } else wheelGap = false;
    } else wheelGap = false;
    w.tick(held | pulseBits | ptrDown | auto | wheelBit, m[0], m[1], mouse ? (hover ? 2 : 1) : 0, click | (alt ? 2 : 0));
    click = 0; alt = 0;
    updateFame(w.fame());
    const req = readOut(w.take_requests());
    if (req) req.split("\n").forEach(fetchFile);
    const ev = readOut(w.take_events());
    if (ev) for (const line of ev.split("\n")) {
      const e = JSON.parse(line);
      if ("effect" in e) playWav(e.effect, 0.7);
      else if ("loop" in e) setLoop(e.loop);
      else if ("music" in e) setMusic(e.music);
      else if ("movie" in e) playMovie(e.movie);
      else if ("common" in e) { if (!isTestMode) try { localStorage.setItem("ekd5-common", e.common); } catch (_) {} }
      else if ("ending" in e) { if (!isTestMode) try { const k = "ekd5-endings", v = new Set((localStorage.getItem(k) || "").split(",").filter(Boolean)); v.add(String(e.ending)); localStorage.setItem(k, [...v].join(",")); } catch (_) {} }
      else if ("carry" in e) { if (!isTestMode) try { localStorage.setItem("ekd5-carry", e.carry); } catch (_) {} }
      else if ("branch" in e) { if (!isTestMode) try { localStorage.setItem("ekd5-branch", e.branch); } catch (_) {} }
      else if ("save" in e) { if (!isTestMode) try { if (e.save) localStorage.setItem("ekd5-save", e.save); else localStorage.removeItem("ekd5-save"); } catch (_) {} }
      else if ("log" in e) {
        if (e.log.startsWith("단계 ")) testAutoTitle = false;
        if (e.log.startsWith("아군 차례 ") || e.log === "출진 배치") testSkipIntro = false;
        console.log("[ekd5]", e.log);
      }
    }
  }
  const soundHint = document.getElementById("soundHint");
  function loop(now) {
    if (started && !paused) {
      acc += Math.min(250, now - last);
      while (acc >= TICK_MS / speed) { step(); acc -= TICK_MS / speed; }
      const p = w.frame();
      img.data.set(mem().subarray(p, p + 640 * 480 * 4)); bctx.putImageData(img, 0, 0);
      fitCanvas();
      ctx.imageSmoothingEnabled = false;
      ctx.drawImage(base, 0, 0, canvas.width, canvas.height);
      drawText();
      drawBig();
      // 브라우저는 첫 터치 전엔 소리를 못 냄 → 그동안 작은 안내만
      setStatus(loading > 0 ? "불러오는 중…" : "");
      soundHint.style.display = audioOk ? "none" : "block";
    }
    last = now;
    requestAnimationFrame(loop);
  }
  requestAnimationFrame(loop);
})();
