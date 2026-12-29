//! Ambient sounds, synthesised: nothing is downloaded and nothing is
//! anyone's recording. Pure and seeded; the app pulls stereo blocks from a
//! [`Mixer`] on its audio thread, so a sound never repeats and has no loop
//! point to click at.

use std::f32::consts::TAU;

/// The sounds, in the order their tiles show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Rain,
    Storm,
    Sea,
    Wind,
    Forest,
    Night,
    Fire,
    Fan,
    Brown,
    White,
}

pub const COUNT: usize = 10;

impl Sound {
    pub const ALL: [Sound; COUNT] =
        [Sound::Rain, Sound::Storm, Sound::Sea, Sound::Wind, Sound::Forest, Sound::Night, Sound::Fire, Sound::Fan, Sound::Brown, Sound::White];

    pub fn label(self) -> &'static str {
        match self {
            Sound::Rain => "Rain",
            Sound::Storm => "Thunder",
            Sound::Sea => "Sea",
            Sound::Wind => "Wind",
            Sound::Forest => "Forest",
            Sound::Night => "Night",
            Sound::Fire => "Fireplace",
            Sound::Fan => "Fan",
            Sound::Brown => "Brown noise",
            Sound::White => "White noise",
        }
    }

    pub fn index(self) -> usize {
        Sound::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    /// Makes every sound about as loud as the others at the same slider.
    fn trim(self) -> f32 {
        match self {
            Sound::Rain => 1.0,
            Sound::Storm => 0.72,
            Sound::Sea => 0.55,
            Sound::Wind => 0.6,
            Sound::Forest => 2.1,
            Sound::Night => 4.4,
            Sound::Fire => 1.25,
            Sound::Fan => 0.34,
            Sound::Brown => 0.85,
            Sound::White => 1.1,
        }
    }
}

/// Sounds that go well together, one press.
pub struct Scene {
    pub name: &'static str,
    pub parts: &'static [(Sound, f32)],
}

pub const SCENES: &[Scene] = &[
    Scene { name: "Rain + fire", parts: &[(Sound::Rain, 0.55), (Sound::Fire, 0.7)] },
    Scene { name: "Storm at sea", parts: &[(Sound::Storm, 0.7), (Sound::Sea, 0.6), (Sound::Wind, 0.35)] },
    Scene { name: "Morning woods", parts: &[(Sound::Forest, 0.75), (Sound::Wind, 0.25)] },
    Scene { name: "Summer night", parts: &[(Sound::Night, 0.6), (Sound::Fire, 0.5)] },
    Scene { name: "Deep focus", parts: &[(Sound::Brown, 0.55), (Sound::Rain, 0.25)] },
];

// ---------------------------------------------------------------- building blocks

