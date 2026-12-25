//! Face animation for a private native mesh: the model's own face shapes (a `.morph` file beside the
//! model), mixed anew each frame.
//!
//! * What the game does with the original's face shows on hers. Its face bones shift and turn from the
//!   skeleton's rest pose ([`Signals`]); [`read_face`] says what that means (a smile, a squint, a
//!   pucker) and drives her shapes with it, stronger than on the original: hers is a drawn face.
//! * An expression chosen in the menu ([`EXPRESSIONS`]) lies over that until another is chosen. She
//!   still blinks, talks and looks about.
//! * Blinks come from the game's eyelids when they move, otherwise from a natural random timer.
//!
//! Shapes go by one set of names for every model ([`Ch`]; `face_shapes` in tools/vr_holo_rig.py makes
//! them). What a model lacks is made of what it has ([`INSTEAD`]) or left out. Offsets are written into
//! the flex range like the hair (head-rigid vertices only); normals stay as they are.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

use viper_rt::sys::Mutex;

use crate::skin_slots::MAKES;
use crate::facial::{bones, quat_mul, FacialPose, FacialPreset, SkeletonBufferView, TransformV};
use crate::native_mesh::{skeleton_bone_index, BuiltSoaVb};

type V3 = [f32; 3];

/// Face shapes beside the model (`<stem>.morph`): name -> (glb vertex, glb-space offset).
pub static FACE_SHAPES: Mutex<Option<FaceShapes>> = Mutex::new(None);
/// toml `face_hold` (test): bit 0 holds the eyes shut, bit 1 the mouth open.
pub static FACE_HOLD: AtomicU32 = AtomicU32::new(0);
/// toml `face_animation` (default on).
pub static FACE_ANIMATION: AtomicBool = AtomicBool::new(true);
/// Where the model's mouth is in the rest pose, object space (between the lips, at their front).
pub static MOUTH: Mutex<Option<V3>> = Mutex::new(None);
/// The expression shown, a place in [`EXPRESSIONS`], and how strongly (thousandths).
static SHOWN: AtomicUsize = AtomicUsize::new(0);
static STRENGTH: AtomicU32 = AtomicU32::new(1000);
/// What the toml's single `facial_...` values add.
static ADDED: Mutex<Mix> = Mutex::new([0.0; N]);

#[derive(Clone, Default)]
pub struct FaceShapes {
    pub shapes: Vec<(String, Vec<(u32, V3)>)>,
    /// glb vertices kept on their own bones (the necklace): no helper weights, no joint correction.
    pub rigid: alloc::collections::BTreeSet<u32>,
}

impl FaceShapes {
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()?.trim() != "holo-morph 1" {
            return None;
        }
        let mut shapes = Vec::new();
        let mut rigid = alloc::collections::BTreeSet::new();
        for l in lines {
            let mut t = l.split_ascii_whitespace();
            match t.next() {
                Some("morph") => {}
                Some("rigid") => {
                    rigid.extend(t.filter_map(|x| x.parse::<u32>().ok()));
                    continue;
                }
                _ => continue,
            }
            let name = String::from(t.next()?);
            let nums: Vec<f32> = t.filter_map(|x| x.parse().ok()).collect();
            let v = nums.chunks_exact(4).map(|c| (c[0] as u32, [c[1], c[2], c[3]])).collect();
            shapes.push((name, v));
        }
        (!shapes.is_empty()).then_some(Self { shapes, rigid })
    }

    pub fn vertices(&self) -> impl Iterator<Item = u32> + '_ {
        self.shapes.iter().flat_map(|s| s.1.iter().map(|e| e.0))
    }

    fn get(&self, name: &str) -> Option<&[(u32, V3)]> {
        self.shapes.iter().find(|s| s.0 == name).map(|s| s.1.as_slice()).filter(|v| !v.is_empty())
    }

    /// Whether the model has a shape itself, if need be as half of one for both sides.
    fn has(&self, ch: Ch) -> bool {
        self.get(NAMES[ch as usize]).is_some() || older(ch).iter().any(|n| self.get(n).is_some())
    }
}

/// How models made before the shapes had sides call them.
fn older(ch: Ch) -> &'static [&'static str] {
    match ch {
        Ch::BlinkL | Ch::BlinkR => &["blink"],
        Ch::EyeSmileL => &["wink_l", "eye_smile"],
        Ch::EyeSmileR => &["wink_r", "eye_smile"],
        _ => &[],
    }
}

// --- What a face is mixed from ----------------------------------------------------------------------------

macro_rules! channels {
    ($($id:ident $name:literal)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Ch { $($id),* }
        /// As the `.morph` files call them.
        const NAMES: &[&str] = &[$($name),*];
        const CHANNELS: &[Ch] = &[$(Ch::$id),*];
    };
}
// (Pairs first, her left before her right.)
channels! {
    BlinkL "blink_l" BlinkR "blink_r"
    EyeSmileL "eye_smile_l" EyeSmileR "eye_smile_r"
    EyeHalfL "eye_half_l" EyeHalfR "eye_half_r"
    EyeSoftL "eye_soft_l" EyeSoftR "eye_soft_r"
    EyeWideL "eye_wide_l" EyeWideR "eye_wide_r"
    EyeSharpL "eye_sharp_l" EyeSharpR "eye_sharp_r"
    BrowUpL "brow_up_l" BrowUpR "brow_up_r"
    BrowDownL "brow_down_l" BrowDownR "brow_down_r"
    BrowAngryL "brow_angry_l" BrowAngryR "brow_angry_r"
    BrowSadL "brow_sad_l" BrowSadR "brow_sad_r"
    BrowWorryL "brow_worry_l" BrowWorryR "brow_worry_r"
    BrowSulkL "brow_sulk_l" BrowSulkR "brow_sulk_r"
    CornerUpL "corner_up_l" CornerUpR "corner_up_r"
    CornerDownL "corner_down_l" CornerDownR "corner_down_r"
    LookLeft "look_left" LookRight "look_right" LookUp "look_up" LookDown "look_down"
    IrisSmall "iris_small"
    Smile "smile" SmileOpen "smile_open" Grin "grin" Smug "smug"
    Frown "frown" Shout "shout" Gasp "gasp" MouthShy "mouth_shy"
    A "a" I "i" U "u" E "e" O "o"
    BrowFront "brow_front"
    Blush "blush"
}
const N: usize = NAMES.len();
const PAIRED: usize = Ch::LookLeft as usize;
const BROWS: core::ops::Range<usize> = Ch::BrowUpL as usize..Ch::CornerUpL as usize;
/// How much of each.
type Mix = [f32; N];

/// What stands in for a shape a model lacks: the first of these it has all of.
const INSTEAD: &[(Ch, &[&[(Ch, f32)]])] = &[
    (Ch::EyeHalfL, &[&[(Ch::BlinkL, 0.45)]]),
    (Ch::EyeHalfR, &[&[(Ch::BlinkR, 0.45)]]),
    (Ch::EyeSoftL, &[&[(Ch::BlinkL, 0.18)]]),
    (Ch::EyeSoftR, &[&[(Ch::BlinkR, 0.18)]]),
    (Ch::BrowSadL, &[&[(Ch::BrowWorryL, 0.8)]]),
    (Ch::BrowSadR, &[&[(Ch::BrowWorryR, 0.8)]]),
    (Ch::BrowWorryL, &[&[(Ch::BrowSadL, 1.0)]]),
    (Ch::BrowWorryR, &[&[(Ch::BrowSadR, 1.0)]]),
    (Ch::BrowSulkL, &[&[(Ch::BrowAngryL, 0.5)]]),
    (Ch::BrowSulkR, &[&[(Ch::BrowAngryR, 0.5)]]),
    (Ch::CornerUpL, &[&[(Ch::Smile, 0.5)]]),
    (Ch::CornerUpR, &[&[(Ch::Smile, 0.5)]]),
    (Ch::CornerDownL, &[&[(Ch::Frown, 0.45)]]),
    (Ch::CornerDownR, &[&[(Ch::Frown, 0.45)]]),
    (Ch::SmileOpen, &[&[(Ch::Smile, 1.0), (Ch::A, 0.6)]]),
    (Ch::Grin, &[&[(Ch::I, 0.9)], &[(Ch::A, 0.4)]]),
    (Ch::Smug, &[&[(Ch::Smile, 0.8)]]),
    (Ch::Frown, &[&[(Ch::CornerDownL, 0.9), (Ch::CornerDownR, 0.9)]]),
    (Ch::MouthShy, &[&[(Ch::CornerDownL, 0.5), (Ch::CornerDownR, 0.5)], &[(Ch::Frown, 0.5)]]),
    (Ch::Shout, &[&[(Ch::A, 0.7)]]),
    (Ch::Gasp, &[&[(Ch::A, 0.8)]]),
    (Ch::I, &[&[(Ch::A, 0.4)]]),
    (Ch::E, &[&[(Ch::I, 0.8)], &[(Ch::A, 0.5)]]),
    (Ch::U, &[&[(Ch::O, 0.7)]]),
];

