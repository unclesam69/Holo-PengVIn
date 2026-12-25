//! Holo's small sounds: steps, the swish of her tail, sitting down, combing, eating, drinking. No voice.
//!
//! The files are the player's own (`mods/sounds/holo/<class>_<n>.wav` in the mod's data folder, made by
//! `tools/holo_sounds.py`; none are shipped); without them she is silent. One thread mixes what is asked for and
//! hands it to the desktop's own player (`pw-cat`), so nothing here touches the game's audio. The game's threads only
//! leave a note in a short queue, which is dropped when that is full.
//!
//! When something sounds is decided by [`Feet`] and [`Swish`], fed once a frame.

use std::f32::consts::FRAC_PI_4;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// toml `sounds`: how loud, in thousandths. 0 is off: no process, no files read.
pub static VOLUME: AtomicU32 = AtomicU32::new(600);
/// toml `steps`: whether her steps sound.
pub static STEPS: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    Soil,
    Stone,
    Wood,
    Bare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Step { ground: Ground, run: bool },
    Tail,
    Comb,
    Sit,
    Eat,
    Drink,
}

/// The files' names, and how loud each class is (dB; the files themselves are all alike). That running is louder
/// than walking comes from [`Feet`].
const CLASSES: [(&str, f32); 13] = [
    ("step_soil", 3.0),
    ("step_stone", 1.0),
    ("step_wood", 3.0),
    ("step_bare", -1.0),
    ("step_soil_run", 3.0),
    ("step_stone_run", 1.0),
    ("step_wood_run", 3.0),
    ("step_bare_run", -1.0),
    ("tail", -2.0),
    ("comb", -2.0),
    ("sit", 3.0),
    ("eat", -1.0),
    ("drink", -1.0),
];

impl Sound {
    fn class(self) -> usize {
        match self {
            Sound::Step { ground, run } => ground as usize + if run { 4 } else { 0 },
            Sound::Tail => 8,
            Sound::Comb => 9,
            Sound::Sit => 10,
            Sound::Eat => 11,
            Sound::Drink => 12,
        }
    }
}

// --- What the game's threads call -------------------------------------------------------------------------

struct Note {
    what: Sound,
    at: [f64; 3],
    gain: f32,
    when: Instant,
}

const QUEUE: usize = 32;
/// A sound that could not begin by then would be out of place.
const STALE: Duration = Duration::from_millis(250);

static NOTES: OnceLock<SyncSender<Note>> = OnceLock::new();
/// Where the listener is and which way is right. (Read while half written it is a frame old at worst.)
static EAR: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static RIGHT: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

fn notes() -> &'static SyncSender<Note> {
    NOTES.get_or_init(|| {
        let (to, from) = sync_channel(QUEUE);
        let made = std::thread::Builder::new().name("holo-sounds".into()).spawn(move || {
            let bank = crate::glue::data_dir().map(|d| Bank::read(&d.join("mods").join("sounds").join("holo"))).unwrap_or_default();
            // (Without files the thread ends, and with it the queue's other end: every note is dropped at once.)
            if bank.count() > 0 {
                viper::log!("sounds: {} files", bank.count());
                serve(&from, bank);
            }
        });
        if let Err(e) = made {
            viper::log!("sounds: no thread: {e}");
        }
        to
    })
}

/// Once a frame: the listener (the camera) in the world, metres, and its right.
pub fn listen(at: [f64; 3], right: [f32; 3]) {
    if VOLUME.load(Relaxed) == 0 || !at.iter().all(|v| v.is_finite()) || !right.iter().all(|v| v.is_finite()) {
        return;
    }
    for k in 0..3 {
        EAR[k].store(at[k].to_bits(), Relaxed);
        RIGHT[k].store(right[k].to_bits(), Relaxed);
    }
    notes();
}

/// Lets `what` be heard from `at` (world, metres). `gain`: 1 is as loud as it gets.
pub fn play(what: Sound, at: [f64; 3], gain: f32) {
    let off = matches!(what, Sound::Step { .. }) && !STEPS.load(Relaxed);
    if off || VOLUME.load(Relaxed) == 0 || !(gain > 0.0 && gain.is_finite()) || !at.iter().all(|v| v.is_finite()) {
        return;
    }
    let _ = notes().try_send(Note { what, at, gain: gain.min(1.0), when: Instant::now() });
}

// --- What she does ----------------------------------------------------------------------------------------

/// What is under her feet. (The game doesn't tell: none of the calls for a material are in it. Mostly it is a street.)
const GROUND: Ground = Ground::Stone;
static BODY: Mutex<Option<Heard>> = Mutex::new(None);

#[derive(Default)]
struct Heard {
    feet: Feet,
    swish: Swish,
    strokes: u32,
    /// Seconds until her tail may be heard: just drawn, it still falls into place.
    shy: f32,
}

/// Every frame of the mod: from where the player hears. `on`: she is there.
pub fn hear(g: &viper::Game<'_>, on: bool) {
    *viper::skin_slots::MOVED.lock() = (on && VOLUME.load(Relaxed) > 0).then_some(moved);
    if on && VOLUME.load(Relaxed) > 0 {
        let cam = g.rendered_camera();
        let (s, c) = cam.rotation.yaw.to_radians().sin_cos();
        listen([cam.position.x as f64, cam.position.y as f64, cam.position.z as f64], [c, s, 0.0]);
    }
}