#[derive(Clone)]
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9) | 1)
    }
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// 0..1
    fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1u32 << 24) as f32
    }
    /// -1..1
    fn noise(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

/// One-pole low-pass; the high-pass is what it leaves.
#[derive(Clone, Default)]
struct OnePole {
    a: f32,
    y: f32,
}

impl OnePole {
    fn new(hz: f32, rate: f32) -> Self {
        let mut p = OnePole::default();
        p.set(hz, rate);
        p
    }
    fn set(&mut self, hz: f32, rate: f32) {
        self.a = 1.0 - (-TAU * hz / rate).exp();
    }
    fn lp(&mut self, x: f32) -> f32 {
        self.y += self.a * (x - self.y);
        self.y
    }
    fn hp(&mut self, x: f32) -> f32 {
        x - self.lp(x)
    }
}

/// A resonant band-pass (state variable filter).
#[derive(Clone, Default)]
struct Band {
    f: f32,
    q: f32,
    low: f32,
    band: f32,
}

impl Band {
    fn set(&mut self, hz: f32, q: f32, rate: f32) {
        self.f = 2.0 * (std::f32::consts::PI * (hz / rate).min(0.16)).sin();
        self.q = 1.0 / q.max(0.5);
    }
    fn run(&mut self, x: f32) -> f32 {
        self.low += self.f * self.band;
        let high = x - self.low - self.q * self.band;
        self.band += self.f * high;
        self.band
    }
}

/// Paul Kellet's pink noise.
#[derive(Clone, Default)]
struct Pink([f32; 3]);

impl Pink {
    fn run(&mut self, w: f32) -> f32 {
        let b = &mut self.0;
        b[0] = 0.99765 * b[0] + w * 0.099046;
        b[1] = 0.96300 * b[1] + w * 0.296_516_4;
        b[2] = 0.57000 * b[2] + w * 1.052_691_3;
        (b[0] + b[1] + b[2] + w * 0.1848) * 0.25
    }
}

/// Red noise: integrated white noise that leaks, so it never wanders off.
#[derive(Clone, Default)]
struct Brown(f32);

impl Brown {
    fn run(&mut self, w: f32) -> f32 {
        self.0 = (self.0 + 0.02 * w) / 1.02;
        self.0 * 3.5
    }
}

/// A slow random drift between 0 and 1.
#[derive(Clone)]
struct Drift {
    from: f32,
    to: f32,
    t: f32,
    step: f32,
    lo_s: f32,
    hi_s: f32,
}

impl Drift {
    fn new(lo_s: f32, hi_s: f32) -> Self {
        Drift { from: 0.5, to: 0.5, t: 1.0, step: 0.0, lo_s, hi_s }
    }
    fn run(&mut self, rng: &mut Rng, rate: f32) -> f32 {
        if self.t >= 1.0 {
            self.from = self.to;
            self.to = rng.unit();
            self.t = 0.0;
            self.step = 1.0 / (rng.range(self.lo_s, self.hi_s) * rate);
        }
        self.t += self.step;
        let k = self.t.min(1.0);
        self.from + (self.to - self.from) * k * k * (3.0 - 2.0 * k)
    }
}

/// A short tone or noise burst that dies away: a drop, a crackle, a chirp.
#[derive(Clone, Copy, Default)]
struct Grain {
    phase: f32,
    /// Radians per sample.
    w: f32,
    /// `w` grows by this each sample (a chirp's sweep).
    dw: f32,
    env: f32,
    decay: f32,
    /// Rise per sample up to `amp`, so a grain starts without a click.
    rise: f32,
    amp: f32,
    pan: f32,
    /// 0 = tone, 1 = noise.
    noise: f32,
    /// Samples before it sounds.
    wait: u32,
}

struct Grains(Vec<Grain>);

impl Grains {
    fn new() -> Self {
        Grains(Vec::with_capacity(48))
    }
    fn add(&mut self, g: Grain) {
        if self.0.len() < 48 {
            self.0.push(g);
        }
    }
    fn run(&mut self, rng: &mut Rng) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        let mut i = 0;
        while i < self.0.len() {
            let g = &mut self.0[i];
            if g.wait > 0 {
                g.wait -= 1;
                i += 1;
                continue;
            }
            if g.rise > 0.0 {
                g.env += g.rise;
                if g.env >= g.amp {
                    g.env = g.amp;
                    g.rise = 0.0;
                }
            } else {
                g.env *= g.decay;
            }
            g.phase += g.w;
            g.w += g.dw;
            let v = if g.noise > 0.0 { rng.noise() } else { g.phase.sin() } * g.env;
            l += v * (1.0 - g.pan);
            r += v * g.pan;
            if g.rise == 0.0 && g.env < 0.0004 {
                self.0.swap_remove(i);
            } else {
                i += 1;
            }
        }
        (l, r)
    }
}

/// The factor per sample that takes a level to a thousandth in `secs`.
fn decay(secs: f32, rate: f32) -> f32 {
    (-6.9 / (secs * rate)).exp()
}

/// True about `per_s` times a second.
fn chance(rng: &mut Rng, per_s: f32, rate: f32) -> bool {
    rng.unit() < per_s / rate
}

// ---------------------------------------------------------------- one sound

struct Voice {
    sound: Sound,
    rate: f32,
    rng: Rng,
    lp: [OnePole; 2],
    hp: [OnePole; 2],
    band: [Band; 2],
    pink: [Pink; 2],
    brown: [Brown; 2],
    drift: [Drift; 2],
    grains: Grains,
    /// Samples until the next event (a wave, a thunder clap, a bird).
    next: u32,
    /// Samples into the current wave or clap, and its length.
    at: u32,
    len: u32,
    power: f32,
    phase: [f32; 4],
    n: u32,
}

