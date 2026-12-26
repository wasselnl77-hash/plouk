// Your own playlists, liked songs, and what can be done with a playlist on the shelf.
//
// An own playlist is an ordinary collection (kind 'own', id 'own:<key>') whose songs are copies, so
// playing, shuffling, moving and removing work exactly as they do for one that came from a link.
// A song is recognised by where it came from (`orig`, or `id` if it was never corrected), which
// stays the same when another version is picked for it.

const LIKED = 'own:liked';
const FOUND = 'own:found';

// Covers for lists that have none. No single quotes: these end up inside url('…').
const cover = (shape) =>
  'data:image/svg+xml,' +
  encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96"><rect width="96" height="96" fill="#17171c"/><g fill="none" stroke="#f2f2f4" stroke-width="4" stroke-linecap="round" stroke-linejoin="round">${shape}</g></svg>`);
const COVERS = {
  liked: cover('<path fill="#f2f2f4" d="M48 69 29.500 50.500a11.500 11.500 0 0 1 16.300-16.300L48 36.400l2.200-2.200a11.500 11.500 0 0 1 16.300 16.300z"/>'),
  found: cover('<circle cx="44" cy="44" r="15"/><path d="m55 55 13 13"/>'),
  empty: cover('<circle cx="48" cy="48" r="21"/><circle cx="48" cy="48" r="4"/>'),
};

const keyOf = (t) => t.orig || t.id;
const songs = (n) => `${n} song${n === 1 ? '' : 's'}`;

export class Library {
  /** ctx: what the player offers, see where main.js creates this. */
  constructor(ctx) {
    this.ctx = ctx;
  }

  get all() {
    return this.ctx.S.library;
  }

  own(id) {
    return this.all.find((c) => c.id === id);
  }

  make(name, id = `own:${this.ctx.newKey()}`, art = COVERS.empty) {
    const col = { id, kind: 'own', name, subtitle: '', cover: art, url: null, tracks: [], addedAt: Date.now() };
    this.all.unshift(col);
    return col;
  }

  // ---------------------------------------------------------------- likes

  isLiked(track) {
    const key = track && keyOf(track);
    return !!track && !!this.own(LIKED)?.tracks.some((t) => keyOf(t) === key && !t.unliked && !t.guest);
  }

  /** Taking the heart off the song that plays from the Liked list leaves it there until the list is
   *  left, so the music doesn't stop (see `tidy`). */
  toggleLike(track) {
    if (!track) return;
    const liked = this.own(LIKED) || this.make('Liked songs', LIKED, COVERS.liked);
    const at = liked.tracks.findIndex((t) => !t.guest && keyOf(t) === keyOf(track));
    const on = at < 0 || !!liked.tracks[at].unliked;
    if (on && at >= 0) delete liked.tracks[at].unliked;
    else if (on) this.put(liked, track, 0);
    else if (liked.tracks[at] === this.ctx.currentTrack()) liked.tracks[at].unliked = true;
    else this.drop(liked, at);
    this.ctx.renderShelf();
    this.ctx.save();
    this.ctx.toast(on ? 'Added to Liked songs' : 'Removed from Liked songs', 'info', { id: 'like' });
  }

  /** A playlist is being left: songs that were only visiting ("Play next" from the search) and ones
   *  that lost their heart while playing go now. */
  tidy(col) {
    if (!col.tracks.some((t) => t.unliked || t.guest)) return;
    const key = col.tracks[col.lastIndex]?.k;
    col.tracks = col.tracks.filter((t) => !t.unliked && !t.guest);
    col.lastIndex = Math.max(0, col.tracks.findIndex((t) => t.k === key));
  }

  // ---------------------------------------------------------------- songs in and out

  put(col, track, at = col.tracks.length) {
    const { unliked, guest, ...copy } = track;
    const mine = { ...copy, k: this.ctx.newKey() };
    col.tracks.splice(at, 0, mine);
    if (col.cover === COVERS.empty) {
      this.ctx.artFor(track, false).then((art) => {
        if (!art || col.cover !== COVERS.empty) return;
        col.cover = art;
        this.ctx.renderShelf();
        this.redraw(col);
        this.ctx.save();
      });
    }
    this.redraw(col);
    return mine;
  }

  drop(col, at) {
    col.tracks.splice(at, 1);
    this.redraw(col);
  }

  /** The list on screen changed under the player. */
  redraw(col) {
    if (col.id === this.ctx.S.currentId) this.ctx.afterEdit(col, this.ctx.currentTrack()?.k ?? null);
  }

  add(col, track) {
    if (col.tracks.some((t) => keyOf(t) === keyOf(track) && !t.unliked && !t.guest)) return this.ctx.toast(`Already in “${col.name}”`, 'info', { id: 'add' });
    if (col.id === LIKED) return this.toggleLike(track);
    this.put(col, track);
    this.ctx.renderShelf();
    this.ctx.save();
    this.ctx.toast(`Added to “${col.name}”`, 'info', { id: 'add' });
  }

