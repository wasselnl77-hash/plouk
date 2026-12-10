//! Bass and treble, like the two knobs on an old amp: a low shelf at 120 Hz and
//! a high shelf at 6 kHz, each from -12 to +12 dB (the standard RBJ biquads).
//! At 0 dB on both, the samples go straight through and no filter runs.
//!
//! The gains are shared with the engine and followed in small steps, so turning
//! a knob never clicks; the filter memory carries on across the steps.
//!
//! Boosting can push loud masters past full scale, so a boost also lowers the level by half
//! of it, and anything still near full scale is rounded off softly instead of clipping.

use std::{
    sync::{
        atomic::{AtomicU32, Ordering::Relaxed},
        Arc,
    },
    time::Duration,
};

use rodio::{source::SeekError, Source};

const BASS_HZ: f64 = 120.0;
const TREBLE_HZ: f64 = 6000.0;
/// Frames between looking at the knobs and nudging the filters (under a millisecond).
const CHUNK: usize = 32;
/// The most a knob moves per nudge, in dB: the full 24 dB sweep takes about 0.3 s. Small steps
/// matter most when a filter wakes up from nothing, as its memory is empty at that point.
const STEP: f64 = 0.0625;

/// The two knobs, in dB (f32 bits). One of these is shared with every deck.
#[derive(Default)]
pub struct ToneGains {
    pub bass: AtomicU32,
    pub treble: AtomicU32,
}

impl ToneGains {
    pub fn set(&self, bass: f32, treble: f32) {
        self.bass.store(bass.clamp(-12.0, 12.0).to_bits(), Relaxed);
        self.treble.store(treble.clamp(-12.0, 12.0).to_bits(), Relaxed);
    }
    fn get(&self) -> (f64, f64) {
        (f32::from_bits(self.bass.load(Relaxed)) as f64, f32::from_bits(self.treble.load(Relaxed)) as f64)
    }
}

/// How far the level drops to make room for a boost: half of the bigger boost.
fn trim_db(bass: f64, treble: f64) -> f64 {
    -0.5 * bass.max(treble).max(0.0)
}

/// Leaves everything below 0.9 alone and bends the rest smoothly toward 1.0.
fn soft_clip(y: f64) -> f64 {
    const KNEE: f64 = 0.9;
    let a = y.abs();
    if a <= KNEE {
        y
    } else {
        y.signum() * (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh())
    }
}

/// Normalized biquad coefficients: b0, b1, b2, a1, a2.
type Coef = [f64; 5];

const IDENTITY: Coef = [1.0, 0.0, 0.0, 0.0, 0.0];

/// RBJ shelving filter (slope 1). `high` picks the high shelf.
fn shelf(high: bool, hz: f64, db: f64, rate: f64) -> Coef {
    if db == 0.0 {
        return IDENTITY;
    }
    let a = 10f64.powf(db / 40.0);
    let w = 2.0 * std::f64::consts::PI * (hz / rate).min(0.49);
    let (sin, cos) = w.sin_cos();
    let alpha = sin / 2.0 * 2f64.sqrt();
    let k = 2.0 * a.sqrt() * alpha;
    let (b0, b1, b2, a0, a1, a2) = if high {
        (
            a * ((a + 1.0) + (a - 1.0) * cos + k),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - k),
            (a + 1.0) - (a - 1.0) * cos + k,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - k,
        )
    } else {
        (
            a * ((a + 1.0) - (a - 1.0) * cos + k),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - k),
            (a + 1.0) + (a - 1.0) * cos + k,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - k,
        )
    };
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
}

/// One biquad step (transposed direct form II).
#[inline]
fn biquad(c: &Coef, z: &mut [f64; 2], x: f64) -> f64 {
    let y = c[0] * x + z[0];
    z[0] = c[1] * x - c[3] * y + z[1];
    z[1] = c[2] * x - c[4] * y;
    y
}

pub struct Tone<S> {
    inner: S,
    gains: Arc<ToneGains>,
    channels: usize,
    rate: f64,
    /// Where the knobs are now (they follow the shared ones in steps).
    bass: f64,
    treble: f64,
    low: Coef,
    high: Coef,
    /// Filter memory: [channel][low, high][z1, z2].
    state: Vec<[[f64; 2]; 2]>,
    active: bool,
    /// Level trim that pays for a boost (1.0 when nothing is boosted).
    trim: f64,
    /// Samples until the next look at the knobs.
    left: usize,
    ch: usize,
}

impl<S: Source<Item = f32>> Tone<S> {
    pub fn new(inner: S, gains: Arc<ToneGains>) -> Self {
        let channels = inner.channels().max(1) as usize;
        let rate = inner.sample_rate().max(1) as f64;
        // Start right at the knobs, so a new song doesn't sweep in.
        let (bass, treble) = gains.get();
        let mut tone = Self {
            inner,
            gains,
            channels,
            rate,
            bass,
            treble,
            low: IDENTITY,
            high: IDENTITY,
            state: vec![Default::default(); channels],
            active: false,
            trim: 1.0,
            left: 0,
            ch: 0,
        };
        tone.retune();
        tone
    }

