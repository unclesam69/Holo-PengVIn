//! Face animation for the private native mesh: the model's own face shapes (blink, vowels,
//! smile; a `.morph` file beside the model, written by tools/full_detail.py) blended each frame.
//!
//! Blinks come from the game's eyelid bones when they move, otherwise from a natural random
//! timer; the mouth opens with the game's jaw bone (talking, cutscenes), using the "a" and "o"
//! shapes. Offsets are written into the flex range like the hair (head-rigid vertices only).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::facial::{bones, SkeletonBufferView};
use crate::native_mesh::{skeleton_bone_index, BuiltSoaVb};

type V3 = [f32; 3];

/// Face shapes beside the model (`<stem>.morph`): name -> (glb vertex, glb-space offset).
pub static FACE_SHAPES: viper_rt::sys::Mutex<Option<FaceShapes>> = viper_rt::sys::Mutex::new(None);
/// toml `face_animation` (default on).
/// toml `face_hold` (test): bit 0 holds the eyes shut, bit 1 the mouth open.
pub static FACE_HOLD: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static FACE_ANIMATION: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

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
}

const SHAPES: [&str; 3] = ["blink", "a", "o"];

pub struct FaceAnim {
    /// Flex-range index, rest position (vertex space), and offset per shape (vertex space).
    verts: Vec<(usize, V3, [V3; 3])>,
    origin: V3,
    scale: V3,
    skel: usize,
    jaw: Option<(usize, [f32; 4])>,
    lids: Vec<(usize, [f32; 4], [f32; 3])>,
    /// Each eyelid's recent average angle (a blink is a quick move away from it).
    lid_base: Vec<f32>,
    // Signals and state.
    t: f32,
    next_blink: f32,
    seed: u32,
    blink: f32,
    open: f32,
    jaw_max: f32,
    lid_max: f32,
    game_blinks: u32,
    last_game_blink: f32,
    model_mouth: V3,
    frames: u32,
}