/// A face to choose. Mixed as the makers of the two VR games did it where they have such a one (their
/// animations hold these for seconds on end).
pub struct Expression {
    /// In the settings file (`facial_preset`).
    pub id: &'static str,
    /// In the menu.
    pub label: &'static str,
    /// How much of what; one of a pair stands for both.
    mix: &'static [(Ch, f32)],
    /// Of a pair only this one.
    one: &'static [(Ch, f32)],
    /// Without any of these the face would look like her usual one: not offered then.
    needs: &'static [Ch],
}

const NOTHING: Expression = Expression { id: "", label: "", mix: &[], one: &[], needs: &[] };
/// The first is the game's own face.
pub const EXPRESSIONS: &[Expression] = &[
    Expression { id: "neutral", label: "As the game has it", ..NOTHING },
    Expression { id: "gentle", label: "Gentle smile", mix: &[(Ch::Smile, 1.0), (Ch::EyeSoftL, 0.55), (Ch::BrowDownL, 0.5)], needs: &[Ch::Smile], ..NOTHING },
    Expression { id: "happy", label: "Happy", mix: &[(Ch::Smile, 1.0), (Ch::EyeSmileL, 1.0)], needs: &[Ch::EyeSmileL], ..NOTHING },
    Expression { id: "laughing", label: "Laughing", mix: &[(Ch::SmileOpen, 1.0), (Ch::EyeSmileL, 1.0), (Ch::BrowUpL, 0.35)], needs: &[Ch::EyeSmileL], ..NOTHING },
    Expression {
        id: "smirk",
        label: "Smug",
        mix: &[(Ch::Smug, 1.0), (Ch::BrowAngryL, 1.0), (Ch::BrowDownL, 0.54), (Ch::EyeSharpL, 0.56), (Ch::EyeSoftL, 0.4)],
        needs: &[Ch::Smug],
        ..NOTHING
    },
    Expression { id: "unimpressed", label: "Unimpressed", mix: &[(Ch::BrowDownL, 0.6), (Ch::EyeHalfL, 1.0), (Ch::MouthShy, 1.0)], needs: &[Ch::EyeHalfL], ..NOTHING },
    Expression { id: "sulking", label: "Sulking", mix: &[(Ch::BrowSulkL, 1.0), (Ch::EyeHalfL, 0.5), (Ch::Frown, 1.0), (Ch::LookLeft, 0.8), (Ch::LookDown, 0.2)], needs: &[Ch::BrowSulkL], ..NOTHING },
    Expression {
        id: "angry",
        label: "Angry",
        mix: &[(Ch::BrowAngryL, 1.0), (Ch::BrowDownL, 0.6), (Ch::EyeSharpL, 1.0), (Ch::EyeSoftL, 0.6), (Ch::CornerDownL, 1.0)],
        needs: &[Ch::BrowAngryL],
        ..NOTHING
    },
    Expression { id: "sad", label: "Sad", mix: &[(Ch::BrowWorryL, 1.0), (Ch::EyeSoftL, 1.0), (Ch::Frown, 0.6), (Ch::CornerDownL, 0.5), (Ch::LookDown, 0.6)], needs: &[Ch::BrowWorryL, Ch::BrowSadL], ..NOTHING },
    Expression {
        id: "surprised",
        label: "Surprised",
        mix: &[(Ch::BrowUpL, 1.0), (Ch::EyeWideL, 1.0), (Ch::Gasp, 0.75), (Ch::IrisSmall, 0.35)],
        needs: &[Ch::EyeWideL],
        ..NOTHING
    },
    Expression { id: "wink_left", label: "Wink, left eye", mix: &[(Ch::Smile, 1.0)], one: &[(Ch::EyeSmileL, 1.0), (Ch::BrowDownL, 0.4), (Ch::BrowUpR, 0.3)], needs: &[Ch::EyeSmileL] },
    Expression { id: "wink_right", label: "Wink, right eye", mix: &[(Ch::Smile, 1.0)], one: &[(Ch::EyeSmileR, 1.0), (Ch::BrowDownR, 0.4), (Ch::BrowUpL, 0.3)], needs: &[Ch::EyeSmileR] },
    Expression { id: "tipsy", label: "Tipsy", mix: &[(Ch::Smile, 0.9), (Ch::EyeHalfL, 0.6), (Ch::EyeSoftL, 0.3), (Ch::BrowWorryL, 0.45)], needs: &[Ch::EyeHalfL, Ch::Smile], ..NOTHING },
    Expression { id: YAWNING, label: "Yawning", mix: &[(Ch::Gasp, 0.9), (Ch::A, 0.35), (Ch::BlinkL, 1.0), (Ch::BrowWorryL, 0.6)], needs: &[Ch::A], ..NOTHING },
    Expression { id: ASLEEP, label: "Asleep", mix: &[(Ch::BlinkL, 1.0), (Ch::Smile, 0.3)], needs: &[Ch::BlinkL], ..NOTHING },
    Expression { id: TALKING, label: "Talking", needs: &[Ch::A], ..NOTHING },
];
const TALKING: &str = "talking";
/// Only while she yawns: nothing to walk about with.
const YAWNING: &str = "yawning";
/// The same: only while she dozes.
const ASLEEP: &str = "asleep";

impl Expression {
    fn mix(&self) -> Mix {
        let mut m = [0.0; N];
        for &(c, v) in self.mix {
            let c = c as usize;
            m[c] = v;
            if c < PAIRED {
                m[c ^ 1] = v;
            }
        }
        for &(c, v) in self.one {
            m[c as usize] = v;
        }
        m
    }
}

/// Has her show an expression (by its id; the game's own face for one that isn't there), `strength`: 1 as
/// it is meant.
pub fn show(id: &str, strength: f32) {
    let find = |id: &str| EXPRESSIONS.iter().position(|e| e.id.eq_ignore_ascii_case(id.trim()));
    // ("wink left", "smile" and the like: what the settings file always took.)
    let i = find(id).or_else(|| find(FacialPreset::from_name(id).name())).unwrap_or(0);
    STRENGTH.store((strength.clamp(0.0, 1.5) * 1000.0) as u32, Relaxed);
    if SHOWN.swap(i, Relaxed) != i {
        crate::log!("face: {}", EXPRESSIONS[i].label);
    }
}

pub fn shown() -> &'static Expression {
    &EXPRESSIONS[SHOWN.load(Relaxed).min(EXPRESSIONS.len() - 1)]
}

/// Whether the model read last has a face of its own (the original's needn't be posed then).
pub fn has_shapes() -> bool {
    FACE_ANIMATION.load(Relaxed) && FACE_SHAPES.lock().is_some()
}