impl Voice {
    fn new(sound: Sound, rate: f32, seed: u32) -> Self {
        let mut rng = Rng::new(seed ^ (sound.index() as u32 + 1).wrapping_mul(0x0100_0193));
        for _ in 0..8 {
            rng.next();
        }
        let p = |hz: f32| [OnePole::new(hz, rate), OnePole::new(hz, rate)];
        let (lp, hp, drift) = match sound {
            Sound::Rain => (p(5200.0), p(500.0), [Drift::new(3.0, 8.0), Drift::new(3.0, 8.0)]),
            Sound::Storm => (p(6500.0), p(300.0), [Drift::new(2.0, 6.0), Drift::new(2.0, 6.0)]),
            Sound::Sea => (p(600.0), p(1800.0), [Drift::new(2.0, 5.0), Drift::new(2.0, 5.0)]),
            Sound::Wind => (p(2500.0), p(90.0), [Drift::new(2.0, 6.0), Drift::new(1.5, 4.0)]),
            Sound::Forest => (p(7000.0), p(1500.0), [Drift::new(2.0, 7.0), Drift::new(2.0, 7.0)]),
            Sound::Night => (p(900.0), p(80.0), [Drift::new(4.0, 9.0), Drift::new(4.0, 9.0)]),
            Sound::Fire => (p(260.0), p(1200.0), [Drift::new(0.3, 1.2), Drift::new(0.3, 1.2)]),
            Sound::Fan => (p(650.0), p(60.0), [Drift::new(5.0, 9.0), Drift::new(5.0, 9.0)]),
            Sound::Brown => (p(1200.0), p(25.0), [Drift::new(5.0, 9.0), Drift::new(5.0, 9.0)]),
            Sound::White => (p(11000.0), p(60.0), [Drift::new(5.0, 9.0), Drift::new(5.0, 9.0)]),
        };
        let first = match sound {
            Sound::Storm => (rate * 2.5) as u32,
            Sound::Forest => (rate * 0.6) as u32,
            _ => 0,
        };
        Voice {
            sound,
            rate,
            rng,
            lp,
            hp,
            band: Default::default(),
            pink: Default::default(),
            brown: Default::default(),
            drift,
            grains: Grains::new(),
            next: first,
            at: 0,
            len: 0,
            power: 0.0,
            phase: [0.0; 4],
            n: 0,
        }
    }

    fn frame(&mut self) -> (f32, f32) {
        self.n = self.n.wrapping_add(1);
        let rate = self.rate;
        let (l, r) = match self.sound {
            Sound::Rain => self.rain(0.30, 45.0, 3.0),
            Sound::Storm => self.storm(),
            Sound::Sea => self.sea(),
            Sound::Wind => self.wind(),
            Sound::Forest => self.forest(),
            Sound::Night => self.night(),
            Sound::Fire => self.fire(),
            Sound::Fan => {
                let k = self.drift[0].run(&mut self.rng, rate);
                self.phase[0] = (self.phase[0] + TAU * 98.0 / rate) % TAU;
                self.phase[1] = (self.phase[1] + TAU * (11.0 + k) / rate) % TAU;
                let hum = self.phase[0].sin() * 0.018 + (2.0 * self.phase[0]).sin() * 0.008;
                let blade = 1.0 + 0.07 * self.phase[1].sin();
                let mut out = [0.0; 2];
                for (i, o) in out.iter_mut().enumerate() {
                    let w = self.pink[i].run(self.rng.noise());
                    let x = self.hp[i].hp(self.lp[i].lp(w));
                    *o = x * 0.85 * blade + hum;
                }
                (out[0], out[1])
            }
            Sound::Brown => {
                let mut out = [0.0; 2];
                for (i, o) in out.iter_mut().enumerate() {
                    let b = self.brown[i].run(self.rng.noise());
                    *o = self.hp[i].hp(self.lp[i].lp(b)) * 0.42;
                }
                (out[0], out[1])
            }
            Sound::White => {
                let mut out = [0.0; 2];
                for (i, o) in out.iter_mut().enumerate() {
                    let w = self.rng.noise();
                    *o = self.hp[i].hp(self.lp[i].lp(w)) * 0.13;
                }
                (out[0], out[1])
            }
        };
        let t = self.sound.trim();
        (l * t, r * t)
    }