fn decode(r: u64, o: V3, s: V3) -> V3 {
    let q = [(r >> 8) & 0xffffff, (r & 255) | ((r >> 24) & 0xffff00), r >> 48];
    [o[0] + q[0] as f32 * s[0], o[1] + q[1] as f32 * s[1], o[2] + q[2] as f32 * s[2]]
}
fn swap_xz(v: V3) -> V3 {
    [v[2], v[1], v[0]]
}
fn angle_deg(a: [f32; 4], b: [f32; 4]) -> f32 {
    let d = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]).abs().min(1.0);
    2.0 * d.acos().to_degrees()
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
        let mut map: alloc::collections::BTreeMap<usize, (V3, [V3; 3])> = Default::default();
        for (si, name) in SHAPES.iter().enumerate() {
            let Some((_, v)) = fs.shapes.iter().find(|s| s.0 == *name) else { continue };
            for &(i, d) in v {
                let Some(&k) = built_of.get(i as usize) else { continue };
                if k == usize::MAX || k < out_base {
                    continue;
                }
                let Some(r) = rest_of(k) else { continue };
                map.entry(k - out_base).or_insert((r, [[0.0; 3]; 3])).1[si] = lin(d);
            }
        }
        if map.is_empty() {
            return None;
        }
        crate::log!("face animation: {} vertices, shapes {:?}, glb fit error {:.1} mm", map.len(), SHAPES, worst * 1000.0);
        Some(Self {
            verts: map.into_iter().map(|(k, (r, d))| (k, r, d)).collect(),
            origin,
            scale,
            skel: 0,
            jaw: None,
            lids: Vec::new(),
            lid_base: Vec::new(),
            t: 0.0,
            next_blink: 2.0,
            seed: 0x1234_5678,
            blink: 0.0,
            open: 0.0,
            jaw_max: 0.0,
            lid_max: 0.0,
            game_blinks: 0,
            last_game_blink: -100.0,
            model_mouth: [0.0; 3],
            frames: 0,
        })
    }

    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / 16_777_216.0
    }

    fn bind(&mut self, skel: usize, view: &SkeletonBufferView) {
        self.skel = skel;
        let rot = |id: u32| -> Option<(usize, [f32; 4], [f32; 3])> {
            let bi = skeleton_bone_index(skel, id)? as usize;
            let bl = view.read_bind_local(bi)?;
            Some((bi, bl.rot, [bl.trans[0], bl.trans[1], bl.trans[2]]))
        };
        self.jaw = bones::JAW_ALIASES.iter().find_map(|&id| rot(id)).map(|(b, r, _)| (b, r));
        self.lids = [
            bones::L_EYELID_UPPER_OUTER,
            bones::R_EYELID_UPPER_OUTER,
            bones::L_EYELID_UPPER_INNER,
            bones::R_EYELID_UPPER_INNER,
        ]
        .iter()
        .filter_map(|&id| rot(id))
        .collect();
        crate::log!("face animation: jaw bone {:?}, {} eyelid bones", self.jaw.map(|j| j.0), self.lids.len());
        // Where the game's mouth is (lip bones, bind pose) against this model's mouth (the
        // vertices the "a" shape moves), both in bind object space (m).
        let binds = crate::bone_rig::bind_object_positions(skel);
        let lip = |id: u32| skeleton_bone_index(skel, id).and_then(|i| binds.get(i as usize).copied().flatten());
        let (mut c, mut n) = ([0.0f32; 3], 0.0f32);
        for &(_, r, d) in &self.verts {
            if d[1].iter().any(|x| x.abs() > 1e-5) {
                let b = swap_xz(r);
                for a in 0..3 {
                    c[a] += b[a];
                }
                n += 1.0;
            }
        }
        if let (Some(u), Some(l), true) = (lip(bones::LIP_UPPER_MIDDLE), lip(bones::LIP_LOWER_MIDDLE), n > 0.0) {
            let game = [(u[0] + l[0]) / 2.0, (u[1] + l[1]) / 2.0, (u[2] + l[2]) / 2.0];
            let ours = [c[0] / n, c[1] / n, c[2] / n];
            self.model_mouth = ours;
            let head = crate::bone_rig::bind_object_positions(skel);
            let hp = skeleton_bone_index(skel, bones::HEAD).and_then(|i| head.get(i as usize).copied().flatten());
            crate::log!(
                "face animation: game mouth {game:.3?}, model mouth {ours:.3?}, model - game ({:.3}, {:.3}, {:.3}) m, head {hp:.3?}",
                ours[0] - game[0], ours[1] - game[1], ours[2] - game[2]
            );
        }
    }

    pub fn step(&mut self, skel: usize, dt: f32, out: &mut [u64]) {
        if !FACE_ANIMATION.load(core::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
        if skel != self.skel {
            self.bind(skel, &view);
        }
        let dt = dt.clamp(0.0, 0.1);
        self.t += dt;
        let local = |bi: usize| view.bone_to_slot(bi).and_then(|s| view.read_local(s));
        // The game's jaw (talking): degrees away from its rest.
        let jaw_deg = self.jaw.and_then(|(bi, r0)| local(bi).map(|l| angle_deg(l.rot, r0))).unwrap_or(0.0);
        // The game's eyelids: largest move (rotation in degrees, or translation in mm).
        let now: Vec<f32> = self
            .lids
            .iter()
            .map(|&(bi, r0, t0)| {
                local(bi).map_or(0.0, |l| {
                    let dtr = ((l.trans[0] - t0[0]).powi(2) + (l.trans[1] - t0[1]).powi(2) + (l.trans[2] - t0[2]).powi(2)).sqrt() * 1000.0;
                    angle_deg(l.rot, r0).max(dtr)
                })
            })
            .collect();
        if self.lid_base.len() != now.len() {
            self.lid_base = now.clone();
        }
        let ema = 1.0 - (-dt / 1.5).exp();
        let mut lid = 0.0f32;
        for (b, &n) in self.lid_base.iter_mut().zip(&now) {
            lid = lid.max((n - *b).abs());
            *b += (n - *b) * ema;
        }
        self.jaw_max = self.jaw_max.max(jaw_deg);
        self.lid_max = self.lid_max.max(lid);
        // Blink: from the game's eyelids when they clearly move, else a random natural blink.
        // Follows the game eyelids continuously (slow and half blinks too), past a small dead zone.
        let game_lid = ((lid - 3.0) / 20.0).clamp(0.0, 1.0);
        if game_lid > 0.6 && self.blink < 0.6 {
            self.game_blinks += 1;
            self.last_game_blink = self.t;
        }
        // While the game blinks her itself, no extra random blinks.
        if self.t - self.last_game_blink < 8.0 && self.next_blink <= self.t + 0.25 && self.blink < 0.01 {
            self.next_blink = self.t + 2.0;
        }
        if self.t >= self.next_blink {
            let since = self.t - self.next_blink;
            // Close 70 ms, hold 40 ms, open 120 ms.
            let w = if since < 0.07 {
                since / 0.07
            } else if since < 0.11 {
                1.0
            } else if since < 0.23 {
                1.0 - (since - 0.11) / 0.12
            } else {
                let gap = 2.0 + 4.5 * self.rand();
                self.next_blink = self.t + gap;
                0.0
            };
            self.blink = w.max(game_lid);
        } else {
            self.blink = game_lid;
        }
        // Mouth: opens with the jaw (a few degrees closed is rest).
        let target = ((jaw_deg - 4.5) / 10.0).clamp(0.0, 1.0);
        let k = 1.0 - (-dt * 25.0).exp();
        self.open += (target - self.open) * k;
        let hold = FACE_HOLD.load(core::sync::atomic::Ordering::Relaxed);
        if hold & 1 != 0 {
            self.blink = 1.0;
        }
        if hold & 2 != 0 {
            self.open = 1.0;
        }
        let w = [self.blink, self.open * 0.85, self.open * 0.25];
        for &(k, r, d) in &self.verts {
            let Some(slot) = out.get_mut(k) else { continue };
            let mut p = r;
            for s in 0..3 {
                if w[s] > 0.0 {
                    for a in 0..3 {
                        p[a] += d[s][a] * w[s];
                    }
                }
            }
            let mut q = [0u64; 3];
            for a in 0..3 {
                let max = if a == 2 { 65535.0 } else { 16_777_215.0 };
                q[a] = (((p[a] - self.origin[a]) / self.scale[a]) + 0.5).clamp(0.0, max) as u64;
            }
            *slot = (q[0] << 8) | (q[1] & 255) | ((q[1] & 0xffff00) << 24) | (q[2] << 48);
        }
        self.frames += 1;
        if self.frames == 90 {
            self.compare_mouths(skel, &view);
        }
        if self.frames == 120 || self.frames % 1200 == 0 {
            crate::log!(
                "face animation: frame {}, jaw up to {:.1} deg, eyelids up to {:.1}, game blinks {}",
                self.frames, self.jaw_max, self.lid_max, self.game_blinks
            );
            self.jaw_max = 0.0;
            self.lid_max = 0.0;
        }
    }

    /// Logs the game's mouth (live lip bones) and this model's mouth (posed by the live head), both
    /// in the head bone's frame (m): how far the face would need to move to match.
    fn compare_mouths(&self, skel: usize, view: &SkeletonBufferView) {
        use crate::facial::{quat_mul, quat_rotate_vec3};
        let conj = |q: [f32; 4]| [-q[0], -q[1], -q[2], q[3]];
        let obj = |id: u32| {
            let bi = skeleton_bone_index(skel, id)? as usize;
            view.bone_to_slot(bi).and_then(|s| view.read_object(s))
        };
        let (Some(h), Some(u), Some(l)) = (obj(bones::HEAD), obj(bones::LIP_UPPER_MIDDLE), obj(bones::LIP_LOWER_MIDDLE)) else {
            crate::log!("face animation: mouth compare: bones missing");
            return;
        };
        let hp = [h.trans[0], h.trans[1], h.trans[2]];
        let to_head = |p: [f32; 3]| quat_rotate_vec3(conj(h.rot), [p[0] - hp[0], p[1] - hp[1], p[2] - hp[2]]);
        let game = to_head([(u.trans[0] + l.trans[0]) / 2.0, (u.trans[1] + l.trans[1]) / 2.0, (u.trans[2] + l.trans[2]) / 2.0]);
        // Ours: bind position relative to the head's bind transform.
        let hi = skeleton_bone_index(skel, bones::HEAD).map(|i| i as usize);
        let bp = hi.and_then(|i| crate::bone_rig::bind_object_positions(skel).get(i).copied().flatten());
        let br = hi.and_then(|i| crate::bone_rig::bind_object_rotations(skel).get(i).copied().flatten());
        let (Some(bp), Some(br)) = (bp, br) else { return };
        let m = self.model_mouth;
        let ours = quat_rotate_vec3(conj(br), [m[0] - bp[0], m[1] - bp[1], m[2] - bp[2]]);
        let _ = quat_mul;
        crate::log!(
            "face animation: in the head's frame, game mouth {game:.3?}, model mouth {ours:.3?}, model - game ({:.3}, {:.3}, {:.3}) m",
            ours[0] - game[0], ours[1] - game[1], ours[2] - game[2]
        );
    }
}