/// The expressions the model read last can show.
pub fn offered() -> Vec<&'static Expression> {
    let shapes = FACE_SHAPES.lock();
    let Some(s) = shapes.as_ref().filter(|_| FACE_ANIMATION.load(Relaxed)) else { return Vec::new() };
    EXPRESSIONS.iter().filter(|e| e.id != YAWNING && e.id != ASLEEP).filter(|e| e.needs.is_empty() || e.needs.iter().any(|&c| s.has(c))).collect()
}

/// The toml's single values (`facial_smile` and so on), on top of everything.
pub fn add(p: &FacialPose) {
    let mut m = [0.0; N];
    let mut put = |c: Ch, v: f32| {
        let c = c as usize;
        m[c] = (v * p.intensity).clamp(0.0, 1.0);
        if c < PAIRED && c != Ch::BlinkL as usize && c != Ch::BlinkR as usize {
            m[c ^ 1] = m[c];
        }
    };
    put(Ch::A, p.jaw_open);
    put(Ch::Smile, p.smile);
    put(Ch::CornerDownL, -p.smile);
    put(Ch::BrowUpL, p.brow_raise);
    put(Ch::BrowAngryL, -p.brow_raise);
    put(Ch::BlinkL, p.blink_left);
    put(Ch::BlinkR, p.blink_right);
    put(Ch::LookLeft, p.eye_yaw);
    put(Ch::LookRight, -p.eye_yaw);
    put(Ch::LookUp, p.eye_pitch);
    put(Ch::LookDown, -p.eye_pitch);
    put(Ch::U, p.lip_pucker);
    *ADDED.lock() = m;
}

// --- The game's face --------------------------------------------------------------------------------------

/// How far the game's face bones are from the skeleton's rest pose, within their parents: shifts in
/// millimetres and turns in degrees, both x her left, y up, z forward. On Lucia everything is 0 on a calm
/// face. (Pairs: her left, her right.)
#[derive(Clone, Copy, Default, Debug)]
pub struct Signals {
    /// Open.
    pub jaw: f32,
    /// Shut: about 45.
    pub lids: [f32; 2],
    /// To her left, down.
    pub gaze: [f32; 2],
    /// Middle of the upper and of the lower lip.
    pub upper: V3,
    pub lower: V3,
    pub corner: [V3; 2],
    pub cheek: [V3; 2],
    pub brow_in: [V3; 2],
    pub brow_out: [V3; 2],
}

/// What that says.
#[derive(Clone, Copy, Debug)]
struct Said {
    mix: Mix,
    lids: [f32; 2],
    open: f32,
    /// Lips pushed forward, or drawn wide, while talking.
    round: f32,
    wide: f32,
}

fn line(v: f32, a: f32, b: f32) -> f32 {
    ((v - a) / (b - a)).clamp(0.0, 1.0)
}
fn ramp(v: f32, a: f32, b: f32) -> f32 {
    let u = line(v, a, b);
    u * u * (3.0 - 2.0 * u)
}

/// Measured on Lucia through the seven faces of the phone's selfie camera. (There: 1 calm, 2 a soft
/// smile, 3 serious, 4 lips pushed out and eyes narrowed, 5 a faint smirk, 6 a sneer, 7 a friendly smile.)
fn read_face(s: &Signals) -> Said {
    let mut m = [0.0f32; N];
    let pucker = ramp((s.upper[2] + s.lower[2]) * 0.5, 3.2, 7.0);
    let sneer = ramp(s.upper[1], 3.2, 5.6) * (1.0 - pucker);
    let mut smile = [0.0f32; 2];
    let mut lift = [0.0f32; 2];
    let mut lids = [0.0f32; 2];
    for i in 0..2 {
        let left = if i == 0 { 1.0 } else { -1.0 };
        let corner = s.corner[i][1] - 0.5 * s.upper[1];
        smile[i] = (0.55 * ramp(s.cheek[i][2], 1.4, 5.0) + 0.45 * ramp(corner, 0.6, 2.6)).clamp(0.0, 1.0) * (1.0 - pucker);
        m[Ch::CornerDownL as usize + i] = ramp(-corner, 0.4, 2.2) * (1.0 - pucker);
        lift[i] = (s.brow_in[i][1] + s.brow_out[i][1]) * 0.5;
        // Drawn together over the nose.
        let knit = (-left * s.brow_in[i][0]).max(0.0);
        m[Ch::BrowUpL as usize + i] = line(lift[i], 1.3, 6.5);
        m[Ch::BrowAngryL as usize + i] = line((-lift[i]).max(0.0) + knit, 0.35, 1.9);
        lids[i] = line(s.lids[i], 9.0, 34.0);
        m[Ch::EyeHalfL as usize + i] = line(s.lids[i], 2.5, 9.5) * 0.75;
        m[Ch::EyeSoftL as usize + i] = ramp(s.cheek[i][2], 4.6, 7.2) * 0.6 * (1.0 - m[Ch::EyeHalfL as usize + i]);
    }
    let both = smile[0].min(smile[1]);
    // Closed lips and quiet brows make a smile a smirk.
    let smug = (smile[0] + smile[1]) * 0.5 * (1.0 - ramp(s.jaw, 0.5, 1.3)) * (1.0 - ramp((lift[0] + lift[1]) * 0.5, 0.3, 1.2)) * (1.0 - sneer);
    let plain = (1.0 - smug) * (1.0 - sneer);
    // Lips held firm.
    let firm = 0.45 * ramp((s.corner[0][2] + s.corner[1][2]) * 0.5, 0.8, 2.2) * (1.0 - smile[0].max(smile[1])) * (1.0 - pucker) * (1.0 - sneer);
    m[Ch::Smile as usize] = both * plain;
    m[Ch::Smug as usize] = smug;
    m[Ch::Frown as usize] = pucker;
    m[Ch::Grin as usize] = 0.45 * sneer;
    for i in 0..2 {
        m[Ch::CornerUpL as usize + i] = (smile[i] - both) * plain;
        let down = &mut m[Ch::CornerDownL as usize + i];
        *down = (down.max(firm) * (1.0 - both) + 0.6 * sneer).min(1.0);
        m[Ch::EyeHalfL as usize + i] = (m[Ch::EyeHalfL as usize + i] + 0.35 * smug).min(1.0);
        m[Ch::BrowAngryL as usize + i] = (m[Ch::BrowAngryL as usize + i] + 0.6 * smug).min(1.0);
        m[Ch::BrowDownL as usize + i] = 0.4 * smug;
    }
    // (Lips part a little in a smile; that is not talking.)
    let parted = s.upper[1] - s.lower[1] + 1.4 * s.jaw;
    let open = ((s.jaw - 4.5) / 10.0).max((parted - 9.0) / 16.0).clamp(0.0, 1.0);
    Said {
        mix: m,
        lids,
        open,
        round: ramp((s.upper[2] + s.lower[2]) * 0.5, 1.5, 5.0),
        wide: ramp((s.corner[0][0] - s.corner[1][0]) * 0.5, 1.5, 4.5),
    }
}

/// The bones the signals come from, with their rest within the parent.
struct Marks([Option<(usize, TransformV)>; 15]);

impl Marks {
    fn find(skel: usize, view: &SkeletonBufferView) -> Self {
        let one = |id: u32| {
            let b = skeleton_bone_index(skel, id).filter(|&i| i >= 0)? as usize;
            Some((b, view.read_bind_local(b)?))
        };
        let any = |ids: &[u32]| ids.iter().find_map(|&id| one(id));
        Self([
            any(bones::JAW_ALIASES),
            any(bones::L_EYELID_UPPER_OUTER_ALIASES),
            any(bones::R_EYELID_UPPER_OUTER_ALIASES),
            one(bones::L_EYE),
            one(bones::R_EYE),
            one(bones::LIP_UPPER_MIDDLE),
            one(bones::LIP_LOWER_MIDDLE),
            one(bones::L_LIP_CORNER),
            one(bones::R_LIP_CORNER),
            one(bones::L_CHEEK_OUTER),
            one(bones::R_CHEEK_OUTER),
            one(bones::L_EYEBROW_INNER),
            one(bones::R_EYEBROW_INNER),
            one(bones::L_EYEBROW_OUTER),
            one(bones::R_EYEBROW_OUTER),
        ])
    }

