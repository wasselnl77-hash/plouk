// Synced lyrics: parses LRC, keeps the active line glowing at a fixed height,
// and lets you click a line to jump there.

export function parseLrc(text) {
  const out = [];
  // [offset:500] in a file means: half a second earlier.
  const shift = (parseFloat(text.match(/^\s*\[offset:\s*([+-]?\d+)\s*\]/im)?.[1]) || 0) / 1000;
  for (const raw of text.split(/\r\n?|\n/)) {
    const stamps = [...raw.matchAll(/\[(\d+):(\d+(?:[.:]\d+)?)\]/g)];
    if (!stamps.length) continue;
    const words = raw.replace(/\[\d+:\d+(?:[.:]\d+)?\]|<\d+:\d+(?:[.:]\d+)?>/g, '').replace(/\s+/g, ' ').trim();
    for (const m of stamps) out.push({ t: Math.max(0, +m[1] * 60 + parseFloat(m[2].replace(':', '.')) - shift), text: words });
  }
  out.sort((a, b) => a.t - b.t);
  // Collapse runs of empty lines into one breathing "♪".
  return out.filter((l, i) => l.text || (out[i - 1] && out[i - 1].text));
}

export class Lyrics {
  constructor(viewEl, scrollEl, { onSeek, onAdd }) {
    this.view = viewEl;
    this.scroll = scrollEl;
    this.onSeek = onSeek;
    this.onAdd = onAdd;
    this.lines = [];
    this.els = [];
    this.active = -1;
    this.manual = 0;
    this.manualTimer = 0;
    this.text = ''; // the words as plain text, for the copy button
    scrollEl.addEventListener('click', (e) => {
      const el = e.target.closest('.lyric');
      const t = el && this.lines[+el.dataset.i]?.t;
      if (Number.isFinite(t)) this.onSeek(t);
    });
    viewEl.addEventListener(
      'wheel',
      (e) => {
        if (!this.lines.length) return;
        e.preventDefault();
        this.manual -= e.deltaY;
        clearTimeout(this.manualTimer);
        this.manualTimer = setTimeout(() => {
          this.manual = 0;
          this.position();
        }, 2600);
        this.position(true);
      },
      { passive: false }
    );
  }

  /** Remembers the words for copying, and shows the copy button only when there are some. */
  setText(text) {
    this.text = text.trim();
    this.view.classList.toggle('has-text', !!this.text);
  }

  /** `actions`: buttons under the text, { label, run }. */
  message(title, sub = '', { cls = '', actions = [] } = {}) {
    this.setText('');
    this.view.classList.toggle('waiting', cls === 'shimmer');
    this.view.classList.toggle('can-edit', !!title && cls !== 'shimmer');
    this.lines = [];
    this.els = [];
    this.active = -1;
    this.scroll.style.transform = 'none';
    this.scroll.className = 'lyrics-scroll note-mode';
    this.scroll.innerHTML = `<div class="lyrics-note ${cls}"><div class="ln-title"></div><div class="ln-sub"></div></div>`;
    this.scroll.querySelector('.ln-title').textContent = title;
    this.scroll.querySelector('.ln-sub').textContent = sub;
    if (!actions.length) return;
    const row = document.createElement('div');
    row.className = 'ln-actions';
    for (const { label, run } of actions) {
      const btn = Object.assign(document.createElement('button'), { className: 'btn ghost', textContent: label });
      btn.addEventListener('click', run);
      row.append(btn);
    }
    this.scroll.firstChild.append(row);
  }

  loading() {
    this.message('Looking for lyrics…', '', { cls: 'shimmer' });
  }

  empty() {
    this.message('');
  }

  /** What was found, or `lines` that are being timed right now (see words.js). */
  set(result) {
    this.view.classList.add('can-edit');
    this.view.classList.remove('waiting');
    if (result?.synced || result?.lines) {
      this.lines = result.lines || parseLrc(result.synced);
      this.setText(this.lines.map((l) => l.text).join('\n').replace(/\n{2,}/g, '\n\n'));
      this.scroll.className = 'lyrics-scroll';
      this.scroll.innerHTML = '';
      const frag = document.createDocumentFragment();
      this.els = this.lines.map((l, i) => {
        const el = document.createElement('div');
        el.className = 'lyric' + (l.text ? '' : ' gap');
        el.dataset.i = i;
        el.textContent = l.text || '♪';
        frag.append(el);
        return el;
      });
      this.scroll.append(frag);
      this.credit(result.source);
      this.active = -1;
      this.manual = 0;
      this.scroll.style.transition = 'none';
      this.position();
      void this.scroll.offsetHeight;
      this.scroll.style.transition = '';
      return;
    }
    if (result?.plain) {
      this.lines = [];
      this.els = [];
      this.scroll.style.transform = 'none';
      this.scroll.className = 'lyrics-scroll plain';
      this.scroll.innerHTML = '<div class="plain-note">Not synced · scroll to read</div><div class="plain-text"></div>';
      this.scroll.querySelector('.plain-text').textContent = result.plain;
      this.setText(result.plain);
      this.credit(result.source);
      return;
    }
    if (result?.instrumental) this.message('Instrumental', 'No words, just listen.');
    else this.message('No lyrics found', 'Neither YouTube Music nor LRCLIB has them yet.', { actions: [{ label: 'Add lyrics', run: this.onAdd }] });
  }

  /** Who the words come from, below the last line. */
  credit(source) {
    if (!source) return;
    const el = document.createElement('div');
    el.className = 'lyrics-credit';
    el.textContent = source === 'you' ? 'Your own lyrics' : source === 'Mmble' ? 'Made by Mmble, so some words may be wrong' : `Lyrics from ${source}`;
    this.scroll.append(el);
  }

  update(pos, jump = false) {
    if (!this.lines.length) return;
    const t = pos + 0.25;
    let lo = 0, hi = this.lines.length - 1, idx = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (this.lines[mid].t <= t) {
        idx = mid;
        lo = mid + 1;
      } else hi = mid - 1;
    }
    if (idx === this.active && !jump) return;
    this.active = idx;
    this.els.forEach((el, i) => {
      el.classList.toggle('active', i === idx);
      el.classList.toggle('passed', i < idx);
    });
    if (jump) {
      this.manual = 0;
    }
    this.position();
  }

  position(instant = false) {
    const el = this.els[Math.max(0, this.active)];
    if (!el) return;
    const y = this.view.clientHeight * 0.36 - (el.offsetTop + el.offsetHeight / 2) + this.manual;
    this.scroll.style.transition = instant ? 'transform .15s linear' : '';
    this.scroll.style.transform = `translateY(${y.toFixed(1)}px)`;
  }
}