/// Once a frame where she is drawn.
fn moved(m: &viper::skin_slots::Moves) {
    use viper::skin_slots::{GROUNDED, VEHICLE};
    let mut b = BODY.lock().unwrap_or_else(|e| e.into_inner());
    let b = b.get_or_insert_default();
    let sits = viper::sitting::GROOM.load(Relaxed) + viper::sitting::DOZE.load(Relaxed) > 0;
    if let Some(d) = b.feet.tick(m.feet, m.dt, GROUNDED.load(Relaxed) && VEHICLE.load(Relaxed) == 0 && !sits) {
        play(Sound::Step { ground: GROUND, run: d.run }, m.feet[!d.left as usize], d.hard);
    }
    match m.tail {
        None => b.shy = 0.5,
        Some((speed, at)) => {
            b.shy = (b.shy - m.dt).max(0.0);
            if b.shy <= 0.0 {
                if let Some(loud) = b.swish.tick(speed, m.dt) {
                    play(Sound::Tail, at, loud);
                }
            }
        }
    }
    let strokes = viper::sitting::STROKES.load(Relaxed);
    if std::mem::replace(&mut b.strokes, strokes) != strokes {
        play(Sound::Comb, m.hips, 0.8);
    }
}

// --- The files --------------------------------------------------------------------------------------------

const RATE: u32 = 48_000;

#[derive(Default)]
struct Bank([Vec<Arc<[f32]>>; CLASSES.len()]);

impl Bank {
    fn read(dir: &Path) -> Self {
        let mut bank = Self::default();
        let Ok(files) = std::fs::read_dir(dir) else { return bank };
        let mut files: Vec<_> = files.flatten().map(|f| f.path()).collect();
        files.sort();
        for f in files {
            let Some(class) = f.file_name().and_then(|n| n.to_str()).and_then(class_of) else { continue };
            match std::fs::read(&f).ok().as_deref().and_then(samples) {
                Some(x) => bank.0[class].push(x.into()),
                None => viper::log!("sounds: {} is not a 48 kHz mono 16-bit wav", f.display()),
            }
        }
        bank
    }

    fn count(&self) -> usize {
        self.0.iter().map(Vec::len).sum()
    }
}

/// `step_soil_run_2.wav`: which class that belongs to.
fn class_of(name: &str) -> Option<usize> {
    let (class, n) = name.strip_suffix(".wav")?.rsplit_once('_')?;
    n.parse::<u32>().ok()?;
    CLASSES.iter().position(|c| c.0 == class)
}

/// The sound in a wav file, if it is one of ours (48 kHz, mono, 16 bits).
fn samples(file: &[u8]) -> Option<Vec<f32>> {
    if file.get(..4)? != b"RIFF" || file.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut ours) = (12, false);
    loop {
        let size = u32::from_le_bytes(file.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let body = &file[at + 8..];
        match file.get(at..at + 4)? {
            b"fmt " => ours = body.get(..8)? == [1, 0, 1, 0, 0x80, 0xBB, 0, 0] && body.get(14..16)? == [16, 0],
            b"data" if ours => {
                let x: Vec<f32> = body[..size.min(body.len())].chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect();
                return (!x.is_empty()).then_some(x);
            }
            b"data" => return None,
            _ => {}
        }
        at = at.checked_add(8)?.checked_add(size)?.checked_add(size & 1)?;
    }
}

// --- The mixer -------------------------------------------------------------------------------------------

/// Frames mixed at once (10 ms). Gains go from one block's to the next's in a straight line.
const BLOCK: usize = 480;
const VOICES: usize = 12;
/// Nearer than this nothing gets louder (m); from there on by 1/distance, and to nothing between the two of `FAR`.
const NEAR: f32 = 3.0;
const FAR: [f32; 2] = [25.0, 35.0];
/// How far to one side a sound can go: all the way it would be in one ear only.
const WIDTH: f32 = 0.8;
/// How much two sounds from the same file differ: pitch (share), loudness (dB).
const PITCH: f32 = 0.04;
const SPREAD: f32 = 2.0;

#[derive(Clone, Copy)]
struct Ear {
    at: [f64; 3],
    right: [f32; 3],
}

impl Ear {
    fn now() -> Self {
        Self { at: std::array::from_fn(|k| f64::from_bits(EAR[k].load(Relaxed))), right: std::array::from_fn(|k| f32::from_bits(RIGHT[k].load(Relaxed))) }
    }

    /// How loud something at `p` is on the left and on the right.
    fn hears(&self, p: [f64; 3]) -> [f32; 2] {
        // (Nobody has said where the listener is: as if beside it.)
        let r = self.right.iter().map(|v| v * v).sum::<f32>().sqrt();
        if r < 1e-3 {
            return [FRAC_PI_4.cos(); 2];
        }
        let d: [f32; 3] = std::array::from_fn(|k| (p[k] - self.at[k]) as f32);
        let far = d.iter().map(|v| v * v).sum::<f32>().sqrt();
        // (Within a metre towards the middle, so that nothing jumps from ear to ear as it goes past.)
        let side = (0..3).map(|k| d[k] * self.right[k] / r).sum::<f32>() / far.max(1.0);
        let turn = (side.clamp(-1.0, 1.0) * WIDTH + 1.0) * FRAC_PI_4;
        let gain = NEAR / far.max(NEAR) * ((FAR[1] - far) / (FAR[1] - FAR[0])).clamp(0.0, 1.0);
        [turn.cos() * gain, turn.sin() * gain]
    }
}

struct Voice {
    data: Arc<[f32]>,
    place: f64,
    step: f64,
    gain: f32,
    at: [f64; 3],
    /// Left and right as the last block ended.
    was: Option<[f32; 2]>,
}

impl Voice {
    /// Between the samples: a cubic curve through the four around it.
    fn sample(&self) -> f32 {
        let i = self.place as usize;
        let u = (self.place - i as f64) as f32;
        let x = |k: usize| (i + k).checked_sub(1).and_then(|k| self.data.get(k)).copied().unwrap_or(0.0);
        let (a, b, c, d) = (x(0), x(1), x(2), x(3));
        b + 0.5 * u * (c - a + u * (2.0 * a - 5.0 * b + 4.0 * c - d + u * (3.0 * (b - c) + d - a)))
    }
}