    /// A hiss of far rain and separate drops nearby, small ones and fat ones.
    fn rain(&mut self, hiss: f32, small_per_s: f32, fat_per_s: f32) -> (f32, f32) {
        let rate = self.rate;
        let swell = 0.8 + 0.4 * self.drift[0].run(&mut self.rng, rate);
        let mut out = [0.0; 2];
        for (i, o) in out.iter_mut().enumerate() {
            let w = self.pink[i].run(self.rng.noise());
            *o = self.hp[i].hp(self.lp[i].lp(w)) * hiss * swell;
        }
        if chance(&mut self.rng, small_per_s * swell, rate) {
            let hz = self.rng.range(1800.0, 6000.0);
            let amp = self.rng.range(0.012, 0.07);
            let g = Grain {
                w: TAU * hz / rate,
                decay: decay(self.rng.range(0.004, 0.018), rate),
                rise: amp / (rate * 0.0004),
                amp,
                pan: self.rng.unit(),
                noise: if self.rng.unit() < 0.6 { 1.0 } else { 0.0 },
                ..Grain::default()
            };
            self.grains.add(g);
        }
        if chance(&mut self.rng, fat_per_s, rate) {
            let hz = self.rng.range(450.0, 1300.0);
            let amp = self.rng.range(0.03, 0.09);
            // A drop in water rings upwards.
            let g = Grain {
                w: TAU * hz / rate,
                dw: TAU * hz / rate / (rate * 0.04),
                decay: decay(self.rng.range(0.02, 0.05), rate),
                rise: amp / (rate * 0.001),
                amp,
                pan: self.rng.range(0.15, 0.85),
                ..Grain::default()
            };
            self.grains.add(g);
        }
        let (dl, dr) = self.grains.run(&mut self.rng);
        (out[0] + dl, out[1] + dr)
    }

    fn storm(&mut self) -> (f32, f32) {
        let (mut l, mut r) = self.rain(0.38, 80.0, 6.0);
        let rate = self.rate;
        if self.next > 0 {
            self.next -= 1;
        } else {
            self.at = 0;
            self.len = (self.rng.range(4.0, 8.0) * rate) as u32;
            self.power = self.rng.range(0.55, 1.0);
            self.next = self.len + (self.rng.range(9.0, 24.0) * rate) as u32;
        }
        // The rumble: red noise, rolling, fading over seconds.
        let roll = self.drift[1].clone_fast(&mut self.phase[2], &mut self.rng, rate);
        let mut rumble = [0.0; 2];
        for (i, o) in rumble.iter_mut().enumerate() {
            let b = self.brown[i].run(self.rng.noise());
            self.band[i].set(95.0 + 90.0 * roll, 0.7, rate);
            *o = self.band[i].run(b) + b * 0.35;
        }
        if self.at < self.len {
            let t = self.at as f32 / rate;
            let whole = self.len as f32 / rate;
            let env = (t / 0.25).min(1.0) * (-3.2 * t / whole).exp() * ((whole - t) / 0.8).clamp(0.0, 1.0);
            let k = env * self.power * (0.55 + 0.9 * roll) * 0.75;
            l += rumble[0] * k;
            r += rumble[1] * k;
            self.at += 1;
        }
        (l, r)
    }

    /// Slow swells: each wave builds, breaks into foam and draws back.
    fn sea(&mut self) -> (f32, f32) {
        let rate = self.rate;
        if self.at >= self.len {
            self.at = 0;
            self.len = (self.rng.range(7.0, 12.5) * rate) as u32;
            self.power = self.rng.range(0.6, 1.0);
        }
        let t = self.at as f32 / self.len as f32;
        self.at += 1;
        // Up for 0.45 of the wave, down for the rest; both ends at rest.
        let rise = if t < 0.45 { t / 0.45 } else { 1.0 - (t - 0.45) / 0.55 };
        let env = rise * rise * (3.0 - 2.0 * rise);
        let level = 0.18 + 0.82 * env * self.power;
        if self.n % 64 == 0 {
            let cut = 250.0 + 1900.0 * env * env;
            self.lp[0].set(cut, rate);
            self.lp[1].set(cut, rate);
        }
        // Foam follows the crest.
        let foam = ((t - 0.3) / 0.15).clamp(0.0, 1.0) * ((0.95 - t) / 0.45).clamp(0.0, 1.0);
        let mut out = [0.0; 2];
        for (i, o) in out.iter_mut().enumerate() {
            let b = self.brown[i].run(self.rng.noise());
            let w = self.rng.noise();
            let p = self.pink[i].run(w);
            let body = self.lp[i].lp(b * 0.7 + p * 0.7);
            let hiss = self.hp[i].hp(p);
            *o = body * level * 0.75 + hiss * foam * foam * self.power * 0.22;
        }
        (out[0], out[1])
    }

