// The search box. Typing looks through your library; YouTube Music is only asked on Enter (or the
// button). The same box, with other words, picks another version of a song that came out wrong.

import { fmtTime } from './motion.js';
import { onMenuGesture } from './menu.js';

const plain = (s) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
const MAX_OWN = 8;

export class Search {
  /** ctx: { S, invoke, openModal, onPlayOwn(col, i), onPlay(track), onPick(track, pick), onLink(text), onMenu(track, x, y, touch) } */
  constructor(root, ctx) {
    this.ctx = ctx;
    this.input = root.querySelector('input');
    this.go = root.querySelector('.search-go');
    this.list = root.querySelector('.search-list');
    this.title = root.querySelector('.modal-title');
    this.token = 0;
    this.rows = [];
    this.fixing = null; // the song a version is being picked for
    this.input.addEventListener('input', () => this.type());
    root.querySelector('form').addEventListener('submit', (e) => {
      e.preventDefault();
      this.ask();
    });
    this.list.addEventListener('click', (e) => {
      const el = e.target.closest('.res');
      if (!el) return;
      const row = this.rows[+el.dataset.n];
      const more = e.target.closest('.res-more');
      if (more) {
        const r = more.getBoundingClientRect();
        return this.ctx.onMenu(row.track, r.left, r.bottom, false);
      }
      this.close();
      if (this.fixing) this.ctx.onPick(this.fixing, row.track);
      else if (row.col) this.ctx.onPlayOwn(row.col, row.track);
      else this.ctx.onPlay(row.track);
    });
    onMenuGesture(this.list, (e, x, y, touch) => {
      const el = e.target.closest('.res');
      if (el && !this.fixing) this.ctx.onMenu(this.rows[+el.dataset.n].track, x, y, touch);
    });
  }

  open() {
    const wasFixing = !!this.fixing;
    this.fixing = null;
    this.title.textContent = 'Search';
    this.ctx.openModal('searchModal');
    if (wasFixing) this.input.value = '';
    if (wasFixing || !this.rows.length) this.type();
    setTimeout(() => {
      this.input.focus();
      this.input.select();
    }, 50);
  }

  /** "Wrong song?": look for other versions of `track` right away. */
  fix(track) {
    this.fixing = track;
    this.title.textContent = `Which one is “${track.title}”?`;
    this.input.value = `${track.artist.split(',')[0]} ${track.title}`;
    this.ctx.openModal('searchModal');
    this.ask();
  }

  close() {
    this.ctx.openModal('searchModal', false);
  }

  /** Songs of your own that contain every word typed. */
  own() {
    const words = plain(this.input.value).split(/\s+/).filter(Boolean);
    if (!words.length || this.fixing) return [];
    const seen = new Set();
    const hits = [];
    for (const col of this.ctx.S.library) {
      for (const track of col.tracks) {
        const text = plain(`${track.title} ${track.artist}`);
        const key = track.orig || track.id;
        if (seen.has(key) || !words.every((w) => text.includes(w))) continue;
        seen.add(key);
        hits.push({ track, col });
        if (hits.length === MAX_OWN) return hits;
      }
    }
    return hits;
  }

  type() {
    ++this.token; // an answer still on its way is for other words
    this.draw(this.own(), null, this.input.value.trim() ? 'Press Enter to search YouTube Music' : 'Songs in your library show up as you type');
  }

  async ask() {
    const query = this.input.value.trim();
    if (!query) return;
    if (/^https?:\/\/|^spotify:/i.test(query)) {
      this.close();
      this.input.value = '';
      this.rows = [];
      return this.ctx.onLink(query);
    }
    const token = ++this.token;
    this.draw(this.own(), null, 'Searching YouTube Music…', true);
    let found, note = '';
    try {
      found = await this.ctx.invoke('search_songs', { query });
      if (!found.length) note = 'Nothing found on YouTube Music';
    } catch (e) {
      note = `Search didn't work: ${String(e).slice(0, 140)}`;
    }
    if (token !== this.token) return;
    this.draw(this.own(), found, note);
  }

  draw(own, found, note, busy = false) {
    this.go.classList.toggle('working', busy);
    this.list.innerHTML = '';
    this.rows = [];
    const section = (name, rows) => {
      if (!rows.length) return;
      this.list.append(Object.assign(document.createElement('div'), { className: 'res-head', textContent: name }));
      rows.forEach((r) => this.list.append(this.row(r)));
    };
    section('In your library', own);
    section('YouTube Music', (found || []).map((track) => ({ track })));
    if (note) this.list.append(Object.assign(document.createElement('div'), { className: `res-note${busy ? ' shimmer' : ''}`, textContent: note }));
    this.list.scrollTop = 0;
  }

  row(r) {
    const { track, col } = r;
    const el = document.createElement('div');
    el.className = 'row res';
    el.dataset.n = this.rows.push(r) - 1;
    el.innerHTML = `
      <div class="res-art"></div>
      <div class="txt"><div class="t"></div><div class="a"></div></div>
      <div class="dur">${track.durationMs ? fmtTime(track.durationMs / 1000) : ''}</div>
      ${this.fixing ? '' : '<button class="res-more" aria-label="More"><svg viewBox="0 0 24 24"><circle cx="5.5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="18.5" cy="12" r="1.6"/></svg></button>'}`;
    const art = track.art || this.ctx.S.art[track.id] || col?.cover;
    if (art) el.querySelector('.res-art').style.backgroundImage = `url("${art}")`;
    el.querySelector('.t').textContent = track.title;
    const a = el.querySelector('.a');
    if (track.explicit) a.insertAdjacentHTML('afterbegin', '<span class="e">E</span>');
    a.append(col ? `${track.artist} · ${col.name}` : track.artist);
    return el;
  }
}
