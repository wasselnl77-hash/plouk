// The record's grooves and shine as two ready-made pictures. The CSS gradients in styles.css look the
// same, but WebKitGTK works them out again whenever the record is redrawn (every new song), which
// takes a small graphics chip around 150 ms.

const EDGE = Math.SQRT1_2; // CSS measures `circle` gradients to the corner of the box

function sheet(size) {
  const c = document.createElement('canvas');
  c.width = c.height = size;
  const g = c.getContext('2d');
  g.beginPath();
  g.arc(size / 2, size / 2, size / 2, 0, 7);
  g.clip();
  return [c, g];
}

function radial(g, size, stops) {
  const f = g.createRadialGradient(size / 2, size / 2, 0, size / 2, size / 2, size * EDGE);
  stops.forEach(([at, color]) => f.addColorStop(at / 100, color));
  g.fillStyle = f;
  g.fillRect(0, 0, size, size);
}

function conic(g, size, from, stops) {
  const f = g.createConicGradient(((from - 90) * Math.PI) / 180, size / 2, size / 2);
  stops.forEach(([deg, a]) => f.addColorStop(deg / 360, `rgba(255,255,255,${a})`));
  g.fillStyle = f;
  g.fillRect(0, 0, size, size);
}

function cutHole(g, size, a, b) {
  g.globalCompositeOperation = 'destination-in';
  radial(g, size, [[0, 'transparent'], [a, 'transparent'], [b, '#000'], [100, '#000']]);
}

function grooves(size, px) {
  const [c, g] = sheet(size);
  radial(g, size, [[0, '#131316'], [55, '#0a0a0c'], [95.5, '#141417'], [97.5, '#222228'], [100, '#0b0b0d']]);
  g.lineWidth = px;
  for (let r = 0.5; r < size / 2 / px; r += 1) {
    const a = [0.04, 0.008, 0.02, 0][Math.floor(r) % 4];
    if (!a) continue;
    g.strokeStyle = `rgba(255,255,255,${a})`;
    g.beginPath();
    g.arc(size / 2, size / 2, r * px, 0, 7);
    g.stroke();
  }
  const clear = 'rgba(255,255,255,0)';
  radial(g, size, [[0, clear], [38.5, clear], [39, 'rgba(255,255,255,.025)'], [40.5, clear], [100, clear]]);
  for (const [at, dark] of [[84.6, 0.55], [71.6, 0.6], [57.2, 0.6]]) {
    radial(g, size, [[0, 'rgba(0,0,0,0)'], [at, 'rgba(0,0,0,0)'], [at + 0.4, `rgba(0,0,0,${dark})`], [at + 0.9, 'rgba(0,0,0,0)'], [100, 'rgba(0,0,0,0)']]);
    // On its own: a canvas mixes black into white through grey, which showed as a bright ring.
    radial(g, size, [[0, clear], [at + 0.6, clear], [at + 0.9, 'rgba(255,255,255,.03)'], [at + 1.4, clear], [100, clear]]);
  }
  const [t, h] = sheet(size); // the uneven texture that makes the turning visible
  conic(h, size, 0, [[0, 0.03], [32.4, 0], [79.2, 0.012], [133.2, 0], [219.6, 0.025], [266.4, 0], [316.8, 0.01], [360, 0.03]]);
  cutHole(h, size, 37, 38);
  g.drawImage(t, 0, 0);
  return c;
}

function sheen(size) {
  const [c, g] = sheet(size);
  conic(g, size, 205, [[0, 0], [16, 0.11], [30, 0.02], [42, 0], [180, 0], [196, 0.07], [222, 0], [360, 0]]);
  conic(g, size, 120, [[0, 0], [25, 0.06], [50, 0], [180, 0], [210, 0.04], [240, 0], [360, 0]]);
  cutHole(g, size, 33.5, 35);
  return c;
}

const toUrl = (c) => new Promise((r) => c.toBlob((b) => r(b && URL.createObjectURL(b)), 'image/png'));

/** Draws both at the record's real size, again after a resize. */
export function bakeVinyl(root, slot) {
  let size = 0;
  let timer = 0;
  let old = [];
  const bake = async () => {
    const px = devicePixelRatio || 1;
    const want = Math.round(slot.clientWidth * px);
    if (!want || want === size) return;
    size = want;
    const urls = await Promise.all([toUrl(grooves(want, px)), toUrl(sheen(want))]).catch(() => []);
    if (want !== size || !urls[0] || !urls[1]) return urls.forEach((u) => u && URL.revokeObjectURL(u));
    await Promise.all(urls.map((u) => Object.assign(new Image(), { src: u }).decode().catch(() => {})));
    root.style.setProperty('--vinyl', `url("${urls[0]}")`);
    root.style.setProperty('--vinyl-sheen', `url("${urls[1]}")`);
    root.classList.add('baked');
    const gone = old;
    old = urls;
    setTimeout(() => gone.forEach((u) => URL.revokeObjectURL(u)), 2000);
  };
  bake();
  new ResizeObserver(() => {
    clearTimeout(timer);
    timer = setTimeout(bake, 250);
  }).observe(slot);
}
