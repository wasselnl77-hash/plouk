// Lyrics you add yourself: typed, pasted, corrected, or loaded from files.
//
// They are kept by artist and title, so a song has them in every playlist. What you wrote or
// corrected always comes first. Files made by Mmble (a computer listening to the song) carry a
// [by:Mmble] line and only fill in where no real lyrics exist.

import { parseLrc } from './lyrics.js';

const plainName = (s) => s.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '') || s.trim().toLowerCase();
const nameOf = (track) => plainName(`${track.artist} - ${track.title}`);

const stamp = (t) => {
  const c = Math.max(0, Math.round(t * 100));
  return `[${String(Math.floor(c / 6000)).padStart(2, '0')}:${String(Math.floor(c / 100) % 60).padStart(2, '0')}.${String(c % 100).padStart(2, '0')}]`;
};
export const toLrc = (lines) => lines.map((l) => stamp(l.t) + l.text).join('\n');

/** The words were edited as plain text: gives every line its time back. Untouched lines keep theirs,
 *  a corrected line takes the place of the old one, and new lines share the gap they were put in.
 *  Returns null when it is a different text. */
export function retime(old, texts) {
  const n = old.length, m = texts.length;
  if (!n || !m) return null;
  // Longest run of lines both have in common, in order.
  const len = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--) len[i][j] = old[i].text === texts[j] ? len[i + 1][j + 1] + 1 : Math.max(len[i + 1][j], len[i][j + 1]);
  if (n !== m && len[0][0] < m * 0.3) return null;
  const out = [];
  const fill = (i, i2, j, j2) => {
    const count = j2 - j;
    if (i2 - i === count) {
      for (let k = 0; k < count; k++) out.push({ t: old[i + k].t, text: texts[j + k] });
      return;
    }
    const taken = i2 > i; // these lines replace others, so the first one starts where those did
    const from = taken ? old[i].t : out.length ? out[out.length - 1].t : 0;
    const to = i2 < n ? old[i2].t : Math.max(old[n - 1].t, from) + 3 * count;
    for (let k = 0; k < count; k++) out.push({ t: from + ((to - from) * (taken ? k : k + 1)) / (taken ? count : count + 1), text: texts[j + k] });
  };
  let i = 0, j = 0, i0 = 0, j0 = 0;
  while (i < n && j < m) {
    if (old[i].text === texts[j]) {
      fill(i0, i, j0, j);
      out.push({ t: old[i].t, text: texts[j] });
      i0 = ++i;
      j0 = ++j;
    } else if (len[i + 1][j] >= len[i][j + 1]) i++;
    else j++;
  }
  fill(i0, n, j0, m);
  return out;
}

/** Lines as typed: no stray spaces, never two empty ones in a row, none at the ends. */
const tidy = (text) => text.replace(/\r\n?/g, '\n').split('\n').map((l) => l.trim()).join('\n').replace(/\n{3,}/g, '\n\n').trim();

async function readText(file) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder('utf-16le').decode(bytes);
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return new TextDecoder('windows-1252').decode(bytes); // old files from the web
  }
}

