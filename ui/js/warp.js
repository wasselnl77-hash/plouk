// The options transition: the interface warps out of the way. The middle bulges
// and bends outward while a radial zoom blur streaks everything from the centre,
// and the options panel comes through it. Plouk snapshots its own window (Rust)
// and warps that image on the GPU; without a snapshot it falls back to CSS.
// The record keeps turning inside the snapshot (the shader rotates its circle by
// however far the real one has turned, leaving the tonearm alone), so when the
// options close it lines up with the live record again.

import { invoke } from './api.js';
import { tween, ease } from './motion.js';

const VERT = `
attribute vec2 a;
varying vec2 vUv;
void main() { vUv = a * 0.5 + 0.5; gl_Position = vec4(a, 0.0, 1.0); }`;

const FRAG = `
precision highp float;
uniform sampler2D uTex;
uniform vec2 uRes;
uniform float uAmt, uTime, uOpaque, uSamples;
uniform vec3 uDisc;   // record centre and radius (x in aspect units, y up)
uniform float uSpin;  // how far the record has turned since the snapshot (radians, clockwise)
uniform vec2 uArm[6]; // tonearm and its shadow: two 3-point polylines, same units
uniform vec2 uArmW;   // their half widths
uniform vec2 uTurn;   // cos and sin of uSpin
varying vec2 vUv;

float segDist(vec2 p, vec2 a, vec2 b) {
  vec2 ab = b - a;
  float t = clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0);
  return length(p - a - ab * t);
}

/** Distance to the tonearm or its shadow; 0 and below is on it. */
float armDist(vec2 q) {
  return min(min(segDist(q, uArm[0], uArm[1]), segDist(q, uArm[1], uArm[2])) - uArmW.x,
             min(segDist(q, uArm[3], uArm[4]), segDist(q, uArm[4], uArm[5])) - uArmW.y);
}

float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }

vec4 snap(vec2 uv) {
  if (uSpin != 0.0) {
    float asp = uRes.x / uRes.y;
    vec2 q = vec2(uv.x * asp, uv.y);
    vec2 rel = q - uDisc.xy;
    if (dot(rel, rel) < uDisc.z * uDisc.z) {
      if (armDist(q) > 0.0) {
        rel = vec2(uTurn.x * rel.x - uTurn.y * rel.y, uTurn.y * rel.x + uTurn.x * rel.y);
        // Where the turned record would show the arm's picture, take the vinyl from across the centre.
        if (armDist(uDisc.xy + rel) <= 0.0) rel = -rel;
        q = uDisc.xy + rel;
        uv = vec2(q.x / asp, q.y);
      }
    }
  }
  vec4 c = texture2D(uTex, vec2(uv.x, 1.0 - uv.y)).bgra;
  c.a = mix(c.a, 1.0, uOpaque);
  float inside = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0);
  return c * inside;
}

void main() {
  float asp = uRes.x / uRes.y;
  vec2 d = vec2((vUv.x - 0.5) * asp, vUv.y - 0.5);
  float r = length(d);
  float a = uAmt;

  // Bending: the centre bulges and shoves everything outward, with a soft twist.
  float bulge = a * 0.46 * exp(-r * r * 2.4);
  float twist = a * (0.28 * exp(-r * r * 3.0) + 0.015 * sin(uTime * 0.9));
  float cs = cos(twist), sn = sin(twist);
  vec2 bent = vec2(cs * d.x - sn * d.y, sn * d.x + cs * d.y) * (1.0 - bulge);

  // Radial zoom blur toward the centre, stronger farther out. Each pixel starts
  // at a random offset so the samples melt into a smooth streak, not copies.
  float spread = a * (0.03 + 0.26 * r);
  float jitter = hash(gl_FragCoord.xy);
  vec4 acc = vec4(0.0);
  float wsum = 0.0;
  for (int i = 0; i < 28; i++) {
    if (float(i) >= uSamples) break; // short streaks need fewer steps
    float t = (float(i) + jitter) / uSamples;
    float w = 1.0 - 0.65 * t;
    vec2 p = bent * (1.0 - spread * t);
    acc += snap(vec2(p.x / asp + 0.5, p.y + 0.5)) * w;
    wsum += w;
  }
  vec4 col = acc / wsum;

  // A little colour fringing on the streaks.
  float ca = a * 0.009 * r;
  vec2 pr = bent * (1.0 + ca), pb = bent * (1.0 - ca);
  col.r = mix(col.r, snap(vec2(pr.x / asp + 0.5, pr.y + 0.5)).r, 0.2 * a);
  col.b = mix(col.b, snap(vec2(pb.x / asp + 0.5, pb.y + 0.5)).b, 0.2 * a);

  // Dim as it warps so the panel stands out.
  col.rgb *= 1.0 - a * (0.38 + 0.18 * smoothstep(0.2, 0.9, r));
  gl_FragColor = col;
}`;