    fn read(&self, view: &SkeletonBufferView) -> Signals {
        let now = |k: usize| {
            let (b, rest) = self.0[k].as_ref()?;
            let l = view.read_local(view.bone_to_slot(*b)?)?;
            (l.trans[..3].iter().chain(&l.rot).all(|v| v.is_finite())).then_some((l, rest))
        };
        let shift = |k: usize| now(k).map_or([0.0; 3], |(l, r)| core::array::from_fn(|i| (l.trans[i] - r.trans[i]) * 1000.0));
        let turn = |k: usize| now(k).map_or([0.0; 3], |(l, r)| {
            let q = quat_mul([-r.rot[0], -r.rot[1], -r.rot[2], r.rot[3]], l.rot);
            let w = if q[3] < 0.0 { -1.0 } else { 1.0 };
            let s = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
            let a = if s > 1e-6 { 2.0 * s.atan2(q[3] * w).to_degrees() / s * w } else { 0.0 };
            [q[0] * a, q[1] * a, q[2] * a]
        });
        let (l, r) = (turn(3), turn(4));
        Signals {
            jaw: turn(0)[0],
            lids: [turn(1)[0], turn(2)[0]],
            gaze: [(l[1] + r[1]) * 0.5, (l[0] + r[0]) * 0.5],
            upper: shift(5),
            lower: shift(6),
            corner: [shift(7), shift(8)],
            cheek: [shift(9), shift(10)],
            brow_in: [shift(11), shift(12)],
            brow_out: [shift(13), shift(14)],
        }
    }
}

// --- On the mesh ------------------------------------------------------------------------------------------

pub struct FaceAnim {
    /// The vertices her shapes move: place in the flex range, rest position (vertex space).
    verts: Vec<(usize, V3)>,
    /// Per channel the shape, as offsets of `verts` (vertex space). Empty: the model has none.
    own: Vec<Vec<(u32, V3)>>,
    instead: Vec<&'static [(Ch, f32)]>,
    /// How far a gaze shape moves the irises, metres.
    reach: Mix,
    place: Vec<V3>,
    origin: V3,
    scale: V3,
    skel: usize,
    marks: Marks,
    // Signals and state.
    t: f32,
    next_blink: f32,
    seed: u32,
    /// What the game's face says and what the menu's expression adds, both faded; how much of the
    /// game's is kept.
    game: Mix,
    set: Mix,
    free: f32,
    /// Something at her mouth, and how good it was.
    meal: [f32; 2],
    /// The blush there should be, and the one there is.
    blush: [f32; 2],
    /// How quickly one expression turns into another, s.
    pace: f32,
    gaze: [f32; 2],
    open: f32,
    vowel: [f32; 2],
    jaw_max: f32,
    lid_max: f32,
    game_blinks: u32,
    last_game_blink: f32,
    frames: u32,
}

fn decode(r: u64, o: V3, s: V3) -> V3 {
    let q = [(r >> 8) & 0xffffff, (r & 255) | ((r >> 24) & 0xffff00), r >> 48];
    [o[0] + q[0] as f32 * s[0], o[1] + q[1] as f32 * s[1], o[2] + q[2] as f32 * s[2]]
}
fn swap_xz(v: V3) -> V3 {
    [v[2], v[1], v[0]]
}
fn length(v: V3) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// An expression for the moment (a place in [`EXPRESSIONS`]; 0: none), over the one chosen in the menu: she is
/// startled, or plays a gesture that has a face to it.
pub static MOMENT: AtomicUsize = AtomicUsize::new(0);
/// Thousandths: how much she is eating or drinking, and how good it is.
pub static MEAL: AtomicU32 = AtomicU32::new(0);
pub static RELISH: AtomicU32 = AtomicU32::new(0);
/// Thousandths: how much she blushes, whatever her face says. (tools/holo_blush.py makes the marks: up to
/// about 550 nothing shows, then a flush, from 650 to 850 strokes grow on it.)
pub static BLUSH: AtomicU32 = AtomicU32::new(0);

/// The place of an expression in the list, for [`MOMENT`].
pub fn place_of(id: &str) -> usize {
    EXPRESSIONS.iter().position(|e| e.id == id).unwrap_or(0)
}

/// What she shows now: the moment's face, else the chosen one.
pub fn now_shown() -> &'static Expression {
    match MOMENT.load(Relaxed) {
        0 => shown(),
        i => &EXPRESSIONS[i.min(EXPRESSIONS.len() - 1)],
    }
}

/// The model's shape for a channel: its own, or its half of one for both sides. `side`: +1 if her left is
/// at +x in the file.
fn shape_of(fs: &FaceShapes, ch: Ch, side: f32, positions: &[V3]) -> Vec<(u32, V3)> {
    if let Some(v) = fs.get(NAMES[ch as usize]) {
        return v.to_vec();
    }
    for n in older(ch) {
        let Some(v) = fs.get(n) else { continue };
        if n.starts_with("wink") {
            return v.to_vec();
        }
        let side = if ch as usize & 1 == 0 { side } else { -side };
        return v.iter().filter(|e| positions.get(e.0 as usize).is_some_and(|p| p[0] * side > 0.0)).copied().collect();
    }
    Vec::new()
}

/// On which side of the file her left is, by a shape of that side. (Some files are mirrored; the mod
/// mirrors them back when it fits them in.)
fn left_side(fs: &FaceShapes, positions: &[V3]) -> f32 {
    let v = ["blink_l", "wink_l", "eye_smile_l"].iter().find_map(|n| fs.get(n)).unwrap_or(&[]);
    let x: f32 = v.iter().filter_map(|e| positions.get(e.0 as usize)).map(|p| p[0]).sum();
    if x < 0.0 { -1.0 } else { 1.0 }
}

fn instead(has: impl Fn(Ch) -> bool) -> Vec<&'static [(Ch, f32)]> {
    CHANNELS.iter().map(|&c| {
        if has(c) {
            return &[][..];
        }
        INSTEAD.iter().filter(|e| e.0 == c).flat_map(|e| e.1).copied().find(|l| l.iter().all(|p| has(p.0))).unwrap_or(&[])
    }).collect()
}