    fn retune(&mut self) {
        self.low = shelf(false, BASS_HZ, self.bass, self.rate);
        self.high = shelf(true, TREBLE_HZ, self.treble, self.rate);
        let on = self.bass != 0.0 || self.treble != 0.0;
        if !on {
            // Back to a clean start for the next time the knobs move.
            self.state.iter_mut().for_each(|s| *s = Default::default());
        }
        self.active = on;
        self.trim = 10f64.powf(trim_db(self.bass, self.treble) / 20.0);
    }

    /// Looks at the knobs and moves the filters a step towards them.
    fn nudge(&mut self) {
        let (tb, tt) = self.gains.get();
        if tb != self.bass || tt != self.treble {
            let go = |now: f64, to: f64| now + (to - now).clamp(-STEP, STEP);
            self.bass = go(self.bass, tb);
            self.treble = go(self.treble, tt);
            self.retune();
        }
        self.left = CHUNK * self.channels;
        self.ch = 0;
    }
}

impl<S: Source<Item = f32>> Iterator for Tone<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.left == 0 {
            self.nudge();
        }
        self.left -= 1;
        let x = self.inner.next()?;
        if !self.active {
            return Some(x);
        }
        let st = &mut self.state[self.ch];
        self.ch = (self.ch + 1) % self.channels;
        let mut y = x as f64;
        if self.bass != 0.0 {
            y = biquad(&self.low, &mut st[0], y);
        }
        if self.treble != 0.0 {
            y = biquad(&self.high, &mut st[1], y);
        }
        Some(soft_clip(y * self.trim) as f32)
    }
}

impl<S: Source<Item = f32>> Source for Tone<S> {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels as u16
    }
    fn sample_rate(&self) -> u32 {
        self.rate as u32
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(pos)?;
        self.state.iter_mut().for_each(|s| *s = Default::default());
        self.left = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::source::SineWave;

    fn run(hz: f32, bass: f32, treble: f32) -> Vec<f32> {
        let gains = Arc::new(ToneGains::default());
        gains.set(bass, treble);
        // Quiet enough that the soft clip never acts; the trim is taken back out.
        let tone = SineWave::new(hz).take_duration(Duration::from_secs(1)).amplify(0.1);
        let undo = 10f32.powf(-trim_db(bass as f64, treble as f64) as f32 / 20.0);
        Tone::new(tone, gains).map(|x| x * undo).collect()
    }

    /// RMS of the second half, once the filter has settled.
    fn rms(s: &[f32]) -> f32 {
        let s = &s[s.len() / 2..];
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }
    fn db(a: f32, b: f32) -> f32 {
        20.0 * (a / b).log10()
    }

    #[test]
    fn zero_db_leaves_the_samples_alone() {
        let plain: Vec<f32> = SineWave::new(60.0).take_duration(Duration::from_secs(1)).amplify(0.1).collect();
        assert_eq!(run(60.0, 0.0, 0.0), plain);
    }

    #[test]
    fn bass_lifts_low_notes_and_leaves_the_highs() {
        let flat = rms(&run(60.0, 0.0, 0.0));
        let lifted = db(rms(&run(60.0, 12.0, 0.0)), flat);
        assert!(lifted > 9.0 && lifted < 13.0, "60 Hz moved {lifted} dB");
        let cut = db(rms(&run(60.0, -12.0, 0.0)), flat);
        assert!(cut < -9.0, "60 Hz moved {cut} dB");
        let high = db(rms(&run(3000.0, 12.0, 0.0)), rms(&run(3000.0, 0.0, 0.0)));
        assert!(high.abs() < 1.0, "3 kHz moved {high} dB");
    }

    #[test]
    fn treble_lifts_high_notes_and_leaves_the_lows() {
        let lifted = db(rms(&run(12000.0, 0.0, 12.0)), rms(&run(12000.0, 0.0, 0.0)));
        assert!(lifted > 9.0 && lifted < 13.0, "12 kHz moved {lifted} dB");
        let low = db(rms(&run(300.0, 0.0, 12.0)), rms(&run(300.0, 0.0, 0.0)));
        assert!(low.abs() < 1.0, "300 Hz moved {low} dB");
    }

    #[test]
    fn turning_a_knob_does_not_jump() {
        let gains = Arc::new(ToneGains::default());
        let tone = SineWave::new(200.0).take_duration(Duration::from_secs(1));
        let mut t = Tone::new(tone, gains.clone());
        let mut out = Vec::new();
        for i in 0..44_100 {
            if i == 20_000 {
                gains.set(12.0, 12.0);
            }
            out.push(t.next().unwrap());
        }
        let step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // A 200 Hz sine moves at most 0.026 per sample; a little more is the boost itself.
        assert!(step < 0.045, "largest jump {step}");
    }
}

#[cfg(test)]
mod headroom {
    use super::*;
    use rodio::source::SineWave;

    #[test]
    fn a_full_boost_on_a_loud_song_never_clips() {
        let gains = Arc::new(ToneGains::default());
        gains.set(12.0, 12.0);
        let loud = SineWave::new(60.0).take_duration(Duration::from_secs(1));
        let peak = Tone::new(loud, gains).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak <= 1.0, "peak {peak}");
    }
}