  async create(track) {
    const name = await this.ctx.askName('New playlist', '');
    if (!name) return;
    const col = this.make(name);
    if (track) return this.add(col, track);
    this.ctx.renderShelf(col.id);
    this.ctx.save();
    this.ctx.toast(`“${name}” is on your shelf`, 'info', { id: 'add' });
  }

  /** Second step of a song's menu: which playlist? */
  chooseList(track) {
    const lists = this.all.filter((c) => c.kind === 'own' && c.id !== LIKED && c.id !== FOUND);
    this.ctx.menu.open({
      title: `Add “${track.title}” to`,
      items: [
        { label: 'New playlist…', action: () => this.create(track) },
        { label: 'Liked songs', checked: this.isLiked(track), action: () => !this.isLiked(track) && this.toggleLike(track) },
        ...(lists.length ? ['-'] : []),
        ...lists.map((c) => ({ label: c.name, checked: c.tracks.some((t) => keyOf(t) === keyOf(track)), action: () => this.add(c, track) })),
      ],
    });
  }

  /** Plays a search result. They collect in a list of their own, newest first. */
  playFound(track) {
    const col = this.own(FOUND) || this.make('Found in search', FOUND, COVERS.found);
    let i = col.tracks.findIndex((t) => keyOf(t) === keyOf(track));
    if (i < 0) {
      this.put(col, track, 0);
      i = 0;
    }
    this.ctx.renderShelf();
    this.ctx.play(col, i);
  }

  // ---------------------------------------------------------------- playlists on the shelf

  openShelfMenu(col, x, y, touch) {
    const linked = col.url && col.tracks.length && col.kind !== 'tracks';
    this.ctx.menu.open({
      x, y, touch,
      title: col.name,
      items: [
        { label: 'Rename…', action: () => this.rename(col) },
        ...(linked ? [{ label: 'Check for new songs', action: () => this.refresh(col) }] : []),
        { label: 'New playlist…', action: () => this.create() },
        '-',
        { label: 'Remove from library', danger: true, action: () => this.ctx.removeCollection(col.id, { undo: true }) },
      ],
    });
  }

  async rename(col) {
    const name = await this.ctx.askName('Rename playlist', col.name);
    if (!name || name === col.name) return;
    col.name = name;
    col.renamed = true; // a refresh or a new drop of the same link keeps it
    this.ctx.renderShelf();
    this.ctx.renamed(col);
    this.ctx.save();
  }

  /** Adds what is new behind the link. Songs you removed stay away, and nothing else moves. */
  async refresh(col) {
    const id = `refresh:${col.id}`;
    this.ctx.toast(`Checking “${col.name}”…`, 'info', { id, sticky: true });
    let latest;
    try {
      latest = await this.ctx.invoke('fetch_collection', { input: col.url });
    } catch (e) {
      return this.ctx.toast(String(e), 'error', { id });
    }
    if (!this.all.includes(col)) return this.ctx.toast('That playlist was removed', 'info', { id });
    const known = new Set([...col.tracks.filter((t) => !t.guest).map(keyOf), ...(col.gone || [])]);
    const fresh = latest.tracks.filter((t) => !known.has(t.id) && known.add(t.id));
    fresh.forEach((t) => col.tracks.push({ ...t, k: this.ctx.newKey() }));
    if (fresh.length) {
      this.redraw(col);
      this.ctx.renderShelf();
      this.ctx.save();
    }
    this.ctx.toast(fresh.length ? `${songs(fresh.length)} added to “${col.name}”` : `Nothing new in “${col.name}”`, 'info', { id });
  }

  /** The same link was dropped again: keep the name and the versions picked before. */
  carryOver(old, col) {
    if (old.renamed) Object.assign(col, { name: old.name, renamed: true });
    const picked = new Map(old.tracks.filter((t) => t.orig).map((t) => [t.orig, t]));
    col.tracks = col.tracks.map((t) => picked.get(t.id) || t);
  }

  /** A song was removed from (or put back into) a playlist that can be checked for new songs. */
  removed(col, track, gone = true) {
    if (!col.url || track.guest) return;
    const rest = (col.gone || []).filter((k) => k !== keyOf(track));
    col.gone = gone ? [...rest, keyOf(track)] : rest;
  }

  // ---------------------------------------------------------------- "wrong song?"

  /** From now on this song plays the picked upload, in every playlist it is in. */
  async useVersion(track, pick) {
    if (pick.id === track.id) return this.ctx.toast("That's the one it already plays", 'info', { id: 'version' });
    const key = keyOf(track);
    const art = await this.ctx.artFor(track, false);
    for (const col of this.all) {
      let hit = false;
      for (const t of col.tracks) {
        if (keyOf(t) !== key) continue;
        hit = true;
        Object.assign(t, { orig: key, id: pick.id, ytId: pick.ytId, durationMs: pick.durationMs || t.durationMs, art: t.art || art });
      }
      if (hit) this.redraw(col);
    }
    this.ctx.save();
    this.ctx.toast(`“${track.title}” now plays the version you picked`, 'ok', { id: 'version' });
    const now = this.ctx.currentTrack();
    if (now && keyOf(now) === key) this.ctx.replay();
  }
}