struct Mixer {
    bank: Bank,
    voices: Vec<Voice>,
    /// The file each class had last.
    last: [usize; CLASSES.len()],
    seed: u64,
}

impl Mixer {
    fn new(bank: Bank, seed: u64) -> Self {
        Self { bank, voices: Vec::with_capacity(VOICES), last: [usize::MAX; CLASSES.len()], seed: seed | 1 }
    }

    /// 0 to 1.
    fn chance(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Any file of the class but the one before.
    fn pick(&mut self, class: usize) -> Option<Arc<[f32]>> {
        let (n, last) = (self.bank.0[class].len(), self.last[class]);
        let of = if last < n { n.saturating_sub(1).max(1) } else { n };
        let mut k = ((self.chance() * of as f32) as usize).min(of.checked_sub(1)?);
        if n > 1 && k >= last {
            k += 1;
        }
        self.last[class] = k;
        self.bank.0[class].get(k).cloned()
    }

    fn start(&mut self, what: Sound, at: [f64; 3], gain: f32) {
        // (With a dozen sounding nobody misses another; cutting one short would click.)
        if self.voices.len() >= VOICES {
            return;
        }
        let mut class = what.class();
        if let Sound::Step { ground, run: true } = what {
            if self.bank.0[class].is_empty() {
                class = Sound::Step { ground, run: false }.class();
            }
        }
        let Some(data) = self.pick(class) else { return };
        let db = CLASSES[class].1 + SPREAD * (2.0 * self.chance() - 1.0);
        let step = 1.0 + PITCH * (2.0 * self.chance() - 1.0);
        self.voices.push(Voice { data, place: 0.0, step: step.into(), gain: gain * 10f32.powf(db / 20.0), at, was: None });
    }

    fn block(&mut self, ear: &Ear, volume: f32) -> [[f32; 2]; BLOCK] {
        let mut out = [[0.0; 2]; BLOCK];
        for v in &mut self.voices {
            let to = ear.hears(v.at).map(|g| g * v.gain * volume);
            let from = v.was.replace(to).unwrap_or(to);
            for (i, o) in out.iter_mut().enumerate() {
                let (x, u) = (v.sample(), i as f32 / BLOCK as f32);
                o[0] += x * (from[0] + (to[0] - from[0]) * u);
                o[1] += x * (from[1] + (to[1] - from[1]) * u);
                v.place += v.step;
            }
        }
        self.voices.retain(|v| v.place < v.data.len() as f64);
        out.map(|o| o.map(limit))
    }
}

/// Leaves what is quiet as it is and rounds off what would go past full scale.
fn limit(x: f32) -> f32 {
    const KNEE: f32 = 0.6;
    const ROOM: f32 = 0.98 - KNEE;
    if x.abs() <= KNEE { x } else { x.signum() * (KNEE + ROOM * ((x.abs() - KNEE) / ROOM).tanh()) }
}

// --- The desktop's player ----------------------------------------------------------------------------------

/// Without a sound for this long the player ends.
const IDLE: Duration = Duration::from_secs(15);
/// After a failure it is left alone for this long.
const AGAIN: Duration = Duration::from_secs(30);
/// What waits in the pipe is heard that much later: two pages are 43 ms at most.
const PIPE: i32 = 8192;
/// Nothing taken for this long (ms): it hangs.
const STUCK: i32 = 2000;

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn poll(fds: *mut PollFd, n: u64, timeout: i32) -> i32;
    fn pthread_sigmask(how: i32, set: *const [u64; 16], old: *mut [u64; 16]) -> i32;
}

/// Writing to a player that has died must be an error here, not the end of the game.
fn no_sigpipe() {
    const SIG_BLOCK: i32 = 0;
    const SIGPIPE: u32 = 13;
    let mut set = [0u64; 16];
    set[0] = 1 << (SIGPIPE - 1);
    // SAFETY: a signal set is 128 bytes on Linux; only this thread's mask changes.
    unsafe { pthread_sigmask(SIG_BLOCK, &set, core::ptr::null_mut()) };
}

struct Player {
    child: Child,
    pipe: Option<ChildStdin>,
}