    fn wind(&mut self) -> (f32, f32) {
        let rate = self.rate;
        let gust = self.drift[0].run(&mut self.rng, rate);
        let tone = self.drift[1].run(&mut self.rng, rate);
        if self.n % 32 == 0 {
            self.band[0].set(220.0 + 520.0 * tone * (0.4 + gust), 2.2, rate);
            self.band[1].set(260.0 + 480.0 * tone * (0.4 + gust), 2.2, rate);
        }
        let level = 0.25 + 0.75 * gust * gust;
        let mut out = [0.0; 2];
        for (i, o) in out.iter_mut().enumerate() {
            let p = self.pink[i].run(self.rng.noise());
            let howl = self.band[i].run(p);
            *o = self.hp[i].hp(self.lp[i].lp(howl * 0.55 + p * 0.22)) * level;
        }
        (out[0], out[1])
    }

    /// Leaves in a light breeze and birds calling now and then.
    fn forest(&mut self) -> (f32, f32) {
        let rate = self.rate;
        let breeze = self.drift[0].run(&mut self.rng, rate);
        let mut out = [0.0; 2];
        for (i, o) in out.iter_mut().enumerate() {
            let p = self.pink[i].run(self.rng.noise());
            *o = self.hp[i].hp(self.lp[i].lp(p)) * (0.07 + 0.20 * breeze * breeze);
        }
        if self.next > 0 {
            self.next -= 1;
        } else {
            self.next = (self.rng.range(0.9, 4.5) * rate) as u32;
            let notes = 2 + self.rng.next() % 5;
            let base = self.rng.range(2200.0, 4800.0);
            let sweep = self.rng.range(-0.35, 0.45);
            let pan = self.rng.range(0.1, 0.9);
            let long = self.rng.range(0.05, 0.13);
            let amp = self.rng.range(0.035, 0.1);
            let gap = long + self.rng.range(0.02, 0.09);
            for k in 0..notes {
                let hz = base * self.rng.range(0.92, 1.1);
                let w = TAU * hz / rate;
                let g = Grain {
                    w,
                    dw: w * sweep / (long * rate),
                    decay: decay(long * 0.55, rate),
                    rise: amp / (rate * long * 0.45),
                    amp,
                    pan,
                    wait: (k as f32 * gap * rate) as u32,
                    ..Grain::default()
                };
                self.grains.add(g);
            }
        }
        let (bl, br) = self.grains.run(&mut self.rng);
        (out[0] + bl, out[1] + br)
    }

    /// Crickets, each chirping in its own time, and a still night under them.
    fn night(&mut self) -> (f32, f32) {
        let rate = self.rate;
        let mut out = [0.0; 2];
        for (i, o) in out.iter_mut().enumerate() {
            let b = self.brown[i].run(self.rng.noise());
            *o = self.hp[i].hp(self.lp[i].lp(b)) * 0.06;
        }
        const CRICKETS: [(f32, f32, f32, f32); 3] = [(4350.0, 0.83, 0.25, 0.050), (4720.0, 1.17, 0.78, 0.034), (3900.0, 1.49, 0.52, 0.024)];
        let t = self.n as f32 / rate;
        for (k, &(hz, every, pan, amp)) in CRICKETS.iter().enumerate() {
            self.phase[k] = (self.phase[k] + TAU * hz / rate) % TAU;
            let at = (t + k as f32 * 0.31) % every;
            // Four pulses, 30 a second.
            if at < 4.0 / 30.0 {
                let pulse = (at * 30.0).fract();
                let env = if pulse < 0.6 { (std::f32::consts::PI * pulse / 0.6).sin() } else { 0.0 };
                let v = self.phase[k].sin() * env * env * amp;
                out[0] += v * (1.0 - pan);
                out[1] += v * pan;
            }
        }
        (out[0], out[1])
    }

    /// A low breathing roar, and wood that crackles and now and then pops.
    fn fire(&mut self) -> (f32, f32) {
        let rate = self.rate;
        let flick = self.drift[0].run(&mut self.rng, rate);
        let mut out = [0.0; 2];
        for (i, o) in out.iter_mut().enumerate() {
            let b = self.brown[i].run(self.rng.noise());
            let p = self.pink[i].run(self.rng.noise());
            *o = self.lp[i].lp(b) * (0.24 + 0.2 * flick) + self.hp[i].hp(p) * 0.012 * flick;
        }
        if chance(&mut self.rng, 4.0 + 10.0 * flick, rate) {
            let amp = self.rng.unit().powi(3) * 0.5 + 0.035;
            let g = Grain {
                decay: decay(self.rng.range(0.0015, 0.008), rate),
                rise: amp / (rate * 0.0002),
                amp,
                pan: self.rng.range(0.25, 0.75),
                noise: 1.0,
                ..Grain::default()
            };
            self.grains.add(g);
        }
        if chance(&mut self.rng, 0.7, rate) {
            let hz = self.rng.range(180.0, 700.0);
            let amp = self.rng.range(0.07, 0.2);
            let g = Grain {
                w: TAU * hz / rate,
                decay: decay(self.rng.range(0.015, 0.04), rate),
                rise: amp / (rate * 0.0006),
                amp,
                pan: self.rng.range(0.3, 0.7),
                ..Grain::default()
            };
            self.grains.add(g);
        }
        let (cl, cr) = self.grains.run(&mut self.rng);
        (out[0] + cl, out[1] + cr)
    }
}