/** What is kept for a song: { text, by? }. */
function entryOf(raw) {
  const by = /^\s*\[(?:by|re):\s*mmble\b/im.test(raw) ? 'mmble' : undefined;
  const timed = parseLrc(raw);
  const text = timed.some((l) => l.text) ? toLrc(timed) : tidy(raw.replace(/^\s*\[[a-z#]+:[^\]]*\]\s*$/gim, ''));
  return text ? { text, ...(by && { by }) } : null;
}

export class OwnLyrics {
  /** ctx: { invoke, toast, openModal, currentTrack, tracks, changed, restart, seekTo, pos, length, lyrics } */
  constructor(ctx, els) {
    this.ctx = ctx;
    this.els = els;
    this.all = {};
    this.ready = false;
    this.editing = null; // { track, lines } while the editor is open
    this.timing = null; // { track, lines, at } while lines are being timed

    els.form.addEventListener('submit', (e) => {
      e.preventDefault();
      this.saveEdit();
    });
    els.cancel.addEventListener('click', () => ctx.openModal('wordsModal', false));
    els.file.addEventListener('click', async () => {
      const [file] = await this.pick(false);
      if (!file || !this.editing) return;
      const entry = entryOf(await readText(file));
      if (!entry) return ctx.toast('There are no lyrics in that file', 'error', { id: 'words' });
      const timed = parseLrc(entry.text);
      this.show(timed.length ? timed : null, entry.text);
    });
    els.time.addEventListener('click', () => {
      const track = this.saveEdit();
      if (track) this.startTiming(track);
    });
    els.reset.addEventListener('click', () => {
      const track = this.editing?.track;
      ctx.openModal('wordsModal', false);
      if (!track) return;
      const old = this.of(track);
      this.set(track, null);
      ctx.toast('Your lyrics were removed', 'info', { id: 'words', ttl: 6000, action: { label: 'Undo', run: () => this.set(track, old) } });
    });
    els.tap.addEventListener('click', () => this.tap());
    els.undo.addEventListener('click', () => this.undo());
    els.stop.addEventListener('click', () => this.stopTiming());
  }

  async load() {
    this.all = (await this.ctx.invoke('load_own_lyrics').catch(() => null)) || {};
    this.ready = true;
  }

  save() {
    if (!this.ready) return;
    this.ctx.invoke('save_own_lyrics', { all: this.all }).catch(() => this.ctx.toast("Couldn't save the lyrics", 'error', { id: 'words' }));
  }

  of(track) {
    return this.all[nameOf(track)] || null;
  }

  /** In the shape the lyrics view takes. */
  result(track) {
    const own = this.of(track);
    if (!own) return null;
    const source = own.by === 'mmble' ? 'Mmble' : 'you';
    return parseLrc(own.text).length ? { synced: own.text, source } : { plain: own.text, source };
  }

  set(track, entry) {
    if (entry) this.all[nameOf(track)] = entry;
    else delete this.all[nameOf(track)];
    this.save();
    this.ctx.changed();
  }

  // ---------------------------------------------------------------- the editor

  edit() {
    const track = this.ctx.currentTrack();
    if (!track) return;
    this.stopTiming(true);
    this.editing = { track, lines: null };
    this.els.title.textContent = `Lyrics for “${track.title}”`;
    this.els.reset.hidden = !this.of(track);
    const { lines, text } = this.ctx.lyrics;
    this.show(lines.length ? lines.map(({ t, text }) => ({ t, text })) : null, text);
    this.ctx.openModal('wordsModal');
    this.els.box.scrollTop = 0;
    // On a phone the keyboard would cover half the text right away.
    if (!this.ctx.mobile()) setTimeout(() => this.els.box.focus({ preventScroll: true }), 50);
  }

  show(lines, text) {
    this.editing.lines = lines;
    this.els.box.value = lines ? lines.map((l) => l.text).join('\n') : text;
    this.els.box.setSelectionRange(0, 0);
    this.els.hint.textContent = lines
      ? 'Fix the words and the timing stays. Or paste other lyrics over them.'
      : 'Type or paste the lyrics, or load a file. With “Set timing” they follow the song.';
  }

  /** Keeps what is in the box; returns the song, or null when there is nothing to keep. */
  saveEdit() {
    if (!this.editing) return null;
    const { track, lines } = this.editing;
    const raw = this.els.box.value;
    let entry = entryOf(raw);
    if (!entry) {
      this.ctx.toast('There are no lyrics to save yet', 'error', { id: 'words' });
      return null;
    }
    delete entry.by; // someone read it, so it's no longer a guess
    if (lines && !parseLrc(raw).length) {
      const timed = retime(lines, tidy(raw).split('\n'));
      if (timed) entry = { text: toLrc(timed) };
    }
    this.ctx.openModal('wordsModal', false);
    this.set(track, entry);
    this.ctx.toast('Lyrics saved', 'ok', { id: 'words' });
    return track;
  }

  closed() {
    this.editing = null;
  }

  // ---------------------------------------------------------------- timing: a tap at the start of every line

  startTiming(track) {
    if (this.ctx.currentTrack() !== track) return;
    const own = this.of(track);
    const texts = (parseLrc(own.text).length ? parseLrc(own.text).map((l) => l.text) : own.text.split('\n')).filter(Boolean);
    if (!texts.length) return;
    this.timing = { track, lines: texts.map((text) => ({ t: Infinity, text })), at: 0 };
    this.ctx.lyrics.set({ lines: this.timing.lines });
    this.showBar(true);
    this.ctx.restart();
  }

  showBar(on) {
    this.els.bar.hidden = !on;
    this.els.view.classList.toggle('timing', on);
    if (on) this.els.count.textContent = `${this.timing.at} / ${this.timing.lines.length}`;
  }

  tap() {
    const job = this.timing;
    if (!job || job.at >= job.lines.length) return;
    // A tap comes a moment after the line is heard.
    const before = job.at ? job.lines[job.at - 1].t + 0.05 : 0;
    job.lines[job.at++].t = Math.max(before, this.ctx.pos() - 0.2);
    this.ctx.lyrics.update(this.ctx.pos(), true);
    this.showBar(true);
    if (job.at === job.lines.length) this.finishTiming();
  }

  /** Takes the last tap back and plays that bit again. */
  undo() {
    const job = this.timing;
    if (!job?.at) return;
    job.lines[--job.at].t = Infinity;
    this.showBar(true);
    this.ctx.seekTo(Math.max(0, job.at ? job.lines[job.at - 1].t : 0));
  }

  finishTiming() {
    const { track, lines, at } = this.timing;
    this.timing = null;
    this.showBar(false);
    if (at < lines.length) {
      // The song ended first: the rest shares what was left of it.
      const from = lines[at - 1].t, left = Math.max(lines.length - at, this.ctx.length(track) - from);
      for (let i = at; i < lines.length; i++) lines[i].t = from + (left * (i - at + 1)) / (lines.length - at + 1);
    }
    this.set(track, { text: toLrc(lines) });
    this.ctx.toast('Done! The lyrics follow the song now', 'ok', { id: 'words' });
  }

  stopTiming(quiet = false) {
    if (!this.timing) return;
    this.timing = null;
    this.showBar(false);
    this.ctx.changed();
    if (!quiet) this.ctx.toast('Timing stopped, nothing was changed', 'info', { id: 'words' });
  }

  /** Another song is on. Running into the end of the song counts as finished. */
  songChanged(track) {
    if (!this.timing || this.timing.track === track) return;
    if (this.timing.at > this.timing.lines.length / 2) this.finishTiming();
    else this.stopTiming();
  }

  /** Keys while timing. True when the key was used. */
  key(e) {
    if (!this.timing) return false;
    if (e.key === ' ') {
      if (!e.repeat) this.tap();
    } else if (e.key === 'Backspace') this.undo();
    else if (e.key === 'Escape') this.stopTiming();
    else return false;
    e.preventDefault();
    return true;
  }

  // ---------------------------------------------------------------- files

  /** The system's file chooser. */
  pick(multiple) {
    return new Promise((resolve) => {
      const input = Object.assign(document.createElement('input'), { type: 'file', multiple });
      if (!this.ctx.mobile()) input.accept = '.lrc,.txt'; // Android doesn't know .lrc and would grey it out
      input.style.display = 'none';
      input.addEventListener('change', () => (resolve([...input.files]), input.remove()));
      input.addEventListener('cancel', () => (resolve([]), input.remove()));
      document.body.append(input); // WebKit forgets it otherwise
      input.click();
    });
  }

  async addFromDisk() {
    const files = await this.pick(true);
    if (files.length) this.addFiles(files);
  }

  /** Files are matched to songs by name: "Artist - Title.lrc", like songs saved from Plouk. */
  async addFiles(files) {
    const { toast } = this.ctx;
    const byName = new Map(), byTitle = new Map();
    for (const t of this.ctx.tracks()) {
      byName.set(nameOf(t), t);
      const short = plainName(`${t.artist.split(',')[0]} - ${t.title}`);
      if (!byName.has(short)) byName.set(short, t);
      const title = plainName(t.title), seen = byTitle.get(title);
      byTitle.set(title, seen === undefined || (seen && nameOf(seen) === nameOf(t)) ? t : null); // null: more than one song is called that
    }
    let added = 0, kept = 0;
    const lost = [], empty = [];
    for (const file of files) {
      const stem = file.name.replace(/\.[^.]+$/, '');
      const raw = file.size < 1e6 && /\.(lrc|txt)$/i.test(file.name) ? await readText(file).catch(() => '') : '';
      const entry = entryOf(raw);
      if (!entry) {
        empty.push(stem);
        continue;
      }
      const tag = (name) => raw.match(new RegExp(`^\\s*\\[${name}:([^\\]]+)\\]`, 'im'))?.[1].trim();
      const names = [stem, stem.replace(/\s*\(\d+\)$/, ''), tag('ti') && `${tag('ar') || ''} - ${tag('ti')}`].filter(Boolean).map(plainName);
      const track = names.map((n) => byName.get(n)).find(Boolean) || names.map((n) => byTitle.get(n)).find(Boolean);
      if (!track) {
        lost.push({ stem, entry });
        continue;
      }
      const old = this.of(track);
      if (entry.by && old && !old.by) {
        kept++; // your own words are never replaced by a guess
        continue;
      }
      this.all[nameOf(track)] = entry;
      added++;
    }
    if (added) {
      this.save();
      this.ctx.changed();
    }
    if (files.length === 1 && lost.length && this.ctx.currentTrack()) {
      return toast(`“${lost[0].stem}” isn't a song in your library`, 'info', {
        id: 'words', ttl: 9000,
        action: { label: 'Use for this song', run: () => (this.set(this.ctx.currentTrack(), lost[0].entry), toast('Lyrics added', 'ok', { id: 'words' })) },
      });
    }
    const notes = [
      kept && `${kept} kept as you wrote ${kept === 1 ? 'it' : 'them'}`,
      lost.length && `no song found for ${lost.length === 1 ? `“${lost[0].stem}”` : `${lost.length} files`}`,
      empty.length && `no lyrics in ${empty.length === 1 ? `“${empty[0]}”` : `${empty.length} files`}`,
    ].filter(Boolean).join(', ');
    const main = added ? `Lyrics added to ${added} song${added === 1 ? '' : 's'}` : 'No lyrics were added';
    toast(notes ? `${main} (${notes})` : main, added ? 'ok' : 'error', { id: 'words', ttl: notes ? 8000 : 4000 });
  }
}