impl FaceAnim {
    pub fn new(fs: &FaceShapes, b: &BuiltSoaVb, rest: &[u64], out_base: usize, order: &[u32], positions: &[V3]) -> Option<Self> {
        let hdr = |w: usize| -> Option<f32> { Some(f32::from_le_bytes(b.bytes.get(w * 4..w * 4 + 4)?.try_into().ok()?)) };
        let origin = [hdr(24)?, hdr(25)?, hdr(26)?];
        let scale = [hdr(28)?, hdr(29)?, hdr(30)?];
        let mut built_of = vec![usize::MAX; positions.len()];
        for (k, &i) in order.iter().enumerate() {
            if let Some(s) = built_of.get_mut(i as usize) {
                *s = k;
            }
        }
        let rest_of = |k: usize| -> Option<V3> { Some(decode(*rest.get(k.checked_sub(out_base)?)?, origin, scale)) };
        // glb -> bind space on the face vertices (rigid with the head).
        let mut all: Vec<u32> = fs.vertices().collect();
        all.sort_unstable();
        all.dedup();
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        for &i in &all {
            let k = *built_of.get(i as usize)?;
            if k == usize::MAX {
                continue;
            }
            if let Some(r) = rest_of(k) {
                xs.push(*positions.get(i as usize)?);
                ys.push(swap_xz(r));
            }
        }
        if xs.len() < 16 {
            return None;
        }
        let a = crate::hair_sim::fit_affine(&xs, &ys)?;
        let worst = xs
            .iter()
            .zip(&ys)
            .map(|(x, y)| {
                let p = crate::hair_sim::apply_affine(&a, *x);
                ((p[0] - y[0]).powi(2) + (p[1] - y[1]).powi(2) + (p[2] - y[2]).powi(2)).sqrt()
            })
            .fold(0.0f32, f32::max);
        let lin = |d: V3| -> V3 {
            swap_xz([
                a[0][0] * d[0] + a[0][1] * d[1] + a[0][2] * d[2],
                a[1][0] * d[0] + a[1][1] * d[1] + a[1][2] * d[2],
                a[2][0] * d[0] + a[2][1] * d[1] + a[2][2] * d[2],
            ])
        };
        let side = left_side(fs, positions);
        let mut number: alloc::collections::BTreeMap<usize, u32> = Default::default();
        let mut verts: Vec<(usize, V3)> = Vec::new();
        let mut own: Vec<Vec<(u32, V3)>> = Vec::with_capacity(N);
        let mut reach = [0.0; N];
        for (c, &ch) in CHANNELS.iter().enumerate() {
            let shape = shape_of(fs, ch, side, positions);
            let most = shape.iter().map(|e| length(e.1)).fold(0.0, f32::max);
            let far: Vec<f32> = shape.iter().map(|e| length(e.1)).filter(|&l| l > 0.6 * most).collect();
            reach[c] = far.iter().sum::<f32>() / far.len().max(1) as f32;
            own.push(shape.iter().filter_map(|&(i, d)| {
                let k = *built_of.get(i as usize)?;
                if k == usize::MAX || k < out_base {
                    return None;
                }
                let r = rest_of(k)?;
                let n = *number.entry(k - out_base).or_insert_with(|| {
                    verts.push((k - out_base, r));
                    verts.len() as u32 - 1
                });
                Some((n, lin(d)))
            }).collect());
        }
        if verts.is_empty() {
            return None;
        }
        // Her mouth: the middle of what opens it, as far forward as her lips are there. (The rest pose faces -y.)
        let opens = [Ch::A, Ch::O, Ch::Smile].iter().map(|&c| &own[c as usize]).find(|s| !s.is_empty());
        let mouth = opens.and_then(|s| {
            let (mut at, mut sum) = ([0.0f32; 3], 0.0);
            for (n, d) in s {
                let (p, w) = (swap_xz(verts[*n as usize].1), length(*d));
                sum += w;
                (0..3).for_each(|i| at[i] += p[i] * w);
            }
            let at = at.map(|v| v / sum);
            let front = s.iter().map(|(n, _)| swap_xz(verts[*n as usize].1)).filter(|p| (p[2] - at[2]).abs() < 0.012 && (p[0] - at[0]).abs() < 0.012).map(|p| p[1]).fold(at[1], f32::min);
            (sum > 0.0).then_some([at[0], front + 0.004, at[2] + 0.003])
        });
        crate::log!("face animation: her mouth is at {mouth:.3?} in the rest pose");
        *MOUTH.lock() = mouth;
        let instead = instead(|c| !own[c as usize].is_empty());
        let lacks: Vec<&str> = (0..N).filter(|&c| own[c].is_empty()).map(|c| NAMES[c]).collect();
        crate::log!("face animation: {} vertices, {} shapes (not there: {}), glb fit error {:.1} mm", verts.len(), N - lacks.len(), lacks.join(" "), worst * 1000.0);
        Some(Self {
            place: Vec::with_capacity(verts.len()),
            verts,
            own,
            instead,
            reach,
            origin,
            scale,
            skel: 0,
            marks: Marks([None; 15]),
            t: 0.0,
            next_blink: 2.0,
            seed: 0x1234_5678,
            game: [0.0; N],
            set: [0.0; N],
            free: 1.0,
            meal: [0.0; 2],
            blush: [0.0; 2],
            pace: 0.09,
            gaze: [0.0; 2],
            open: 0.0,
            vowel: [0.0; 2],
            jaw_max: 0.0,
            lid_max: 0.0,
            game_blinks: 0,
            last_game_blink: -100.0,
            frames: 0,
        })
    }

    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / 16_777_216.0
    }

    /// How far shut the random blink has the eyes. While the game blinks her itself there are none.
    fn timer(&mut self, game: f32) -> f32 {
        if game > 0.6 {
            if self.t - self.last_game_blink > 0.25 {
                self.game_blinks += 1;
            }
            self.last_game_blink = self.t;
        }
        if self.t - self.last_game_blink < 8.0 && self.next_blink <= self.t + 0.25 && self.t < self.next_blink {
            self.next_blink = self.t + 2.0;
        }
        let since = self.t - self.next_blink;
        // Close 70 ms, hold 40 ms, open 120 ms.
        match since {
            s if s < 0.0 => 0.0,
            s if s < 0.07 => s / 0.07,
            s if s < 0.11 => 1.0,
            s if s < 0.23 => 1.0 - (s - 0.11) / 0.12,
            _ => {
                self.next_blink = self.t + 2.0 + 4.5 * self.rand();
                0.0
            }
        }
    }

    pub fn step(&mut self, skel: usize, dt: f32, out: &mut [u64]) {
        if !FACE_ANIMATION.load(Relaxed) {
            return;
        }
        let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
        if skel != self.skel {
            self.skel = skel;
            self.marks = Marks::find(skel, &view);
            crate::log!("face animation: {} of 15 of the game's face bones", self.marks.0.iter().flatten().count());
        }
        let s = self.marks.read(&view);
        self.pace = if MAKES.load(Relaxed) != 0 || self.pace > 0.09 && MOMENT.load(Relaxed) == 0 { 0.24 } else { 0.09 };
        self.meal = [MEAL.load(Relaxed) as f32 * 1e-3, RELISH.load(Relaxed) as f32 * 1e-3];
        self.blush[0] = BLUSH.load(Relaxed) as f32 * 1e-3;
        let w = self.weights(&s, dt.clamp(0.0, 0.1), now_shown(), STRENGTH.load(Relaxed) as f32 * 1e-3, &ADDED.lock(), FACE_HOLD.load(Relaxed));
        self.write(&w, out);
        self.frames += 1;
        if self.frames == 120 || self.frames % 1200 == 0 {
            crate::log!("face animation: frame {}, jaw up to {:.1} deg, eyelids up to {:.1}, game blinks {}", self.frames, self.jaw_max, self.lid_max, self.game_blinks);
            crate::dlog!("face animation: {s:.1?}");
            self.jaw_max = 0.0;
            self.lid_max = 0.0;
        }
    }

    /// This frame's share of every shape the model has.
    fn weights(&mut self, s: &Signals, dt: f32, face: &Expression, strength: f32, added: &Mix, hold: u32) -> Mix {
        self.t += dt;
        self.jaw_max = self.jaw_max.max(s.jaw);
        self.lid_max = self.lid_max.max(s.lids[0].max(s.lids[1]));
        let said = read_face(s);
        let toward = |x: &mut f32, to: f32, tau: f32| {
            if to.is_finite() {
                *x += (to - *x) * (1.0 - (-dt / tau).exp());
            }
        };
        let chosen = face.mix();
        for c in 0..N {
            toward(&mut self.game[c], said.mix[c], 0.12);
            // (The face to a gesture comes and goes with it; a startled one is there at once.)
            toward(&mut self.set[c], chosen[c] * strength, self.pace);
        }
        toward(&mut self.free, if chosen.iter().any(|v| *v > 0.0) { 0.0 } else { 1.0 }, self.pace);
        let blush = self.blush[0].min(1.0);
        toward(&mut self.blush[1], blush, 0.17);
        let mut m: Mix = core::array::from_fn(|c| (self.game[c] * self.free + self.set[c] + added[c]).clamp(0.0, 1.0));

        // Eating and drinking: lips open for it, eyes half shut; then she enjoys it.
        let [at, good] = self.meal;
        if at > 0.01 || good > 0.01 {
            let more = |m: &mut Mix, c: Ch, v: f32| m[c as usize] = m[c as usize].max(v);
            for c in [Ch::EyeSoftL, Ch::EyeSoftR] {
                more(&mut m, c, 0.7 * at);
            }
            more(&mut m, Ch::O, 0.45 * at);
            for c in [Ch::EyeSmileL, Ch::EyeSmileR] {
                more(&mut m, c, good * (1.0 - at));
            }
            more(&mut m, Ch::Smile, 0.8 * good * (1.0 - at));
            for c in [Ch::Smug, Ch::Frown, Ch::MouthShy, Ch::CornerDownL, Ch::CornerDownR, Ch::BrowAngryL, Ch::BrowAngryR] {
                m[c as usize] *= 1.0 - at.max(good);
            }
        }

        // Talking.
        let (mut open, mut round, mut wide) = (said.open, said.round, said.wide);
        if face.id == TALKING {
            let wave = |f: f32, p: f32| 0.5 + 0.5 * (self.t * f + p).sin();
            open = open.max((0.55 * wave(9.2, 0.0) + 0.35 * wave(14.7, 1.3)) * (0.65 + 0.35 * wave(2.1, 0.0)));
            (round, wide) = (wave(4.3, 0.6), 1.0 - wave(4.3, 0.6));
        }
        if hold & 2 != 0 {
            (open, round, wide) = (1.0, 0.0, 0.0);
        }
        toward(&mut self.open, open, 0.04);
        toward(&mut self.vowel[0], round, 0.06);
        toward(&mut self.vowel[1], wide, 0.06);
        let [round, wide] = self.vowel;
        // (A mouth the expression has open already opens no further.)
        let wide_open = [Ch::SmileOpen, Ch::Gasp, Ch::Shout, Ch::Grin].iter().map(|&c| m[c as usize]).fold(0.0, f32::max);
        let talk = self.open * (1.0 - 0.85 * wide_open);
        m[Ch::A as usize] += talk * 0.85 * (1.0 - 0.7 * round) * (1.0 - 0.4 * wide);
        m[Ch::O as usize] += talk * (0.25 + 0.6 * round);
        m[Ch::I as usize] += talk * 0.45 * wide * (1.0 - round);
        // Lips pressed into a line part to speak.
        for c in [Ch::Smug, Ch::Frown, Ch::MouthShy, Ch::CornerDownL, Ch::CornerDownR] {
            m[c as usize] *= 1.0 - 0.6 * self.open;
        }

        // Eyes. A shut lid is shut: nothing else moves it.
        let blink = self.timer(said.lids[0].max(said.lids[1]));
        for i in 0..2 {
            let mut shut = said.lids[i].max(blink).max(added[Ch::BlinkL as usize + i]).max(self.set[Ch::BlinkL as usize + i].min(1.0));
            if hold & 1 != 0 {
                shut = 1.0;
            }
            let smiles = m[Ch::EyeSmileL as usize + i];
            m[Ch::BlinkL as usize + i] = shut * (1.0 - smiles);
            let still = (1.0 - shut) * (1.0 - smiles);
            for c in [Ch::EyeHalfL, Ch::EyeSoftL, Ch::EyeWideL, Ch::EyeSharpL] {
                m[c as usize + i] *= still;
            }
            let (half, soft) = (Ch::EyeHalfL as usize + i, Ch::EyeSoftL as usize + i);
            m[soft] = m[soft].min(1.0 - m[half]);
            m[Ch::EyeWideL as usize + i] *= 1.0 - m[half].max(0.5 * m[soft]);
        }
        // Where the game looks, she looks. Her eyes are larger, their irises have further to go.
        for i in 0..2 {
            toward(&mut self.gaze[i], if s.gaze[i].abs() < 60.0 { s.gaze[i] } else { 0.0 }, 0.025);
        }
        for (c, deg) in [(Ch::LookLeft, self.gaze[0]), (Ch::LookRight, -self.gaze[0]), (Ch::LookDown, self.gaze[1]), (Ch::LookUp, -self.gaze[1])] {
            let c = c as usize;
            if self.reach[c] > 1e-4 {
                m[c] = (m[c] + deg.max(0.0) * 0.0003 / self.reach[c]).min(1.0);
            }
        }

        // What the model lacks, by what it has.
        let mut w = m;
        for c in 0..N {
            if self.own[c].is_empty() {
                for &(p, share) in self.instead[c] {
                    w[p as usize] += share * m[c];
                }
                w[c] = 0.0;
            }
        }
        // Brows show on top of the fringe once they say something: with a chosen face always, with the
        // game's from some way on (hers twitch and lift a little all the time).
        let game = BROWS.map(|c| self.game[c] * self.free * if c & !1 == Ch::BrowUpL as usize { 0.6 } else { 1.0 }).fold(0.0, f32::max);
        let set = BROWS.map(|c| self.set[c].max(added[c])).fold(0.0, f32::max);
        let front = Ch::BrowFront as usize;
        w[front] = if self.own[front].is_empty() { 0.0 } else { ramp(game, 0.2, 0.6).max(ramp(set, 0.03, 0.25)) };
        let blush = Ch::Blush as usize;
        w[blush] = if self.own[blush].is_empty() { 0.0 } else { self.blush[1] };
        w.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
    }

    fn write(&mut self, w: &Mix, out: &mut [u64]) {
        self.place.clear();
        self.place.extend(self.verts.iter().map(|v| v.1));
        for (shape, &w) in self.own.iter().zip(w).filter(|x| *x.1 > 0.001) {
            for &(n, d) in shape {
                let p = &mut self.place[n as usize];
                for a in 0..3 {
                    p[a] += d[a] * w;
                }
            }
        }
        for (&(k, _), p) in self.verts.iter().zip(&self.place) {
            let Some(slot) = out.get_mut(k) else { continue };
            let mut q = [0u64; 3];
            for a in 0..3 {
                let max = if a == 2 { 65535.0 } else { 16_777_215.0 };
                q[a] = (((p[a] - self.origin[a]) / self.scale[a]) + 0.5).clamp(0.0, max) as u64;
            }
            *slot = (q[0] << 8) | (q[1] & 255) | ((q[1] & 0xffff00) << 24) | (q[2] << 48);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seven selfie faces as recorded: jaw, lid, upper lip, lower lip, corners, cheeks, brows in and out.
    fn selfie(n: usize) -> Signals {
        let s = |jaw, lid, upper, lower, corner, cheek, brow_in, brow_out| Signals { jaw, lids: [lid; 2], gaze: [0.0; 2], upper, lower, corner, cheek: [[0.0, 0.3, cheek]; 2], brow_in, brow_out };
        match n {
            1 => s(0.1, 0.0, [0.0, 0.1, 0.0], [0.0; 3], [[0.2, 0.4, -0.4], [-0.2, 0.4, -0.4]], 0.7, [[0.0, 0.2, 0.0]; 2], [[0.1, 0.4, -0.1]; 2]),
            2 => s(1.7, 0.0, [0.0, 2.6, 0.0], [0.0; 3], [[2.1, 4.2, -2.2], [-1.5, 3.9, -1.8]], 6.5, [[0.2, 1.2, -0.1], [-0.3, 1.2, -0.1]], [[0.6, 2.5, -0.5], [-0.6, 2.8, -0.6]]),
            3 => s(1.3, 0.0, [0.0, 2.0, 1.0], [-0.1, 0.2, 0.6], [[-0.4, 0.5, 2.0], [0.5, 0.4, 1.8]], 0.0, [[0.1, 0.7, 0.0], [-0.1, 0.7, 0.0]], [[0.3, 1.3, -0.3], [-0.3, 1.2, -0.3]]),
            4 => s(0.0, 9.0, [0.1, 0.0, 6.8], [0.0, 8.0, 8.4], [[-1.8, -0.7, 4.8], [2.3, -0.7, 4.8]], 2.1, [[-0.3, -0.4, 0.1], [0.6, -0.7, 0.2]], [[-0.1, -0.3, 0.1], [0.1, -0.5, 0.1]]),
            5 => s(0.0, 0.0, [0.0, 0.9, 0.5], [0.0, -0.3, -0.3], [[1.7, 3.3, -2.3], [-1.4, 3.2, -2.2]], 5.1, [[0.0; 3]; 2], [[0.0; 3]; 2]),
            6 => s(0.0, 6.0, [0.0, 5.8, 0.1], [0.0, -2.6, -0.9], [[2.0, 4.0, 1.9], [-1.6, 4.7, 1.9]], 4.5, [[-0.8, -1.0, 0.2], [0.8, -1.0, 0.2]], [[-0.2, -0.8, 0.2], [0.2, -0.7, 0.1]]),
            _ => s(2.0, 0.0, [0.0, 1.2, 3.3], [0.0, 2.0, 2.5], [[0.3, 1.8, 0.6], [0.2, 1.9, 0.8]], 5.7, [[0.3, 0.9, -0.1], [-0.3, 1.0, -0.1]], [[0.6, 2.3, -0.5], [-0.6, 2.5, -0.5]]),
        }
    }

    #[test]
    fn the_seven_selfie_faces_are_told_apart() {
        let m: Vec<Said> = (0..8).map(|n| read_face(&selfie(n.max(1)))).collect();
        let at = |n: usize, c: Ch| m[n].mix[c as usize];
        assert!(m[1].mix.iter().all(|v| *v < 0.05), "calm is calm: {:?}", m[1].mix);
        assert!(at(2, Ch::Smile) > 0.9 && at(2, Ch::EyeSoftL) > 0.3 && at(2, Ch::Smug) < 0.05);
        assert!(at(3, Ch::Smile) < 0.05 && at(3, Ch::CornerDownL) > 0.25);
        assert!(at(4, Ch::Frown) > 0.95 && at(4, Ch::EyeHalfL) > 0.5 && at(4, Ch::Smile) < 0.05);
        assert!(at(5, Ch::Smug) > 0.9 && at(5, Ch::Smile) < 0.1);
        assert!(at(6, Ch::Grin) > 0.4 && at(6, Ch::BrowAngryL) > 0.7 && at(6, Ch::Smile) < 0.05 && at(6, Ch::Smug) < 0.05);
        assert!((0.4..0.9).contains(&at(7, Ch::Smile)) && at(7, Ch::Smug) < 0.05);
        assert!(m.iter().all(|s| s.open == 0.0 && s.lids == [0.0; 2]), "none of them talks or has the eyes shut");
    }

    /// Not a check: prints how much of which shape a model gets for every expression and selfie face, to
    /// draw them. `FACE_MORPH=HoloTravel.morph cargo test -p viper face_mixes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn face_mixes() {
        let fs = FaceShapes::parse(&std::fs::read_to_string(std::env::var("FACE_MORPH").unwrap()).unwrap()).unwrap();
        let names: Vec<&str> = fs.shapes.iter().map(|s| s.0.as_str()).collect();
        let print = |what: &str, w: Mix| {
            let l: Vec<String> = (0..N).filter(|&c| w[c] > 0.002).map(|c| alloc::format!("{}={:.3}", NAMES[c], w[c])).collect();
            std::println!("MIX {what}: {}", l.join(" "));
        };
        for e in EXPRESSIONS.iter().filter(|e| e.needs.is_empty() || e.needs.iter().any(|&c| fs.has(c))) {
            print(e.label, settled(&mut face(&names), &selfie(1), e.id));
        }
        for n in 1..8 {
            print(&alloc::format!("selfie {n}"), settled(&mut face(&names), &selfie(n), "neutral"));
        }
        for (what, s) in [("shut", Signals { lids: [45.0; 2], ..selfie(1) }), ("talks", Signals { jaw: 12.0, ..selfie(1) })] {
            for id in ["neutral", "happy", "smirk", "angry", "surprised"] {
                print(&alloc::format!("{id}, {what}"), settled(&mut face(&names), &s, id));
            }
        }
    }

    /// Not a check: plays recorded signals (`FACE_SIGNALS`: a line of 35 numbers per frame, in the order of
    /// [`Signals`], 1/30 s apart) and prints the shapes' shares, to look for twitching.
    #[test]
    #[ignore]
    fn face_replay() {
        let fs = FaceShapes::parse(&std::fs::read_to_string(std::env::var("FACE_MORPH").unwrap()).unwrap()).unwrap();
        let mut f = face(&fs.shapes.iter().map(|s| s.0.as_str()).collect::<Vec<_>>());
        std::println!("HEAD {}", NAMES.join(" "));
        for l in std::fs::read_to_string(std::env::var("FACE_SIGNALS").unwrap()).unwrap().lines() {
            let v: Vec<f32> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
            let at = |i: usize| -> V3 { [v[i], v[i + 1], v[i + 2]] };
            let s = Signals {
                jaw: v[0],
                lids: [v[1], v[2]],
                gaze: [v[3], v[4]],
                upper: at(5),
                lower: at(8),
                corner: [at(11), at(14)],
                cheek: [at(17), at(20)],
                brow_in: [at(23), at(26)],
                brow_out: [at(29), at(32)],
            };
            let w = f.weights(&s, 1.0 / 30.0, &EXPRESSIONS[0], 1.0, &[0.0; N], 0);
            std::println!("ROW {}", w.map(|x| alloc::format!("{x:.3}")).join(" "));
        }
    }

    #[test]
    fn broken_bones_say_nothing() {
        let nan = [f32::NAN; 3];
        let s = Signals { jaw: f32::NAN, lids: [f32::NAN; 2], gaze: [f32::NAN; 2], upper: nan, lower: nan, corner: [nan; 2], cheek: [nan; 2], brow_in: [nan; 2], brow_out: [nan; 2] };
        let mut f = face(&["blink_l", "blink_r", "a", "smile"]);
        let w = f.weights(&s, 0.016, &EXPRESSIONS[0], 1.0, &[0.0; N], 0);
        assert!(w.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(settled(&mut f, &selfie(2), "neutral")[Ch::Smile as usize] > 0.9, "and are forgotten");
    }

    fn shapes(names: &[&str]) -> FaceShapes {
        let mut t = String::from("holo-morph 1\n");
        for (i, n) in names.iter().enumerate() {
            t += &alloc::format!("morph {n} {} 0.001 0 0 {} -0.001 0 0\n", 2 * i, 2 * i + 1);
        }
        FaceShapes::parse(&t).unwrap()
    }

    fn face(names: &[&str]) -> FaceAnim {
        let fs = shapes(names);
        // (Vertices alternate between her left and her right.)
        let p: Vec<V3> = (0..2 * names.len()).map(|i| [if i % 2 == 0 { 0.03 } else { -0.03 }, 1.6, 0.1]).collect();
        let own: Vec<Vec<(u32, V3)>> = CHANNELS.iter().map(|&c| shape_of(&fs, c, 1.0, &p)).collect();
        let instead = instead(|c| !own[c as usize].is_empty());
        FaceAnim {
            verts: Vec::new(), own, instead, reach: [0.01; N], place: Vec::new(), origin: [0.0; 3], scale: [1.0; 3], skel: 0, marks: Marks([None; 15]), t: 0.0, next_blink: 1e9, seed: 1,
            game: [0.0; N], set: [0.0; N], free: 1.0, meal: [0.0; 2], blush: [0.0; 2], pace: 0.09, gaze: [0.0; 2], open: 0.0, vowel: [0.0; 2], jaw_max: 0.0, lid_max: 0.0, game_blinks: 0, last_game_blink: -100.0, frames: 0,
        }
    }

    fn settled(f: &mut FaceAnim, s: &Signals, id: &str) -> Mix {
        let e = EXPRESSIONS.iter().find(|e| e.id == id).unwrap();
        (0..120).map(|_| f.weights(s, 0.016, e, 1.0, &[0.0; N], 0)).last().unwrap()
    }

    #[test]
    fn she_half_shuts_her_eyes_to_drink_and_smiles_after_it() {
        let mut f = face(NAMES);
        let calm = settled(&mut f, &selfie(1), "neutral");
        f.meal = [1.0, 0.0];
        let sip = settled(&mut f, &selfie(1), "neutral");
        assert!(sip[Ch::EyeSoftL as usize] > 0.5 && sip[Ch::O as usize] > 0.4 && sip[Ch::EyeSmileL as usize] < 0.05, "{sip:?}");
        f.meal = [0.0, 1.0];
        let good = settled(&mut f, &selfie(1), "neutral");
        assert!(good[Ch::EyeSmileL as usize] > 0.9 && good[Ch::Smile as usize] > 0.7 && good[Ch::O as usize] < 0.05, "{good:?}");
        f.meal = [0.0; 2];
        assert!((0..N).all(|c| (settled(&mut f, &selfie(1), "neutral")[c] - calm[c]).abs() < 0.05));
    }

    #[test]
    fn a_blush_comes_and_goes_under_every_face() {
        let b = Ch::Blush as usize;
        let mut f = face(NAMES);
        assert!(EXPRESSIONS.iter().all(|e| settled(&mut f, &selfie(2), e.id)[b] == 0.0), "none by itself");
        f.blush[0] = 1.0;
        let calm = EXPRESSIONS[0].id;
        let half_a_second: Vec<f32> = (0..31).map(|_| f.weights(&selfie(1), 0.016, &EXPRESSIONS[0], 1.0, &[0.0; N], 0)[b]).collect();
        assert!(half_a_second[0] < 0.15 && half_a_second.is_sorted() && half_a_second[30] > 0.9, "it fades in: {half_a_second:?}");
        for e in EXPRESSIONS {
            assert!(settled(&mut f, &selfie(4), e.id)[b] > 0.99, "{}", e.id);
        }
        f.blush[0] = 7.0;
        assert!(settled(&mut f, &selfie(1), calm)[b] <= 1.0);
        f.blush[0] = 0.0;
        assert!(settled(&mut f, &selfie(1), calm)[b] < 0.001, "and goes again");
    }

    #[test]
    fn a_model_without_a_blush_shows_none_and_the_menu_has_none() {
        let without: Vec<&str> = NAMES.iter().copied().filter(|n| *n != "blush").collect();
        let (mut f, mut g) = (face(&without), face(&without));
        f.blush[0] = 1.0;
        for e in EXPRESSIONS {
            assert_eq!(settled(&mut f, &selfie(1), e.id), settled(&mut g, &selfie(1), e.id), "nothing stands in for it: {}", e.id);
        }
        assert!(INSTEAD.iter().all(|(c, l)| *c != Ch::Blush && l.iter().all(|l| l.iter().all(|p| p.0 != Ch::Blush))));
        assert!(EXPRESSIONS.iter().all(|e| e.needs.iter().chain(e.mix.iter().chain(e.one).map(|p| &p.0)).all(|c| *c != Ch::Blush)));
    }

    #[test]
    fn a_chosen_face_fades_in_stays_and_still_blinks() {
        let mut f = face(&["blink_l", "blink_r", "eye_smile_l", "eye_smile_r", "smile", "smug", "brow_angry_l", "brow_angry_r", "brow_front", "a"]);
        let calm = selfie(1);
        let e = EXPRESSIONS.iter().find(|e| e.id == "smirk").unwrap();
        let first = f.weights(&calm, 0.016, e, 1.0, &[0.0; N], 0)[Ch::Smug as usize];
        assert!(first > 0.0 && first < 0.3, "it fades in: {first}");
        let w = settled(&mut f, &calm, "smirk");
        assert!(w[Ch::Smug as usize] > 0.98 && w[Ch::BrowFront as usize] > 0.98);
        // The game smiles meanwhile: the chosen one stays.
        assert!(settled(&mut f, &selfie(2), "smirk")[Ch::Smile as usize] < 0.02);
        let shut = f.weights(&Signals { lids: [45.0; 2], ..calm }, 0.016, e, 1.0, &[0.0; N], 0);
        assert!(shut[Ch::BlinkL as usize] > 0.99 && shut[Ch::BlinkR as usize] > 0.99);
        assert!(settled(&mut f, &calm, "neutral").iter().all(|v| *v < 0.02), "and goes again");
    }

    #[test]
    fn a_wink_shuts_one_eye_and_no_lid_goes_past_shut() {
        let mut f = face(&["blink_l", "blink_r", "eye_smile_l", "eye_smile_r", "eye_half_l", "eye_half_r", "smile"]);
        let w = settled(&mut f, &Signals { lids: [0.0; 2], ..selfie(1) }, "wink_left");
        assert!(w[Ch::EyeSmileL as usize] > 0.98 && w[Ch::EyeSmileR as usize] < 0.01 && w[Ch::BlinkR as usize] < 0.01);
        for lid in [0.0, 6.0, 12.0, 25.0, 45.0] {
            for id in ["neutral", "happy", "wink_left", "unimpressed"] {
                let w = settled(&mut f, &Signals { lids: [lid; 2], ..selfie(1) }, id);
                for i in 0..2 {
                    let sum: f32 = [Ch::BlinkL, Ch::EyeSmileL, Ch::EyeHalfL].iter().map(|&c| w[c as usize + i]).sum();
                    assert!(sum <= 1.001, "{id} at {lid}: {sum}");
                }
            }
        }
    }

    #[test]
    fn older_models_get_what_they_have_shapes_for() {
        // Lawrence's.
        let names = ["blink", "a", "o", "i", "smile", "eye_smile", "wink_l", "wink_r"];
        *FACE_SHAPES.lock() = Some(shapes(&names));
        let ids: Vec<&str> = offered().iter().map(|e| e.id).collect();
        *FACE_SHAPES.lock() = None;
        assert_eq!(ids, ["neutral", "gentle", "happy", "laughing", "wink_left", "wink_right", "tipsy", "talking"]);
        assert!(offered().is_empty() && !has_shapes());
        let mut f = face(&names);
        // The blink for both eyes comes apart: each side has its own vertex.
        assert_eq!((f.own[Ch::BlinkL as usize][0].0, f.own[Ch::BlinkR as usize][0].0), (0, 1));
        assert_eq!(f.own[Ch::BlinkL as usize].len(), 1);
        let w = settled(&mut f, &selfie(1), "laughing");
        assert!(w[Ch::Smile as usize] > 0.98 && w[Ch::A as usize] > 0.5 && w[Ch::SmileOpen as usize] == 0.0);
        // Talking opens the mouth as it always did.
        let w = settled(&mut f, &Signals { jaw: 14.5, ..Signals::default() }, "neutral");
        assert!((w[Ch::A as usize] - 0.85).abs() < 0.02 && (w[Ch::O as usize] - 0.25).abs() < 0.02);
    }

    #[test]
    fn every_expression_has_a_name_of_its_own_and_a_label() {
        for (i, e) in EXPRESSIONS.iter().enumerate() {
            assert!(!e.id.is_empty() && !e.label.is_empty());
            assert!(EXPRESSIONS[..i].iter().all(|o| o.id != e.id && o.label != e.label), "{}", e.id);
        }
        // What the old menu could write into a settings file still means something.
        for old in ["neutral", "happy", "angry", "surprised", "sad", "wink_left", "wink_right", "smirk", "talking"] {
            assert!(EXPRESSIONS.iter().any(|e| e.id == old), "{old}");
        }
    }
}
