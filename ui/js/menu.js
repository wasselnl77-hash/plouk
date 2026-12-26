// The right-click menu for songs, playlists and search results: one element, filled on the spot.
// Items: { label, action, danger, disabled, checked } or '-'.

import { clamp } from './motion.js';

const CHECK = '<svg viewBox="0 0 16 16" width="13" height="13"><path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';

export class ContextMenu {
  constructor(el, frame) {
    this.el = el;
    this.frame = frame;
    this.items = [];
    this.at = [0, 0, false];
    el.addEventListener('click', (e) => {
      const btn = e.target.closest('.mi');
      if (!btn) return;
      const item = this.items[+btn.dataset.n];
      this.close();
      item.action();
    });
    el.addEventListener('contextmenu', (e) => e.preventDefault());
    document.addEventListener('pointerdown', (e) => !el.contains(e.target) && this.close());
    window.addEventListener('blur', () => this.close());
    window.addEventListener('keydown', (e) => {
      if (!this.isOpen || e.key !== 'Escape') return;
      e.stopImmediatePropagation(); // only the menu closes, not the dialog under it
      this.close();
    }, true);
  }

  get isOpen() {
    return this.el.classList.contains('open');
  }

  /** Opens at (x, y), or in the place of the previous one when they are left out (a second step). */
  open({ title, items, x = this.at[0], y = this.at[1], touch = this.at[2] }) {
    this.at = [x, y, touch];
    this.items = items;
    this.el.innerHTML = '<div class="ctx-title"></div><div class="ctx-items"></div>';
    this.el.firstChild.textContent = title;
    const list = this.el.lastChild;
    items.forEach((item, n) => {
      if (item === '-') return list.insertAdjacentHTML('beforeend', '<div class="msep"></div>');
      const btn = document.createElement('button');
      btn.className = `mi${item.danger ? ' danger' : ''}${item.disabled ? ' disabled' : ''}`;
      btn.dataset.n = n;
      btn.setAttribute('role', 'menuitem');
      btn.disabled = !!item.disabled;
      btn.innerHTML = `<span class="lbl"></span>${item.checked ? `<span class="check">${CHECK}</span>` : ''}`;
      btn.firstChild.textContent = item.label;
      list.append(btn);
    });
    this.el.classList.add('open');
    this.el.setAttribute('aria-hidden', 'false');
    const f = this.frame.getBoundingClientRect();
    const w = this.el.offsetWidth, h = this.el.offsetHeight;
    // A finger covers what is under it: open above it instead.
    this.el.style.left = `${clamp(x - f.left - (touch ? w / 2 : 0), 8, f.width - w - 8)}px`;
    this.el.style.top = `${clamp(y - f.top - (touch ? h + 28 : 0), 8, Math.max(8, f.height - h - 8))}px`;
  }

  close() {
    this.el.classList.remove('open');
    this.el.setAttribute('aria-hidden', 'true');
  }
}

/** Calls open(x, y, isTouch) on a right-click, or a press-and-hold on a touch screen. */
export function onMenuGesture(el, open) {
  let type = 'mouse';
  el.addEventListener('pointerdown', (e) => (type = e.pointerType), true);
  el.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    open(e, e.clientX, e.clientY, type !== 'mouse');
  });
}