impl Drift {
    /// A quicker wobble on top of the slow one, for thunder's rolling.
    fn clone_fast(&mut self, wobble: &mut f32, rng: &mut Rng, rate: f32) -> f32 {
        let slow = self.run(rng, rate);
        *wobble = (*wobble + TAU * (2.0 + 4.0 * slow) / rate) % TAU;
        (0.6 * slow + 0.4 * (0.5 + 0.5 * wobble.sin())).clamp(0.0, 1.0)
    }
}

// ---------------------------------------------------------------- mixer

/// How long a sound takes to come in or leave (seconds).
const FADE_IN_S: f32 = 1.2;
const FADE_OUT_S: f32 = 0.6;
/// The sleep timer's long fade (seconds).
pub const SLEEP_FADE_S: f64 = 60.0;

struct Channel {
    voice: Option<Box<Voice>>,
    gain: f32,
    target: f32,
}

/// All the sounds that are on, mixed to stereo.
pub struct Mixer {
    rate: f32,
    seed: u32,
    channels: [Channel; COUNT],
    master: f32,
    master_target: f32,
    /// Seconds left before the sleep timer is done, and the fade's factor.
    sleep_left: Option<f64>,
}

impl Mixer {
    pub fn new(rate: u32, seed: u32) -> Self {
        Mixer {
            rate: rate.max(8000) as f32,
            seed,
            channels: std::array::from_fn(|_| Channel { voice: None, gain: 0.0, target: 0.0 }),
            master: 0.0,
            master_target: 0.0,
            sleep_left: None,
        }
    }

    /// Each sound's level (0 = off) and the master volume, all 0..1.
    pub fn set(&mut self, levels: &[f32; COUNT], master: f32) {
        for (i, (c, &l)) in self.channels.iter_mut().zip(levels).enumerate() {
            let l = if l.is_finite() { l.clamp(0.0, 1.0) } else { 0.0 };
            // Loudness by ear goes roughly with the square.
            c.target = l * l;
            if l > 0.0 && c.voice.is_none() {
                c.voice = Some(Box::new(Voice::new(Sound::ALL[i], self.rate, self.seed)));
            }
        }
        let master = if master.is_finite() { master.clamp(0.0, 1.0) } else { 0.0 };
        self.master_target = master * master;
    }

    /// Fade out and fall silent `left` seconds from now (`None`: no timer).
    pub fn sleep(&mut self, left: Option<f64>) {
        self.sleep_left = left.map(|s| s.max(0.0));
    }

    /// The sleep timer ran out.
    pub fn slept(&self) -> bool {
        self.sleep_left.is_some_and(|s| s <= 0.0)
    }

    /// Nothing is on and everything has faded away: the audio can stop.
    pub fn silent(&self) -> bool {
        self.slept() || self.channels.iter().all(|c| c.voice.is_none())
    }

    /// Fill `out` (interleaved stereo) with what comes next.
    pub fn render(&mut self, out: &mut [f32]) {
        let up = 1.0 / (FADE_IN_S * self.rate);
        let down = 1.0 / (FADE_OUT_S * self.rate);
        // Sliders follow in about 0.1 s, without zipper noise.
        let follow = 1.0 - (-1.0 / (0.05 * self.rate)).exp();
        let per_frame = 1.0 / f64::from(self.rate);
        for frame in out.chunks_exact_mut(2) {
            let (mut l, mut r) = (0.0f32, 0.0f32);
            for c in &mut self.channels {
                let Some(v) = c.voice.as_mut() else { continue };
                let step = if c.target > c.gain { up } else { down };
                if c.gain < c.target {
                    c.gain = (c.gain + step).min(c.target);
                } else if c.gain > c.target {
                    c.gain = (c.gain - step).max(c.target);
                }
                if c.gain <= 0.0 && c.target <= 0.0 {
                    c.voice = None;
                    continue;
                }
                let (a, b) = v.frame();
                l += a * c.gain;
                r += b * c.gain;
            }
            self.master += (self.master_target - self.master) * follow;
            let mut k = self.master;
            if let Some(left) = self.sleep_left.as_mut() {
                k *= (*left / SLEEP_FADE_S).clamp(0.0, 1.0) as f32;
                *left = (*left - per_frame).max(0.0);
            }
            frame[0] = soft(l * k);
            frame[1] = soft(r * k);
        }
    }
}