impl Player {
    /// Starts it from the mixer's own thread: it ends with that (`pdeathsig`), however the game ends.
    fn start(more: &[&str]) -> io::Result<Self> {
        const F_SETPIPE_SZ: i32 = 1031;
        let mut child = Command::new("setpriv")
            .args(["--pdeathsig", "TERM", "pw-cat", "--playback", "--raw", "--format", "s16", "--rate", "48000", "--channels", "2"])
            .args(["--latency", "30ms", "--media-role", "Game"])
            .args(more)
            .arg("-")
            .env_remove("LD_PRELOAD")
            .env_remove("LD_LIBRARY_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let pipe = child.stdin.take();
        if let Some(p) = &pipe {
            // SAFETY: our own end of the pipe.
            unsafe { fcntl(p.as_raw_fd(), F_SETPIPE_SZ, PIPE) };
        }
        Ok(Self { child, pipe })
    }

    /// Waits until there is room: that is the mixer's clock.
    fn write(&mut self, block: &[[f32; 2]; BLOCK]) -> io::Result<()> {
        const POLLOUT: i16 = 4;
        let pipe = self.pipe.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut fd = PollFd { fd: pipe.as_raw_fd(), events: POLLOUT, revents: 0 };
        // SAFETY: one descriptor, ours.
        if unsafe { poll(&mut fd, 1, STUCK) } == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut bytes = [0; BLOCK * 4];
        for (b, x) in bytes.chunks_exact_mut(2).zip(block.iter().flatten()) {
            b.copy_from_slice(&((x * 32767.0).round() as i16).to_le_bytes());
        }
        pipe.write_all(&bytes)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // The end of its input: it plays what it has and leaves.
        self.pipe = None;
        for _ in 0..25 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The mixer's thread: asleep until something is to be heard, then in step with the player.
fn serve(notes: &Receiver<Note>, bank: Bank) {
    no_sigpipe();
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.as_nanos() as u64);
    let mut mixer = Mixer::new(bank, seed);
    let (mut again, mut told) = (None::<Instant>, false);
    while let Ok(first) = notes.recv() {
        if VOLUME.load(Relaxed) == 0 || first.when.elapsed() > STALE || again.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        let done = Player::start(&[]).and_then(|mut p| {
            mixer.start(first.what, first.at, first.gain);
            mix(notes, &mut mixer, &mut p)
        });
        mixer.voices.clear();
        again = done.is_err().then(|| Instant::now() + AGAIN);
        if let (Err(e), false) = (done, told) {
            told = true;
            viper::log!("sounds: pw-cat does not play: {e}");
        }
    }
}

/// Until nothing has sounded for a while.
fn mix(notes: &Receiver<Note>, mixer: &mut Mixer, player: &mut Player) -> io::Result<()> {
    let mut quiet = 0;
    while quiet < IDLE.as_secs() as usize * RATE as usize {
        while let Ok(n) = notes.try_recv() {
            if n.when.elapsed() <= STALE {
                mixer.start(n.what, n.at, n.gain);
            }
        }
        let volume = VOLUME.load(Relaxed).min(1000) as f32 / 1000.0;
        if volume == 0.0 {
            break;
        }
        quiet = if mixer.voices.is_empty() { quiet + BLOCK } else { 0 };
        player.write(&mixer.block(&Ear::now(), volume))?;
    }
    Ok(())
}

// --- When: her feet -------------------------------------------------------------------------------------

/// A foot has come down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Down {
    pub left: bool,
    /// 0 to 1: a gentle step about 0.3, walking 0.45, running 1.
    pub hard: f32,
    pub run: bool,
}

#[derive(Clone, Copy, Default)]
struct Foot {
    was: [f64; 3],
    speed: f32,
    swings: bool,
    /// While it stands: the slowest it has been.
    low: f32,
    /// While it swings: how fast it has been of late (it halts from that); the fastest and highest it has been; where it left
    /// the ground, seen from the other foot, and how high that was; how far from there it has got.
    peak: f32,
    most: f32,
    top: f64,
    from: [f64; 2],
    rose: f64,
    gone: f64,
    /// Since it last came down (s).
    since: f32,
}

/// Hears her steps from where her feet are. A foot that stands is nearly still in the world, one that swings is
/// about three times as fast as she is, and it stops within a few hundredths of a second when it meets the ground.
#[derive(Default)]
pub struct Feet {
    feet: Option<[Foot; 2]>,
    /// How long she has been off the ground (s), and how fast she fell at last (m/s).
    air: f32,
    fall: f32,
}

/// A foot that gets this much faster than it stood is lifted (m/s).
const LIFT: f32 = 0.7;
/// A step is at least this long (m, against the other foot), this fast (m/s), and comes down by this much (m).
const STRIDE: f64 = 0.22;
const QUICK: f32 = 1.0;
const DROP: f64 = 0.012;
/// No foot comes down twice within this time (s).
const AGAIN_DOWN: f32 = 0.2;
/// It is down when it has lost half its speed and come down by this share of how high it rose; or, on stairs, when it all but
/// stands.
const HALT: f32 = 0.5;
const SHARE: f64 = 0.35;
const STANDS: f32 = 0.2;
/// The swinging foot's speed that counts as running, and as hard as it gets (m/s).
const RUNS: f32 = 6.8;
const HARDEST: f32 = 11.0;
/// No foot sets off this fast from one frame to the next (m/s): another animation began without a blend.
const CUT: f32 = 12.0;

impl Feet {
    /// Once a frame. `feet`: left and right ankle in the world (m, z up); `dt`: the game's seconds since the last call;
    /// `grounded`: she stands, walks or runs on something (not in a vehicle, sitting, swimming, climbing or falling).
    pub fn tick(&mut self, feet: [[f64; 3]; 2], dt: f32, grounded: bool) -> Option<Down> {
        if !(dt > 0.0) || !feet.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let far = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
        // (Put somewhere else, or seen for the first time.)
        let Some(f) = self.feet.as_mut().filter(|f| (0..2).all(|i| far(feet[i], f[i].was) < 2.0)) else {
            self.feet = Some(feet.map(|was| Foot { was, ..Foot::default() }));
            (self.air, self.fall) = (0.0, 0.0);
            return None;
        };
        let falls = ((f[0].was[2] + f[1].was[2] - feet[0][2] - feet[1][2]) * 0.5) as f32 / dt;
        let ease = 1.0 - (-dt / 0.012).exp();
        for i in 0..2 {
            let speed = far(feet[i], f[i].was) as f32 / dt;
            if speed > CUT && speed > 3.0 * f[i].speed {
                f[i] = Foot { was: feet[i], since: f[i].since + dt, ..Foot::default() };
                continue;
            }
            f[i].speed += (speed - f[i].speed) * ease;
            f[i].was = feet[i];
            f[i].since += dt;
        }
        if !grounded {
            self.air += dt;
            self.fall = falls;
            *f = f.map(|x| Foot { was: x.was, speed: x.speed, low: x.speed, since: x.since, ..Foot::default() });
            return None;
        }
        let air = std::mem::take(&mut self.air);
        if air > 0.15 && self.fall > 1.5 {
            return Some(Down { left: feet[0][2] < feet[1][2], hard: (self.fall / 5.0).clamp(0.4, 1.0), run: true });
        }
        let mut down = None;
        for i in 0..2 {
            let apart = [feet[i][0] - feet[1 - i][0], feet[i][1] - feet[1 - i][1]];
            let (x, z) = (&mut f[i], feet[i][2]);
            if !x.swings {
                x.low = x.low.min(x.speed);
                if x.speed > x.low + LIFT {
                    *x = Foot { swings: true, peak: x.speed, most: x.speed, top: z, from: apart, rose: z, gone: 0.0, ..*x };
                }
                continue;
            }
            x.peak = x.peak.max(x.speed);
            x.most = x.most.max(x.speed);
            x.top = x.top.max(z);
            x.gone = x.gone.max((apart[0] - x.from[0]).hypot(apart[1] - x.from[1]));
            let stands = x.speed < STANDS * x.peak || x.speed < 0.3;
            if x.speed < HALT * x.peak && !stands && x.top - z < SHARE * (x.top - x.rose) {
                // (High up still: a long frame made it look faster than it was.)
                x.peak = x.speed;
            } else if x.speed < HALT * x.peak || stands {
                if x.gone > STRIDE && x.most > QUICK && x.top - z > DROP && x.since > AGAIN_DOWN {
                    x.since = 0.0;
                    down = Some(Down { left: i == 0, hard: (x.most / HARDEST).clamp(0.2, 1.0), run: x.most > RUNS });
                }
                (x.swings, x.low) = (false, x.speed);
            }
        }
        down
    }
}

// --- When: her tail -------------------------------------------------------------------------------------

/// Hears the strokes of her tail, and grows tired of them: one is heard, a long wagging only now and then.
#[derive(Default)]
pub struct Swish {
    speed: f32,
    /// It has slowed down since the last stroke.
    ready: bool,
    /// Until the next may be heard (s).
    wait: f32,
    /// How many have been heard lately.
    heard: f32,
}

/// The tip's speed where a stroke begins to be heard, and where it is as loud as it gets (m/s).
const STROKE: [f32; 2] = [2.6, 7.0];
/// The pause after a swish (s); each one lately heard makes it this much longer; they are forgotten after so long (s).
const PAUSE: f32 = 0.45;
const LONGER: f32 = 1.7;
const FORGET: f32 = 22.0;
/// Faster than the tip ever swings (m/s).
const LEAP: f32 = 16.0;

impl Swish {
    /// Once a frame. `speed`: the tail's tip against her body (m/s). Says how loud a swish begins now (0 to 1).
    pub fn tick(&mut self, speed: f32, dt: f32) -> Option<f32> {
        if !(dt > 0.0) || !speed.is_finite() {
            return None;
        }
        self.wait -= dt;
        self.heard *= (-dt / FORGET).exp();
        if speed > LEAP {
            // (Drawn elsewhere from one frame to the next, and settling there.)
            (self.speed, self.ready, self.wait) = (0.0, false, self.wait.max(0.3));
            return None;
        }
        let was = self.speed;
        self.speed += (speed.max(0.0) - was) * (1.0 - (-dt / 0.04).exp());
        if self.speed < 0.6 * STROKE[0] {
            self.ready = true;
        }
        if !self.ready || self.speed < STROKE[0] {
            return None;
        }
        self.ready = false;
        if self.wait > 0.0 {
            return None;
        }
        // How fast it will be in a moment: the sound has to begin before the stroke is at its fastest.
        let soon = self.speed + 0.06 * (self.speed - was) / dt;
        let loud = 0.35 + 0.65 * ((soon - STROKE[0]) / (STROKE[1] - STROKE[0])).clamp(0.0, 1.0);
        let loud = loud / (1.0 + 0.25 * self.heard);
        self.heard += 1.0;
        self.wait = PAUSE * LONGER.powf(self.heard);
        Some(loud)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_is_no_step_and_no_swish() {
        for fps in [30.0f32, 60.0, 144.0] {
            for jump in [0.3, 0.5, 0.8] {
                // (Slower than that it is what a running foot does.)
                if jump as f32 * fps <= CUT {
                    continue;
                }
                for back in [false, true] {
                    let (mut f, mut s, dt) = (Feet::default(), Swish::default(), 1.0 / fps);
                    for n in 0..(3.0 * fps) as usize {
                        let at = fps as usize + 1;
                        let x = if n == at || n > at && !back { jump } else { 0.0 };
                        assert!(f.tick([[x, 0.1, 0.09 + x * 0.3], [-x, -0.1, 0.09]], dt, true).is_none(), "{fps} {jump} {back}");
                        // (At 0.3 m and 30 frames a second it could as well be a quick swing.)
                        let leaps = (n == at || back && n == at + 1) && jump as f32 * fps > LEAP;
                        assert!(s.tick(if leaps { jump as f32 * fps } else { 0.2 }, dt).is_none());
                    }
                }
            }
        }
    }

    // --- the files and the mixer

    fn wav(x: &[i16]) -> Vec<u8> {
        let mut f = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0\x01\0\x01\0\x80\xBB\0\0\0\x77\x01\0\x02\0\x10\0data".to_vec();
        f.extend((x.len() as u32 * 2).to_le_bytes());
        f.extend(x.iter().flat_map(|v| v.to_le_bytes()));
        f
    }

    #[test]
    fn reads_its_own_kind_of_wav_and_nothing_else() {
        let f = wav(&[0, 16384, -32768]);
        assert_eq!(samples(&f), Some(vec![0.0, 0.5, -1.0]));
        for n in 0..f.len() - 6 {
            assert_eq!(samples(&f[..n]), None, "cut off after {n}");
        }
        let mut stereo = f.clone();
        stereo[34] = 2;
        assert_eq!(samples(&stereo), None);
        assert_eq!(samples(b"OggS and so on, long enough to look like something"), None);
    }

    #[test]
    fn a_files_name_says_what_it_is() {
        assert_eq!(class_of("step_soil_2.wav"), Some(Sound::Step { ground: Ground::Soil, run: false }.class()));
        assert_eq!(class_of("step_soil_run_12.wav"), Some(Sound::Step { ground: Ground::Soil, run: true }.class()));
        assert_eq!(class_of("step_bare_1.wav"), Some(Sound::Step { ground: Ground::Bare, run: false }.class()));
        for (what, name) in [(Sound::Tail, "tail_1.wav"), (Sound::Comb, "comb_1.wav"), (Sound::Sit, "sit_1.wav"), (Sound::Eat, "eat_1.wav"), (Sound::Drink, "drink_1.wav")] {
            assert_eq!(class_of(name), Some(what.class()));
        }
        for name in ["voice_1.wav", "tail.wav", "tail_1.ogg", "tail_a.wav", ".wav", "_1.wav"] {
            assert_eq!(class_of(name), None, "{name}");
        }
    }

    #[test]
    fn no_folder_is_silence() {
        assert_eq!(Bank::read(Path::new("/nowhere/at/all")).count(), 0);
        let mut m = Mixer::new(Bank::default(), 1);
        m.start(Sound::Sit, [0.0; 3], 1.0);
        assert!(m.voices.is_empty());
    }

    const HERE: Ear = Ear { at: [100.0, 200.0, 30.0], right: [1.0, 0.0, 0.0] };

    /// `n` files of a second each in every class but running barefoot: a knock at the very beginning that dies away.
    fn bank(n: usize) -> Bank {
        let mut b = Bank::default();
        for (c, files) in b.0.iter_mut().enumerate().filter(|c| c.0 != 7) {
            files.extend((0..n).map(|k| -> Arc<[f32]> { (0..48000).map(|i| (i as f32 * 0.02 * (1.0 + (c + k) as f32 * 0.1)).sin() * 0.3 * (-(i as f32) / 6000.0).exp()).collect() }));
        }
        b
    }

    fn at(x: f64, y: f64) -> [f64; 3] {
        [HERE.at[0] + x, HERE.at[1] + y, HERE.at[2]]
    }

    fn steepest(x: impl Iterator<Item = f32>) -> f32 {
        x.fold((0.0, 0.0f32), |(was, most), v| (v, most.max((v - was).abs()))).1
    }

    #[test]
    fn never_the_same_file_twice_in_a_row_and_none_quite_alike() {
        let mut m = Mixer::new(bank(3), 7);
        let (mut last, mut seen) = (usize::MAX, [0; 3]);
        for _ in 0..300 {
            m.start(Sound::Tail, at(0.0, 0.0), 1.0);
            let v = m.voices.pop().unwrap();
            let k = m.last[Sound::Tail.class()];
            assert_ne!(k, last);
            last = k;
            seen[k] += 1;
            assert!((0.96..=1.04).contains(&v.step), "{}", v.step);
            let db = 20.0 * v.gain.log10() - CLASSES[Sound::Tail.class()].1;
            assert!(db.abs() <= 2.001, "{db}");
        }
        assert!(seen.iter().all(|&n| n > 60), "{seen:?}");
        // With one file there is no other choice.
        let mut m = Mixer::new(bank(1), 7);
        m.start(Sound::Tail, at(0.0, 0.0), 1.0);
        m.start(Sound::Tail, at(0.0, 0.0), 1.0);
        assert_eq!(m.voices.len(), 2);
    }

    #[test]
    fn running_on_ground_without_files_of_its_own_sounds_like_walking() {
        let mut m = Mixer::new(bank(2), 3);
        m.start(Sound::Step { ground: Ground::Bare, run: true }, at(0.0, 0.0), 1.0);
        assert_eq!((m.voices.len(), m.last[3] < 2, m.last[7]), (1, true, usize::MAX));
    }

    #[test]
    fn heard_where_it_is_and_fainter_from_afar() {
        let power = |g: [f32; 2]| (g[0] * g[0] + g[1] * g[1]).sqrt();
        let (left, ahead, right) = (HERE.hears(at(-3.0, 0.0)), HERE.hears(at(0.0, 3.0)), HERE.hears(at(3.0, 0.0)));
        assert!(left[0] > 5.0 * left[1] && left[1] > 0.0 && right[1] > 5.0 * right[0], "{left:?} {right:?}");
        assert!((ahead[0] - ahead[1]).abs() < 1e-6);
        for g in [left, ahead, right] {
            assert!((power(g) - 1.0).abs() < 1e-5, "equal power: {g:?}");
        }
        assert!((power(HERE.hears(at(0.0, 12.0))) - 0.25).abs() < 1e-5);
        assert_eq!(HERE.hears(at(0.0, 40.0)), [0.0; 2]);
        // Past the listener's nose from left to right: no leap.
        let mut was = HERE.hears(at(-1.0, 0.01));
        for i in -99..=100 {
            let g = HERE.hears(at(f64::from(i) * 0.01, 0.01));
            assert!((g[0] - was[0]).abs() < 0.02 && (g[1] - was[1]).abs() < 0.02);
            was = g;
        }
        // Nobody listens yet.
        let g = Ear { at: [0.0; 3], right: [0.0; 3] }.hears(at(5.0, 5.0));
        assert!((power(g) - 1.0).abs() < 1e-5 && g[0] == g[1]);
    }

    #[test]
    fn many_at_once_stay_below_full_scale() {
        let mut m = Mixer::new(bank(2), 5);
        for _ in 0..40 {
            m.start(Sound::Sit, at(0.0, 1.0), 1.0);
        }
        assert_eq!(m.voices.len(), VOICES);
        for v in &mut m.voices {
            v.gain *= 4.0;
        }
        let peak = (0..100).flat_map(|_| m.block(&HERE, 1.0)).flatten().fold(0.0, |a: f32, x| a.max(x.abs()));
        assert!(peak > 0.6 && peak < 1.0, "{peak}");
        assert_eq!((limit(0.5), limit(-0.5)), (0.5, -0.5));
    }

    #[test]
    fn a_scene_without_clicks() {
        // Ten steps from left to right, two swishes and a sitting down, while the listener turns.
        let mut m = Mixer::new(bank(4), 11);
        let source = m.bank.0.iter().flatten().map(|f| steepest(f.iter().copied())).fold(0.0, f32::max);
        let (mut out, mut most) = (vec![], 0);
        for b in 0..700 {
            if b % 50 == 0 && b < 500 {
                m.start(Sound::Step { ground: Ground::Soil, run: false }, at(f64::from(b) * 0.012 - 3.0, 3.0), 0.5);
            }
            if b == 120 || b == 330 {
                m.start(Sound::Tail, at(0.0, 3.0), 0.6);
            }
            if b == 540 {
                m.start(Sound::Sit, at(3.0, 3.0), 1.0);
            }
            most = most.max(m.voices.len());
            let turn = b as f32 * 0.002;
            out.extend(m.block(&Ear { right: [turn.cos(), turn.sin(), 0.0], ..HERE }, 1.0));
        }
        assert!(most >= 3 && m.voices.is_empty());
        for side in 0..2 {
            // At most three steep moments can fall together, each 4 % faster than its file.
            let jump = steepest(out.iter().map(|o| o[side]));
            assert!(jump > 0.0 && jump < 1.5 * source, "{jump} against {source}");
        }
        let loud = |side: usize, from: usize| out[from * BLOCK..(from + 10) * BLOCK].iter().map(|o| o[side] * o[side]).sum::<f32>();
        assert!(loud(0, 0) > 2.0 * loud(1, 0) && loud(1, 540) > loud(0, 540));
    }

    #[test]
    fn a_player_that_dies_or_is_missing_is_an_error_and_no_more() {
        no_sigpipe();
        // (It refuses the word and leaves.)
        let Ok(mut p) = Player::start(&["--no-such-word"]) else { return };
        let failed = (0..2000).any(|_| p.write(&[[0.0; 2]; BLOCK]).is_err());
        assert!(failed);
    }

    // --- her feet

    /// Feet that walk at `speed` with `cadence` steps a second: each stands for `stands` of its time and then swings on in an arc.
    /// Returns what was heard and how many landings there were in `secs`.
    fn walk(speed: f64, cadence: f64, stands: f64, lift: f64, secs: f64, rate: f64) -> (Vec<(f64, Down)>, usize) {
        let period = 2.0 / cadence;
        let foot = |t: f64, half: f64| {
            let u = t / period + half;
            let (n, p) = (u.floor(), u.fract());
            let s = ((p - stands) / (1.0 - stands)).max(0.0);
            [0.1 * (half * 4.0 - 1.0), (n - half + s * s * (3.0 - 2.0 * s)) * speed * period, 5.0 + 0.09 + lift * (s * std::f64::consts::PI).sin()]
        };
        let (mut f, mut out) = (Feet::default(), vec![]);
        for i in 0..(secs * rate) as usize {
            let t = i as f64 / rate;
            if let Some(d) = f.tick([foot(t, 0.0), foot(t, 0.5)], (1.0 / rate) as f32, true) {
                out.push((t, d));
            }
        }
        (out, (secs * cadence) as usize)
    }

    #[test]
    fn every_step_is_heard_once_whatever_the_frame_rate() {
        for rate in [30.0, 60.0, 144.0] {
            for (speed, cadence, stands, lift, runs) in [(1.0, 1.7, 0.62, 0.1, false), (1.6, 2.1, 0.6, 0.15, false), (5.0, 3.0, 0.38, 0.4, true), (7.0, 4.0, 0.35, 0.5, true)] {
                let (heard, steps) = walk(speed, cadence, stands, lift, 10.0, rate);
                assert!(heard.len().abs_diff(steps) <= 2, "{speed} m/s at {rate}: {} of {steps}", heard.len());
                for w in heard.windows(2) {
                    assert_ne!(w[0].1.left, w[1].1.left, "one foot after the other");
                }
                assert!(heard.iter().skip(1).all(|(_, d)| d.run == runs), "{speed} m/s at {rate}");
            }
        }
        let hard = |v: (Vec<(f64, Down)>, usize)| v.0[4].1.hard;
        assert!(hard(walk(5.0, 3.0, 0.38, 0.4, 5.0, 60.0)) > hard(walk(1.4, 2.0, 0.6, 0.15, 5.0, 60.0)) + 0.2);
    }

    fn heard(mut place: impl FnMut(f64) -> [[f64; 3]; 2], grounded: bool) -> usize {
        let mut f = Feet::default();
        (0..600).filter(|i| f.tick(place(f64::from(*i) / 60.0), 1.0 / 60.0, grounded).is_some()).count()
    }

    #[test]
    fn standing_turning_a_little_and_being_carried_are_silent() {
        let stand = [[-0.1, 0.0, 0.09], [0.1, 0.0, 0.09]];
        let sways = |t: f64| stand.map(|p| [p[0] + 0.02 * (t * 2.0).sin(), p[1] + 0.01 * (t * 3.0).cos(), p[2]]);
        assert_eq!(heard(sways, true), 0);
        // Now and then a foot is put a hand's breadth further on.
        let shuffles = |t: f64| {
            let s = ((t % 1.0) / 0.3).min(1.0);
            [[-0.1, 0.12 * (t.floor() + s), 0.09 + 0.04 * (s * std::f64::consts::PI).sin()], [0.1, 0.12 * t.floor(), 0.09]]
        };
        assert_eq!(heard(shuffles, true), 0);
        // In something that drives, bounces and brakes.
        let drives = |t: f64| stand.map(|p| [p[0], p[1] + 8.0 * (t * 0.8).sin(), p[2] + 0.1 * (t * 5.0).sin()]);
        assert_eq!((heard(drives, true), heard(drives, false)), (0, 0));
        // Pedalling: not on the ground.
        let pedals = |t: f64| [0.0, 3.14].map(|o| [0.0, 5.0 * t + 0.17 * (t * 8.0 + o).cos(), 0.4 + 0.17 * (t * 8.0 + o).sin()]);
        assert_eq!(heard(pedals, false), 0);
        // Put somewhere else.
        assert_eq!(heard(|t| stand.map(|p| [p[0] + 50.0 * t.floor(), p[1], p[2] + 9.0 * t.floor()]), true), 0);
    }

    #[test]
    fn stairs_and_long_frames_change_nothing() {
        // Up the stairs, two at a time: each foot rises 44 cm and comes down the last 10 of them.
        let foot = |t: f64, half: f64| {
            let u = t / 1.1 + half;
            let (n, s) = (u.floor(), ((u.fract() - 0.55) / 0.45).max(0.0));
            let s = s * s * (3.0 - 2.0 * s);
            [0.1 * (half * 4.0 - 1.0), (n - half + s) * 0.6, (n - half + s) * 0.34 + 0.25 * (s * std::f64::consts::PI).sin()]
        };
        let n = heard(|t| [foot(t, 0.0), foot(t, 0.5)], true);
        assert!(n.abs_diff(18) <= 2, "{n}");
        // Running, and every half second a frame in which she got twice as far as its length says.
        let (mut f, mut t, mut out) = (Feet::default(), 0.0, vec![]);
        for i in 0..600 {
            t += if i % 31 == 0 { 0.034 } else { 0.017 };
            let foot = |half: f64| {
                let u = t / 0.55 + half;
                let s = ((u.fract() - 0.35) / 0.65).max(0.0);
                [0.0, (u.floor() - half + s * s * (3.0 - 2.0 * s)) * 3.3, 0.4 * (s * std::f64::consts::PI).sin()]
            };
            out.extend(f.tick([foot(0.0), foot(0.5)], 0.017, true));
        }
        assert!(out.len().abs_diff((t / 0.275) as usize) <= 2, "{} of {}", out.len(), t / 0.275);
        assert!(out.windows(2).all(|w| w[0].left != w[1].left));
    }

    #[test]
    fn a_landing_is_one_sound() {
        let mut f = Feet::default();
        let mut all = vec![];
        for i in 0..180 {
            let t = f64::from(i) / 60.0;
            // Up at one second, down again 0.6 s later.
            let u = (t - 1.0).clamp(0.0, 0.6);
            let z = 0.09 + 0.5 * 9.8 * u * (0.6 - u);
            all.extend(f.tick([[-0.1, 0.0, z], [0.1, 0.0, z]], 1.0 / 60.0, z < 0.1).map(|d| (t, d)));
        }
        assert_eq!(all.len(), 1, "{all:?}");
        assert!((all[0].0 - 1.6).abs() < 0.05 && all[0].1.hard > 0.4);
        // Nonsense does nothing.
        assert_eq!(f.tick([[f64::NAN; 3]; 2], 0.016, true), None);
        assert_eq!(f.tick([[0.0; 3]; 2], 0.0, true), None);
    }

    // --- her tail

    /// Swishes of a tail that swings `wags` times a second from side to side, the tip at most at `speed`.
    fn wags(speed: f32, wags: f32, secs: f32, rate: f32) -> Vec<(f32, f32)> {
        let mut s = Swish::default();
        (0..(secs * rate) as usize).filter_map(|i| {
            let t = i as f32 / rate;
            s.tick(speed * (t * wags * std::f32::consts::PI).sin().abs(), 1.0 / rate).map(|g| (t, g))
        }).collect()
    }

    #[test]
    fn small_movements_of_the_tail_are_silent() {
        assert!(wags(2.0, 1.5, 60.0, 60.0).is_empty());
        let mut s = Swish::default();
        assert!((0..600).all(|_| s.tick(0.3, 0.016).is_none()));
        assert_eq!(s.tick(f32::NAN, 0.016), None);
    }

    #[test]
    fn a_stroke_is_heard_and_a_faster_one_louder() {
        let (soft, hard) = (wags(3.5, 1.0, 0.9, 60.0), wags(7.0, 1.0, 0.9, 60.0));
        assert_eq!((soft.len(), hard.len()), (1, 1));
        assert!(soft[0].1 < hard[0].1 && hard[0].1 <= 1.0 && soft[0].1 >= 0.3, "{soft:?} {hard:?}");
        // Before the stroke is at its fastest.
        assert!(soft[0].0 < 0.5 && hard[0].0 < 0.3);
    }

    #[test]
    fn long_wagging_is_heard_less_and_less() {
        for rate in [30.0, 60.0, 144.0] {
            let all = wags(4.5, 3.0, 60.0, rate);
            assert!(all.windows(2).all(|w| w[1].0 - w[0].0 >= PAUSE), "{all:?}");
            let within = |a: f32, b: f32| all.iter().filter(|s| s.0 >= a && s.0 < b).count();
            // (180 strokes.)
            assert!(within(0.0, 6.0) >= 4 && within(48.0, 60.0) <= 3 && all.len() <= 22, "{rate}: {all:?}");
            assert!(all.last().unwrap().1 < 0.75 * all[0].1);
        }
    }
}
