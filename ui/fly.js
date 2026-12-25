// The wave leaves the pill, flies to your cursor and opens into the words you said.
//
// This page fills a see-through, click-through window over the screen you're typing on.
// It never sees the text box itself. It only knows where the cursor was before the text
// landed and where it is after, and works out where the words must be from that.
(() => {
  const canvas = document.getElementById("c"), ctx = canvas.getContext("2d");
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  const TEAL = [54, 195, 154], GREEN = [139, 224, 78];
  const FLIGHT = 300, OPEN = 100, HOLD = 70, FADE = 230;
  const SPREAD = 320; // how far along the line the wave lands before we know where the words are
  const MAX_WORDS = 90;
  const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  const out = (t) => 1 - Math.pow(1 - clamp(t, 0, 1), 3);
  const inOut = (t) => ((t = clamp(t, 0, 1)), t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);

  // ---------- Where the words are ----------
  // Every number here is in the same units as the caret (CSS pixels of this page).
  // Returns [{x, y, w, h}] for the words we're sure enough about, or [] if we can't tell.
  const sizes = new Map(); // cursor height → how wide that text runs, compared to our guess
  // `left` is the text box's left edge. Unless we've learned it from the last dictation,
  // assume the cursor started there, as it does in an empty box.
  function layout(text, from, to, left = from?.x) {
    if (!from || !to || /\S\s*\n\s*\S/.test(text)) return [];
    const words = text.trim().split(/\s+/).filter(Boolean).slice(0, 400);
    if (!words.length) return [];
    ctx.font = `${from.h / 1.25}px "Segoe UI", system-ui, sans-serif`;
    const space = ctx.measureText(" ").width;
    const wide = words.map((w) => ctx.measureText(w).width);
    const sum = (a, b) => { let s = 0; for (let i = a; i < b; i++) s += wide[i] + space; return s; };
    const n = words.length, total = sum(0, n);
    const down = to.y - from.y, across = to.x - from.x;
    const row = (a, b, x, y, s) => {
      const o = [];
      for (let i = a; i < b; i++) { o.push({ x, y, w: wide[i] * s, h: to.h }); x += (wide[i] + space) * s; }
      return o;
    };
    if (Math.abs(down) < from.h * 0.5 && across > 0 && across / total > 0.6 && across / total < 1.7) {
      // One line tells us exactly how wide this font runs. Handy the next time text wraps.
      if (total > from.h * 5) sizes.set(from.h.toFixed(1), across / total);
      return row(0, n, from.x, to.y, across / total);
    }
    // Several lines. The last one ends exactly at the cursor, so the words on it are the
    // ones whose width fits best between the left edge and the cursor.
    const right = to.x - left, indent = from.x - left;
    if (right <= 2 || indent < -2) return []; // wrapped back past where we started: edges unknown
    const known = sizes.get(from.h.toFixed(1));
    let first = 0, s = 0, best = 9;
    for (let k = n - 1; k >= 1; k--) {
      const r = right / sum(k, n), miss = Math.abs(Math.log(r / (known || 1)));
      // Not sure of the font yet: of the likely answers take the one with the most words on
      // the last line. That keeps the lines above it inside the box.
      if (known ? miss < best : miss < best || (r > 0.86 && r < 1)) { best = miss; first = k; s = r; }
    }
    if (best > (known ? 0.2 : 0.35)) return [];
    const last = row(first, n, left, to.y, s);
    if (down < from.h * 0.5) return last; // the box grew upwards, so only this line is certain
    // Lines above it: find the box width that wraps the rest into the right number of lines.
    let guess = null;
    for (let lines = Math.max(1, Math.floor(down / (from.h * 1.75))); lines <= Math.round(down / (from.h * 0.95)); lines++) {
      const step = down / lines, off = Math.abs(step / from.h - 1.1);
      if (!guess || off < guess.off) guess = { lines, step, off };
    }
    if (!guess) return last;
    const wrap = (W) => {
      const starts = [0]; let x = indent;
      for (let i = 0; i < n; i++) {
        const w = wide[i] * s;
        if (x > 0 && x + w > W) { starts.push(i); x = 0; }
        x += w + space * s;
      }
      return starts;
    };
    // Prefer a width that also breaks before the last line's first word; settle for one
    // with the right number of lines.
    let exact = null, near = null;
    for (let W = Math.max(40, right - space * s * 2, indent); W < 2600; W += 2) {
      const st = wrap(W);
      if (st.length !== guess.lines + 1) continue;
      const miss = Math.abs(st[guess.lines] - first);
      const hit = exact || near;
      if (miss === 0) { exact ? (exact.hi = W) : (exact = { lo: W, hi: W }); }
      else if (!exact && (!hit || miss < hit.miss)) near = { lo: W, hi: W, miss };
    }
    const fit = exact || near;
    if (!fit) return last;
    const W = fit.lo + (fit.hi - fit.lo) * 0.25; // on the narrow side, to stay inside the box
    const st = wrap(W);
    st[guess.lines] = first;
    return st.slice(0, -1).flatMap((a, i) => row(a, Math.max(a, st[i + 1]), i ? left : from.x, from.y + guess.step * i, s)).concat(last);
  }

  // After a dictation, the next one usually carries on from where it ended. If the cursor
  // hasn't moved, we already know where the lines start.
  let memory = null;
  const same = (from) => memory && Math.abs(memory.x - from.x) < 3 && Math.abs(memory.y - from.y) < 3;

  // ---------- The flight ----------
  let show = null, raf = 0;

  function size() {
    const d = window.devicePixelRatio || 1, w = Math.round(innerWidth * d), h = Math.round(innerHeight * d);
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    ctx.setTransform(d, 0, 0, d, 0, 0);
  }

  function clear() {
    cancelAnimationFrame(raf); raf = 0; show = null;
    size();
    ctx.clearRect(0, 0, innerWidth, innerHeight);
  }

  // `bars`: the wave's bars in the pill. `caret`: the cursor before the text lands.
  function go({ bars, caret, text }) {
    clear();
    if (still.matches || !bars?.length) return;
    const count = clamp(text.trim().split(/\s+/).length, bars.length, MAX_WORDS);
    const seeds = Array.from({ length: count }, (_, i) => bars[Math.floor((i * bars.length) / count)]);
    ctx.font = `${caret.h / 1.25}px "Segoe UI", system-ui, sans-serif`;
    const room = same(caret) && memory.right ? Math.max(24, memory.right - caret.x) : SPREAD;
    const reach = Math.min(SPREAD, room, ctx.measureText(text.trim()).width);
    show = { t0: performance.now(), text, caret, seeds, reach, spots: null, at: 0, end: 0, box: null };
    raf = requestAnimationFrame(frame);
  }

  // The text is in the box. `caret`: the cursor now (null if it's gone).
  function landed(caret) {
    if (!show || show.at) return;
    const known = same(show.caret), left = known ? memory.left : show.caret.x;
    const blocks = layout(show.text, show.caret, caret, left).slice(0, MAX_WORDS);
    // The longest line we've seen is a good idea of where the box ends.
    const right = Math.max(known && memory.right ? memory.right : 0, ...(blocks.some((b) => b.y !== blocks[0].y) ? blocks.map((b) => b.x + b.w) : [0]));
    memory = caret && caret.x >= left ? { x: caret.x, y: caret.y, left, right } : null;
    show.now = caret || show.caret;
    show.at = Math.max(performance.now(), show.t0 + FLIGHT * 0.8);
    // Share the bars out between the words, in order.
    const n = show.seeds.length, m = blocks.length;
    show.spots = blocks.map((b, i) => ({ ...b, a: Math.round((i * n) / m), z: Math.max(Math.round(((i + 1) * n) / m), Math.round((i * n) / m) + 1), m, i }));
  }

  function frame(now) {
    if (!show) return;
    size();
    const S = show;
    if (S.box) ctx.clearRect(S.box[0] - 4, S.box[1] - 4, S.box[2] - S.box[0] + 8, S.box[3] - S.box[1] + 8);
    const box = [1e9, 1e9, -1e9, -1e9];
    const paint = (x, y, w, h, r, c, a) => {
      if (a <= 0.003 || w <= 0) return;
      ctx.fillStyle = `rgba(${c.map(Math.round).join()},${a})`;
      ctx.beginPath(); ctx.roundRect(x, y, w, h, r); ctx.fill();
      box[0] = Math.min(box[0], x); box[1] = Math.min(box[1], y); box[2] = Math.max(box[2], x + w); box[3] = Math.max(box[3], y + h);
    };
    const n = S.seeds.length, el = now - S.t0, c = S.caret, bh = c.h * 0.74;
    let alive = false;

    // Which word each bar belongs to, once we know.
    const owner = [];
    S.spots?.forEach((b) => { for (let i = b.a; i < b.z; i++) owner[i] = b; });

    S.seeds.forEach((b, i) => {
      // Leave one after another, arc up out of the pill, and arrive at the cursor.
      const lead = (i / n) * 70, p = inOut((el - lead) / (FLIGHT - 70));
      const word = owner[i];
      let tx = c.x + (S.reach * i) / n, ty = c.y + (c.h - bh) / 2, w = 2.6, h = bh, alpha = 1, r = 1.3;
      if (S.at) {
        const k = i / Math.max(1, n - 1);
        const t = out((now - S.at - k * 40) / OPEN);
        if (word) {
          const slice = word.w / (word.z - word.a), gx = word.x + (i - word.a) * slice, gy = word.y + (word.h - bh) / 2;
          tx += (gx - tx) * t; ty += (gy - ty) * t; w += (slice + 0.6 - w) * t;
          const first = i === word.a, end = i === word.z - 1, q = 3 * t + 1.3 * (1 - t);
          r = t < 0.5 ? 1.3 : [first ? q : 0, end ? q : 0, end ? q : 0, first ? q : 0];
          alpha = 1 - out((now - S.at - k * 190 - OPEN - HOLD) / FADE);
        } else {
          // We don't know where the words are: pour into the cursor and let go.
          tx += (S.now.x - tx) * t; ty += (S.now.y + (S.now.h - bh) / 2 - ty) * t;
          alpha = 1 - out((now - S.at - 60) / FADE);
        }
      }
      if (alpha > 0.003) alive = true;
      const midX = (b.x + tx) / 2, midY = Math.min(b.y, ty) - Math.min(60, Math.abs(b.y - ty) * 0.12 + 14);
      const u = 1 - p, x = u * u * b.x + 2 * u * p * midX + p * p * tx, y = u * u * b.y + 2 * u * p * midY + p * p * ty;
      const mix = clamp((p - 0.35) / 0.65, 0, 1);
      paint(x, y, w, b.h + (h - b.h) * p, r, TEAL.map((v, j) => v + (GREEN[j] - v) * mix), alpha);
    });
    S.box = box[2] > box[0] ? box : null;
    // Give up quietly if the text never lands.
    if (alive && el < 2500) raf = requestAnimationFrame(frame);
    else clear();
  }

  window.PARROT_FLY = { go, landed, clear, layout, sizes };

  // ---------- Connect to the app ----------
  const T = window.__TAURI__;
  if (!T) return;
  const local = (c, o) => { const d = window.devicePixelRatio || 1; return c && { x: (c.x - o.x) / d, y: (c.y - o.y) / d, h: c.h / d }; };
  let job = null;
  const start = () => { if (job && job.bars) { go(job); if (job.done) landed(job.to); } };
  T.event.listen("fly-go", ({ payload: p }) => {
    // The pill sends its bars in screen pixels right after this (or just before).
    job = { origin: p.origin, id: p.id, text: p.text, caret: local(p.caret, p.origin), bars: null };
    if (early?.id === p.id) bars(early);
  });
  let early = null;
  const bars = (p) => {
    if (!job || job.id !== p.id) { early = p; return; }
    job.bars = p.bars.map((b) => local(b, job.origin));
    start();
  };
  T.event.listen("fly-bars", ({ payload }) => bars(payload));
  T.event.listen("fly-landed", ({ payload: p }) => {
    if (!job || job.id !== p.id) return;
    job.done = true; job.to = local(p.caret, job.origin);
    if (job.bars) landed(job.to);
  });
  T.event.listen("fly-clear", () => { job = null; clear(); });
  T.core.invoke("fly_ready", { still: still.matches }).catch(() => {});
  still.addEventListener("change", () => T.core.invoke("fly_ready", { still: still.matches }).catch(() => {}));
})();