/// Untouched below 0.7, then eased so it never passes 0.98.
fn soft(x: f32) -> f32 {
    const KNEE: f32 = 0.7;
    const ROOM: f32 = 0.28;
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        (KNEE + ROOM * ((a - KNEE) / ROOM).tanh()).copysign(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn only(s: Sound) -> [f32; COUNT] {
        let mut l = [0.0; COUNT];
        l[s.index()] = 1.0;
        l
    }

    fn render(levels: [f32; COUNT], secs: f32, seed: u32) -> Vec<f32> {
        let mut m = Mixer::new(RATE, seed);
        m.set(&levels, 1.0);
        let mut out = vec![0.0; (secs * RATE as f32) as usize * 2];
        m.render(&mut out);
        out
    }

    /// (peak, RMS, mean) of the left channel after the fade in.
    fn measure(x: &[f32]) -> (f32, f32, f32) {
        let v: Vec<f32> = x.iter().step_by(2).skip(2 * RATE as usize).copied().collect();
        let n = v.len() as f64;
        let peak = v.iter().fold(0.0f32, |p, s| p.max(s.abs()));
        let rms = (v.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / n).sqrt();
        let mean = v.iter().map(|&s| f64::from(s)).sum::<f64>() / n;
        (peak, rms as f32, mean as f32)
    }

    #[test]
    fn every_sound_is_heard_without_clipping_or_offset() {
        for s in Sound::ALL {
            let x = render(only(s), 30.0, 7);
            let (peak, rms, mean) = measure(&x);
            assert!(x.iter().all(|v| v.is_finite()), "{s:?}");
            assert!(peak < 0.7, "{s:?} peaks at {peak}");
            assert!((0.015..0.2).contains(&rms), "{s:?} RMS {rms}");
            assert!(mean.abs() < 0.004, "{s:?} offset {mean}");
        }
    }

    #[test]
    fn all_at_once_stays_inside_the_range() {
        let x = render([1.0; COUNT], 20.0, 3);
        assert!(x.iter().all(|v| v.is_finite() && v.abs() <= 0.98));
    }

    #[test]
    fn the_same_seed_gives_the_same_sound_in_any_block_size() {
        let whole = render([0.6; COUNT], 3.0, 11);
        let mut m = Mixer::new(RATE, 11);
        m.set(&[0.6; COUNT], 1.0);
        let mut parts = Vec::new();
        let mut i = 0;
        while parts.len() < whole.len() {
            let mut block = vec![0.0; (2 * (97 + 331 * (i % 7))).min(whole.len() - parts.len())];
            m.render(&mut block);
            parts.extend(block);
            i += 1;
        }
        assert!(parts == whole, "a block boundary changes the sound");
        assert!(render([0.6; COUNT], 1.0, 12) != whole[..2 * RATE as usize], "seeds differ");
    }

    #[test]
    fn it_starts_and_stops_softly() {
        let mut m = Mixer::new(RATE, 5);
        m.set(&only(Sound::Brown), 1.0);
        let mut a = vec![0.0; 2 * RATE as usize * 2];
        m.render(&mut a);
        assert!(a[..200].iter().all(|v| v.abs() < 0.005), "no click at the start");
        assert!(!m.silent());
        m.set(&[0.0; COUNT], 1.0);
        let mut b = vec![0.0; 2 * RATE as usize];
        m.render(&mut b);
        assert!(m.silent());
        assert!(b[b.len() - 200..].iter().all(|v| *v == 0.0));
        // Brown noise is smooth: no step bigger than its own grain anywhere.
        let all: Vec<f32> = a.iter().chain(&b).step_by(2).copied().collect();
        assert!(all.windows(2).all(|w| (w[1] - w[0]).abs() < 0.05));
    }

    #[test]
    fn the_sleep_timer_fades_to_nothing() {
        let mut m = Mixer::new(RATE, 9);
        m.set(&only(Sound::White), 1.0);
        let loud = |m: &mut Mixer, secs: usize| {
            let mut x = vec![0.0; 2 * RATE as usize * secs];
            m.render(&mut x);
            (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
        };
        loud(&mut m, 3);
        m.sleep(Some(SLEEP_FADE_S + 5.0));
        let before = loud(&mut m, 5);
        let early = loud(&mut m, 10);
        loud(&mut m, 35);
        let late = loud(&mut m, 10);
        assert!(before > early && early > 3.0 * late, "{before} {early} {late}");
        loud(&mut m, 6);
        assert!(m.slept() && m.silent());
        assert_eq!(loud(&mut m, 1), 0.0);
    }

    #[test]
    fn scenes_name_each_sound_once() {
        for s in SCENES {
            for (i, (a, l)) in s.parts.iter().enumerate() {
                assert!((0.05..=1.0).contains(l), "{}", s.name);
                assert!(s.parts[i + 1..].iter().all(|(b, _)| a != b), "{}", s.name);
            }
        }
    }

    // ------------------------------------------------------------ for ears

    /// Where the spectrum's weight is (Hz), from 4096-point windows.
    fn centroid(left: &[f32]) -> f32 {
        const N: usize = 4096;
        let mut power = vec![0.0f64; N / 2];
        for w in left.chunks_exact(N) {
            let (mut re, mut im) = (vec![0.0f64; N], vec![0.0f64; N]);
            for i in 0..N {
                let hann = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / N as f64).cos();
                re[i] = f64::from(w[i]) * hann;
            }
            fft(&mut re, &mut im);
            for (k, p) in power.iter_mut().enumerate() {
                *p += re[k] * re[k] + im[k] * im[k];
            }
        }
        let total: f64 = power.iter().sum();
        let weighted: f64 = power.iter().enumerate().map(|(k, p)| k as f64 * f64::from(RATE) / N as f64 * p).sum();
        (weighted / total.max(1e-30)) as f32
    }

    fn fft(re: &mut [f64], im: &mut [f64]) {
        let n = re.len();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let a = -std::f64::consts::TAU / len as f64;
            for start in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (s, c) = (a * k as f64).sin_cos();
                    let (i, j) = (start + k, start + k + len / 2);
                    let (tr, ti) = (re[j] * c - im[j] * s, re[j] * s + im[j] * c);
                    re[j] = re[i] - tr;
                    im[j] = im[i] - ti;
                    re[i] += tr;
                    im[i] += ti;
                }
            }
            len <<= 1;
        }
    }

    /// `PONI_WAV_DIR=<dir> cargo test -p poni-core --release write_wavs -- --ignored --nocapture`:
    /// 20 s of each sound and scene as WAV files, with their measurements.
    #[test]
    #[ignore = "writes files; run by hand"]
    fn write_wavs() {
        let dir = std::path::PathBuf::from(std::env::var("PONI_WAV_DIR").expect("PONI_WAV_DIR"));
        std::fs::create_dir_all(&dir).unwrap();
        let one = |name: String, levels: [f32; COUNT]| {
            let x = render(levels, 20.0, 2026);
            let (peak, rms, mean) = measure(&x);
            let left: Vec<f32> = x.iter().step_by(2).skip(2 * RATE as usize).copied().collect();
            println!(
                "{name:<22} peak {:6.1} dBFS  RMS {:6.1} dBFS  centroid {:6.0} Hz  offset {mean:+.5}",
                20.0 * peak.log10(),
                20.0 * rms.log10(),
                centroid(&left)
            );
            let mut w = Vec::with_capacity(44 + x.len() * 2);
            let data = (x.len() * 2) as u32;
            w.extend(b"RIFF");
            w.extend((36 + data).to_le_bytes());
            w.extend(b"WAVEfmt ");
            w.extend(16u32.to_le_bytes());
            w.extend(1u16.to_le_bytes());
            w.extend(2u16.to_le_bytes());
            w.extend(RATE.to_le_bytes());
            w.extend((RATE * 4).to_le_bytes());
            w.extend(4u16.to_le_bytes());
            w.extend(16u16.to_le_bytes());
            w.extend(b"data");
            w.extend(data.to_le_bytes());
            for v in x {
                w.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
            std::fs::write(dir.join(format!("{name}.wav")), w).unwrap();
        };
        for s in Sound::ALL {
            one(s.label().to_lowercase().replace(' ', "-"), only(s));
        }
        for s in SCENES {
            let mut l = [0.0; COUNT];
            for (sound, level) in s.parts {
                l[sound.index()] = *level;
            }
            one(format!("scene-{}", s.name.to_lowercase().replace(" + ", "-and-").replace(' ', "-")), l);
        }
    }
}