const PIECES = ['.titlebar', '.sidebar', '.stage', '.panel'];
const reduced = matchMedia('(prefers-reduced-motion: reduce)');
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

export class Warp {
  constructor(canvas, ambient) {
    this.canvas = canvas;
    this.ambient = ambient;
    this.amt = 0;
    this.live = false;
    this.t0 = performance.now();
    try {
      const gl = (this.gl = canvas.getContext('webgl', { premultipliedAlpha: true, alpha: true, antialias: false }));
      const sh = (type, src) => {
        const s = gl.createShader(type);
        gl.shaderSource(s, src);
        gl.compileShader(s);
        if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
        return s;
      };
      const p = gl.createProgram();
      gl.attachShader(p, sh(gl.VERTEX_SHADER, VERT));
      gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FRAG));
      gl.linkProgram(p);
      gl.useProgram(p);
      gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
      const loc = gl.getAttribLocation(p, 'a');
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
      this.u = Object.fromEntries(
        ['uTex', 'uRes', 'uAmt', 'uTime', 'uOpaque', 'uDisc', 'uSpin', 'uArm', 'uArmW', 'uTurn', 'uSamples'].map((n) => [n, gl.getUniformLocation(p, n)])
      );
      this.tex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, this.tex);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.uniform1i(this.u.uTex, 0);
    } catch (e) {
      console.warn('[plouk] warp renderer unavailable', e);
      this.gl = null;
    }
  }

  /** Snapshot of the window as a texture; false if this platform can't do it. */
  async snapshot() {
    if (!this.gl) return false;
    // Let a closing menu finish fading so it isn't frozen into the picture.
    for (let i = 0; i < 10 && document.querySelector('.dropdown.open'); i++) await wait(30);
    try {
      const angleBefore = this.turntable?.angle ?? 0;
      const buf = await invoke('capture_window');
      this.measureRecord(angleBefore);
      if (!(buf instanceof ArrayBuffer) || buf.byteLength < 12) return false;
      const head = new DataView(buf, 0, 12);
      const w = head.getUint32(0, true);
      const h = head.getUint32(4, true);
      const depth = head.getUint32(8, true);
      const gl = this.gl;
      gl.bindTexture(gl.TEXTURE_2D, this.tex);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(buf, 12, w * h * 4));
      gl.uniform1f(this.u.uOpaque, depth === 32 ? 0 : 1);
      // Size the drawing buffer now, before the first frame, not during the move (see draw()).
      this.size(false);
      return true;
    } catch (e) {
      console.info('[plouk] no window snapshot, using the CSS warp:', e);
      return false;
    }
  }

  /** Where the record and tonearm are in the snapshot, so the shader can keep the record turning. */
  measureRecord(angleBefore) {
    const tt = this.turntable;
    const slot = document.getElementById('recordSlot')?.getBoundingClientRect();
    const arm = document.getElementById('arm');
    const shadow = document.getElementById('armShadow');
    if (!tt || !slot || !slot.width || !arm?.getScreenCTM()) {
      this.recordAngle = null;
      return;
    }
    // The capture happened somewhere between these two moments; split the difference.
    let after = tt.angle;
    if (after < angleBefore) after += 360;
    this.recordAngle = (angleBefore + after) / 2;
    const W = innerWidth, H = innerHeight, asp = W / H;
    const uv = (x, y) => [(x / W) * asp, 1 - y / H];
    const gl = this.gl;
    gl.uniform3f(this.u.uDisc, ...uv(slot.left + slot.width / 2, slot.top + slot.height / 2), (slot.width / 2 / H) * 0.995);
    const line = (el) => {
      const m = el.getScreenCTM();
      return [[0, -10], [0, 640], [-48, 760]].flatMap(([x, y]) => {
        const p = new DOMPoint(x, y).matrixTransform(m);
        return uv(p.x, p.y);
      });
    };
    gl.uniform2fv(this.u.uArm, new Float32Array([...line(arm), ...line(shadow)]));
    const unit = Math.hypot(arm.getScreenCTM().a, arm.getScreenCTM().b) / H; // one arm unit, in screen heights
    gl.uniform2f(this.u.uArmW, 40 * unit, 46 * unit);
  }

  /** Drops the window snapshot and shrinks the canvas, so nothing big stays in memory while closed. */
  release() {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    this.canvas.width = this.canvas.height = 1;
  }

  /** Sets the drawing buffer size. Resizing reallocates it, so this only runs when the size really changes. */
  size(half) {
    const c = this.canvas;
    const dpr = (devicePixelRatio || 1) * (half ? 0.5 : 1);
    const w = Math.round(c.clientWidth * dpr);
    const h = Math.round(c.clientHeight * dpr);
    if (c.width !== w || c.height !== h) {
      c.width = w;
      c.height = h;
    }
    return [w, h];
  }

  draw() {
    const gl = this.gl;
    // 28 blur samples per pixel is a lot for small GPUs. Once the picture is visibly blurred,
    // half resolution scaled up looks the same at a quarter of the work. While closing it stays
    // at half: flipping back to full size as the picture settles reallocated the buffer mid-move.
    const [w, h] = this.size(this.closing || this.amt > 0.15);
    gl.viewport(0, 0, w, h);
    gl.uniform2f(this.u.uRes, w, h);
    gl.uniform1f(this.u.uAmt, this.amt);
    gl.uniform1f(this.u.uTime, (performance.now() - this.t0) / 1000);
    const spin = this.recordAngle == null ? 0 : (((this.turntable.angle - this.recordAngle) % 360) + 360) % 360;
    const turn = (spin * Math.PI) / 180;
    gl.uniform1f(this.u.uSpin, turn);
    gl.uniform2f(this.u.uTurn, Math.cos(turn), Math.sin(turn));
    gl.uniform1f(this.u.uSamples, Math.min(20, Math.ceil(5 + this.amt * 40)));
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  run() {
    let frame = 0;
    const loop = () => {
      if (!this.live) return;
      // Full rate while moving; held open, half rate while the record turns, a third otherwise.
      const turning = this.recordAngle != null && this.turntable.omega > 1;
      if (this.moving || frame++ % (turning ? 2 : 3) === 0) this.draw();
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }

  async animateTo(target, ms, easing) {
    this.amtTween?.cancel();
    this.moving = true;
    this.amtTween = tween(this.amt, target, ms, easing, (v) => (this.amt = v));
    const done = await this.amtTween;
    if (done) this.moving = false;
    return done;
  }

  async open(card, reveal = []) {
    if (this.simple || reduced.matches) {
      this.mode = 'fade';
      card.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200, easing: 'ease-out', fill: 'forwards' });
      return;
    }
    this.mode = (await this.snapshot()) ? 'gpu' : 'css';
    if (this.mode === 'gpu') {
      clearTimeout(this.releaseTimer); // reopened before the last close finished: keep the buffer
      this.closing = false;
      this.amt = 0;
      this.live = true;
      this.draw();
      this.canvas.classList.add('on');
      this.ambient.paused = true;
      this.run();
      this.animateTo(1, 760, ease.inOutCubic);
    } else {
      this.cssWarp(true);
    }

    const emerge = card.animate(
      [
        { opacity: 0, transform: 'scale(.7)' },
        { opacity: 1, transform: 'scale(1.025)', offset: 0.65 },
        { opacity: 1, transform: 'scale(1)' },
      ],
      { duration: 720, delay: 240, easing: 'cubic-bezier(.2,.8,.2,1)', fill: 'forwards' }
    );
    // The rows used to sharpen from a blur too, but a dozen of those at once ate into the warp's frames.
    reveal.forEach((el, i) =>
      el.animate([{ opacity: 0, transform: 'translateY(10px)' }, { opacity: 1, transform: 'none' }], {
        duration: 500,
        delay: 560 + i * 40,
        easing: 'cubic-bezier(.22,1,.36,1)',
        fill: 'backwards',
      })
    );
    this.emerge = emerge;
    await emerge.finished.catch(() => {});
  }

  async close(card) {
    // Undo what open() did, even if the setting changed while the panel was open (lite mode lives in it).
    if (this.mode === 'fade') {
      return card.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 180, easing: 'ease-in', fill: 'forwards' }).finished.catch(() => {});
    }
    this.emerge?.cancel();
    const away = card.animate(
      [
        { opacity: 1, transform: 'scale(1)' },
        { opacity: 0, transform: 'scale(.8)' },
      ],
      { duration: 260, easing: 'cubic-bezier(.5,0,.9,.5)', fill: 'forwards' }
    );
    if (this.mode === 'gpu') {
      this.closing = true;
      const done = await this.animateTo(0, 620, ease.inOutCubic);
      if (!done) return;
      // Hand back to the live interface (it kept running underneath).
      this.ambient.paused = false;
      await this.canvas.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 180, easing: 'ease-out' }).finished.catch(() => {});
      this.canvas.classList.remove('on');
      this.live = false;
      // Freeing the buffer is not urgent, and doing it now lands on the frame the interface returns.
      this.releaseTimer = setTimeout(() => this.release(), 400);
    } else {
      await this.cssWarp(false);
    }
  }

  /**
   * Fallback without a snapshot: each piece zooms out of the centre and fades.
   * Moved from here frame by frame, on purpose. As a CSS transition or a Web Animation the graphics
   * side runs it, and when that ends WebKitGTK now and then shows the whole window enlarged and
   * shifted for one frame.
   */
  async cssWarp(out) {
    this.cssTween?.cancel();
    clearTimeout(this.cssTimer);
    if (out && !this.cssAt) {
      // Measured only while nothing is enlarged. The way back needs the very same centre.
      const app = document.getElementById('app').getBoundingClientRect();
      const cx = app.left + app.width / 2;
      const cy = app.top + app.height / 2;
      this.pieces = PIECES.map((sel) => document.querySelector(sel)).filter(Boolean);
      const rects = this.pieces.map((el) => el.getBoundingClientRect());
      this.pieces.forEach((el, i) => {
        el.style.transformOrigin = `${cx - rects[i].left}px ${cy - rects[i].top}px`;
        el.style.transition = 'none';
        el.style.willChange = 'transform, opacity';
      });
    }
    const set = (v) => {
      this.cssAt = v;
      this.pieces.forEach((el) => {
        el.style.transform = v ? `scale(${(1 + 0.14 * v).toFixed(4)}) rotate(${(1.5 * v).toFixed(3)}deg)` : '';
        el.style.opacity = v ? (1 - 0.78 * v).toFixed(3) : '';
      });
    };
    this.cssTween = tween(this.cssAt || 0, out ? 1 : 0, out ? 700 : 560, ease.inOutCubic, set);
    if (!(await this.cssTween) || out) return;
    // Nothing visible changes any more; let the last frame settle before tidying up.
    this.cssTimer = setTimeout(() => {
      this.pieces.forEach((el) => ['transition', 'transform-origin', 'will-change'].forEach((k) => el.style.removeProperty(k)));
    }, 600);
  }
}
