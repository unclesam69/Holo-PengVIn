//! A mod's settings: the `[mod]` table of its toml in the data folder (`mods/<name>.toml`), read again
//! whenever it changes. (Hotkeys are VIper's own: `[keys]` in `viper.toml`.)

use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

/// The settings as they are in the file.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    kv: Vec<(String, String)>,
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        Self { kv: parse_toml_mod_table(text) }
    }

    /// A key's value without its quotes. The last one counts.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.kv.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        match self.get(name)?.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => None,
        }
    }

    /// What a character's model is built with, as one number: another one means building it again.
    pub fn build_key(&self) -> u64 {
        let builds = |k: &str| {
            (["native_", "hair_", "face_", "rig_"].iter().any(|p| k.starts_with(p)) && k != "native_dump" && k != "face_hold") || ["skin_exact", "joint_fix", "scale", "z_offset", "miami"].contains(&k)
        };
        // (Of several the last one counts, wherever it stands: so by name.)
        let all: std::collections::BTreeMap<String, &str> = self.kv.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.as_str())).filter(|(k, _)| builds(k)).collect();
        fnv1a_64(format!("{all:?}").as_bytes())
    }

    pub fn get_f32(&self, name: &str) -> Option<f32> {
        self.get(name)?.trim().parse::<f32>().ok().filter(|v| v.is_finite())
    }
}

/// The file, looked at twice a second.
pub struct Watched {
    name: &'static str,
    hash: u64,
    wait: f32,
    /// How often it was read, and whether the change to come is one of ours.
    reads: u32,
    ours: bool,
    told: bool,
}

impl Watched {
    /// `name`: the file in the data folder's `mods`.
    pub fn new(name: &'static str) -> Self {
        Self { name, hash: 0, wait: 0.0, reads: 0, ours: false, told: false }
    }

    fn path(&self) -> Option<PathBuf> {
        Some(crate::glue::data_dir()?.join("mods").join(self.name))
    }

    /// The settings, if they are new or have changed.
    pub fn poll(&mut self, dt: f32) -> Option<Settings> {
        self.wait -= dt;
        if self.wait > 0.0 {
            return None;
        }
        self.wait = 0.5;
        let text = std::fs::read_to_string(self.path()?).ok()?;
        let hash = fnv1a_64(text.as_bytes());
        if core::mem::replace(&mut self.hash, hash) == hash {
            return None;
        }
        viper::log!("settings: read {}", self.name);
        self.told = self.reads > 0 && !self.ours;
        self.reads += 1;
        self.ours = false;
        Some(Settings::parse(&text))
    }

    /// Whether what [`poll`](Self::poll) gave last came from someone changing the file while the game runs.
    pub fn reread(&self) -> bool {
        self.told
    }

    /// Writes one setting into the file (`value` as it stands there, with quotes if it has any). The
    /// next [`poll`](Self::poll) reads it back.
    pub fn write(&mut self, key: &str, value: &str) -> bool {
        let Some(path) = self.path() else { return false };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                viper::log!("settings: {}: {e}", path.display());
                return false;
            }
        };
        let new = path.with_extension("toml.new");
        let done = std::fs::write(&new, set_mod_key(&text, key, value)).and_then(|()| std::fs::rename(&new, &path));
        if let Err(e) = &done {
            viper::log!("settings: {}: {e}", path.display());
        }
        self.wait = 0.0;
        self.ours = done.is_ok();
        done.is_ok()
    }
}

/// FNV-1a.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The `[mod]` table's keys and values, without quotes.
fn parse_toml_mod_table(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut in_mod = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = line[1..line.len() - 1].trim();
            in_mod = sec.eq_ignore_ascii_case("mod");
            continue;
        }
        if !in_mod {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let key = k.trim();
        let mut val = v.trim();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = &val[1..val.len() - 1];
        }
        out.push((String::from(key), String::from(val)));
    }
    out
}
/// The keys and values of `[table]`, as they are written.
pub fn table(text: &str, table: &str) -> Vec<(String, String)> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.trim().eq_ignore_ascii_case(table);
        } else if let Some((k, v)) = line.split_once('=').filter(|_| inside && !line.starts_with('#')) {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// `text` with `key = value` in its `[mod]` table, in place of the old value or at the end.
pub fn set_mod_key(text: &str, key: &str, value: &str) -> String {
    let line_new = format!("{key} = {value}");
    let mut out: Vec<String> = Vec::new();
    let mut in_mod = false;
    let mut seen_mod = false;
    let mut done = false;
    // Index just after the last non-blank line of the [mod] table (where a new key goes).
    let mut insert_at: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_mod = line[1..line.len() - 1].trim().eq_ignore_ascii_case("mod");
            if in_mod {
                seen_mod = true;
                insert_at = Some(out.len() + 1);
            }
            out.push(String::from(raw));
            continue;
        }
        if in_mod && !line.starts_with('#') {
            if let Some((k, _)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    // (The last of several counts: none of the old ones may stay.)
                    if !done {
                        out.push(line_new.clone());
                    }
                    done = true;
                    continue;
                }
            }
        }
        out.push(String::from(raw));
        if in_mod && !line.is_empty() {
            insert_at = Some(out.len());
        }
    }
    if !done {
        match (seen_mod, insert_at) {
            (true, Some(at)) => out.insert(at, line_new),
            _ => {
                if out.last().is_some_and(|l| !l.trim().is_empty()) {
                    out.push(String::new());
                }
                out.push(String::from("[mod]"));
                out.push(line_new);
            }
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The settings of the mesh swap and of what moves with it (`native_*`, `hair_*`, `skin_exact`, ...).
pub fn apply_native(s: &Settings) {
    let get = |name: &str| s.get(name);
    let get_bool = |name: &str| s.get_bool(name);
    if let Some(b) = get_bool("native_hide_direct") {
        viper::native_mesh::NATIVE_HIDE_DIRECT.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_skip_md") {
        viper::native_mesh::NATIVE_SKIP_MD.store(b, Relaxed);
    }
    if let Some(v) = get("native_host") {
        let v = v.trim().trim_matches('"');
        let r = if v == "auto" { u32::MAX } else { v.parse::<u32>().unwrap_or(u32::MAX) };
        viper::native_mesh::NATIVE_HOST.store(r, Relaxed);
    }
    if let Some(v) = get("native_force_index") {
        let v = v.trim().trim_matches('"');
        let r = if v == "off" { u32::MAX } else { v.parse::<u32>().unwrap_or(u32::MAX) };
        viper::native_mesh::NATIVE_FORCE_INDEX.store(r, Relaxed);
    }
    if let Some(v) = get("native_region") {
        let v = v.trim().trim_matches('"');
        let r = if v == "off" { u32::MAX } else { v.parse::<u32>().unwrap_or(u32::MAX) };
        viper::native_mesh::NATIVE_REGION.store(r, Relaxed);
    }
    if let Some(b) = get_bool("native_multi") {
        viper::native_mesh::NATIVE_MULTI.store(b, Relaxed);
    }
    if let Some(v) = get("native_bone_override") {
        let list: Vec<(String, u32)> = v
            .trim()
            .trim_matches('"')
            .split(',')
            .filter_map(|p| {
                let (n, b) = p.split_once('=')?;
                Some((String::from(n.trim()), u32::from_str_radix(b.trim().trim_start_matches("0x"), 16).ok()?))
            })
            .collect();
        *viper::native_mesh::NATIVE_BONE_OVERRIDE.lock() = list;
    }
    if let Some(v) = get("native_pin") {
        let pairs: Vec<(String, String)> = v
            .trim()
            .trim_matches('"')
            .split(',')
            .filter_map(|p| {
                let (n, c) = p.split_once('=')?;
                Some((String::from(n.trim()), String::from(c.trim())))
            })
            .collect();
        *viper::native_mesh::NATIVE_PIN.lock() =
            pairs.iter().filter_map(|(n, c)| Some((n.clone(), c.parse().ok()?))).collect();
        *viper::native_mesh::NATIVE_PIN_AT.lock() = pairs
            .iter()
            .filter_map(|(n, c)| Some((n.clone(), String::from(c.strip_prefix('@')?))))
            .collect();
    }
    if let Some(v) = get("native_hide_drawables") {
        let parse = |t: &str| usize::from_str_radix(t.trim().trim_start_matches("0x"), 16).ok();
        let paths: Vec<(usize, usize)> = v
            .trim()
            .trim_matches('"')
            .split(',')
            .filter_map(|p| match p.split_once('+') {
                Some((a, b)) => Some((parse(a)?, parse(b)?)),
                None => Some((parse(p)?, usize::MAX)),
            })
            .collect();
        viper::native_mesh::NATIVE_HIDE_PATHS.set(&paths);
    }
    if let Some(v) = get("native_kill_comps") {
        let mut m = 0u64;
        for part in v.trim().trim_matches('"').split(',') {
            if let Ok(i) = part.trim().parse::<u32>() {
                if i < 64 {
                    m |= 1 << i;
                }
            }
        }
        viper::native_mesh::NATIVE_KILL_MASK.store(m, Relaxed);
    }
    if let Some(v) = get("native_hosts") {
        let mut m = 0u64;
        for part in v.trim().trim_matches('"').split(',') {
            if let Ok(i) = part.trim().parse::<u32>() {
                if i < 64 {
                    m |= 1 << i;
                }
            }
        }
        viper::native_mesh::NATIVE_HOSTS_MASK.store(m, Relaxed);
    }
    {
        let mut hs = [0u32; 16];
        if let Some(v) = get("native_extra_tex") {
            for (i, part) in v.trim().trim_matches('"').split(',').filter(|p| !p.trim().is_empty()).take(16).enumerate() {
                let t = part.trim().trim_start_matches("0x").trim_start_matches("0X");
                hs[i] = u32::from_str_radix(t, 16).unwrap_or(0);
            }
        }
        for (slot, h) in viper::native_mesh::NATIVE_EXTRA_TEX.iter().zip(hs) {
            slot.store(h, Relaxed);
        }
    }
    {
        let mut hs = [0u32; 8];
        if let Some(v) = get("native_white_tex") {
            for (i, part) in v.trim().trim_matches('"').split(',').filter(|p| !p.trim().is_empty()).take(8).enumerate() {
                hs[i] = u32::from_str_radix(part.trim().trim_start_matches("0x"), 16).unwrap_or(0);
            }
        }
        for (slot, h) in viper::native_mesh::NATIVE_WHITE_TEX.iter().zip(hs) {
            slot.store(h, Relaxed);
        }
    }
    if let Some(m) = get("native_neutral").and_then(|v| v.trim().parse::<u32>().ok()) {
        viper::native_mesh::NATIVE_NEUTRAL_MASK.store(m & 7, Relaxed);
    }
    {
        let raw = get("native_face_comp").map(|v| String::from(v.trim().trim_matches('"'))).unwrap_or_default();
        let v = raw.parse::<u32>().unwrap_or(u32::MAX);
        viper::native_mesh::NATIVE_FACE_COMP.store(v, Relaxed);
        *viper::native_mesh::NATIVE_FACE_AT.lock() = if raw.starts_with('@') { raw } else { String::new() };
    }
    {
        let v = get("native_ch31").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::native_mesh::NATIVE_CH31_MODE.store(v, Relaxed);
    }
    {
        let raw = get("native_arm_comp").map(|v| String::from(v.trim().trim_matches('"'))).unwrap_or_default();
        let v = raw.parse::<u32>().unwrap_or(u32::MAX);
        viper::native_mesh::NATIVE_ARM_COMP.store(v, Relaxed);
        *viper::native_mesh::NATIVE_ARM_AT.lock() = if raw.starts_with('@') { raw } else { String::new() };
    }
    {
        let v = get("native_spare_slots").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::native_mesh::NATIVE_SPARE_SLOTS.store(v, Relaxed);
    }
    {
        let v = get("native_avoid").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::native_mesh::NATIVE_AVOID_MASK.store(v, Relaxed);
    }
    if let Some(b) = get_bool("native_spare_all") {
        viper::native_mesh::NATIVE_SPARE_ALL.store(b, Relaxed);
    }
    {
        let v = get("native_flat").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::native_mesh::NATIVE_FLAT_MASK.store(v, Relaxed);
    }
    {
        let v = get("native_color_mask").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(7);
        viper::native_mesh::NATIVE_COLOR_MASK.store(v, Relaxed);
    }
    {
        if let Some(v) = get("native_surface") {
            let c: Vec<u32> = v.trim().trim_matches('"').split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if let [r, g, b] = c[..] {
                let all = (r.min(255) << 24) | (g.min(255) << 16) | (b.min(255) << 8);
                viper::native_mesh::NATIVE_SURFACE.store(if all == 0 { 0 } else { all | 255 }, Relaxed);
            }
        }
        let v = get("native_shared_detail_flat").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::native_mesh::NATIVE_SHARED_DETAIL_FLAT.store(v & 15, Relaxed);
    }
    {
        let v = get("native_lower_mirror").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::native_mesh::NATIVE_LOWER_MIRROR.store(v.min(2), Relaxed);
        let hw = get("native_helper_weights").map(|v| v.trim().trim_matches('"')).map_or(true, |v| v != "false" && v != "0");
        viper::native_mesh::NATIVE_HELPER_WEIGHTS.store(hw, Relaxed);
        let fa = get("face_animation").map(|v| v.trim().trim_matches('"')).map_or(true, |v| v != "false" && v != "0");
        viper::face_morph::FACE_ANIMATION.store(fa, Relaxed);
        let fh = get("face_hold").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        viper::face_morph::FACE_HOLD.store(fh, Relaxed);
        let v = get("joint_fix").map(|v| v.trim().trim_matches('"')).map_or(true, |v| v != "false" && v != "0");
        viper::joint_fix::JOINT_FIX.store(v, Relaxed);
        let sway = get("hair_sway").map(|v| v.trim().trim_matches('"')).map_or(true, |v| v != "false" && v != "0");
        viper::native_mesh::HAIR_SWAY.store(sway, Relaxed);
        let v = get("hair_physics").map(|v| v.trim().trim_matches('"')).map_or(true, |v| v != "false" && v != "0");
        viper::hair_sim::HAIR_PHYSICS.store(v, Relaxed);
        viper::skin_slots::EXACT.store(get_bool("skin_exact").unwrap_or(true), Relaxed);
        viper::skin_slots::PHYSICS.store(get_bool("physics").unwrap_or(true), Relaxed);
        viper::skin_slots::HIDE_HEAD.store(get_bool("hide_head").unwrap_or(true), Relaxed);
        crate::style::ON.store(get_bool("own_style").unwrap_or(true), Relaxed);
        let body = get("tail_body").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.3);
        crate::look::TAIL_BODY.store(body.clamp(0.5, 2.5).to_bits(), Relaxed);
        crate::look::MIAMI.store(get_bool("miami").unwrap_or(false), Relaxed);
        crate::senses::ON.store(get_bool("reactions").unwrap_or(true), Relaxed);
        crate::senses::SIPS.store(get_bool("sips").unwrap_or(true), Relaxed);
        for (flag, key) in [(&crate::temper::TIPSY, "tipsy"), (&crate::temper::BORED, "bored"), (&crate::temper::SITS, "sits"), (&crate::temper::FOOD, "food"), (&crate::temper::GROOMS, "grooms"), (&crate::temper::SLEEPY, "sleepy")] {
            flag.store(get_bool(key).unwrap_or(true), Relaxed);
        }
        // (`sounds = 0.6`: how loud her own small sounds are; `false` or 0 for none.)
        let loud = get("sounds").and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(if get_bool("sounds") == Some(false) { 0.0 } else { 0.6 });
        crate::sounds::VOLUME.store((loud.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
        crate::sounds::STEPS.store(get_bool("steps").unwrap_or(true), Relaxed);
        // (A test: `debug_temper = "0.8/10/2"`, how tipsy she is, how many times faster she gets bored and the hour; `-` as it comes.)
        let temper = get("debug_temper").map(|v| v.trim().trim_matches('"').to_string()).unwrap_or_default();
        for (i, f) in crate::temper::FORCED.iter().enumerate() {
            f.store(temper.split('/').nth(i).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map_or(u32::MAX, |v| v.clamp(0.0, 100.0).to_bits()), Relaxed);
        }
        // (A test: `debug_feel = "1/0.5/-/90"`, ears flat, fur on end, wet, a noise 90 degrees to her left; `-` as it comes.)
        let feel = get("debug_feel").map(|v| v.trim().trim_matches('"').to_string()).unwrap_or_default();
        for (i, f) in crate::senses::FORCED.iter().enumerate() {
            f.store(feel.split('/').nth(i).and_then(|v| v.trim().parse::<f32>().ok()).map_or(u32::MAX, |v| if i < 3 { v.clamp(0.0, 1.0) } else { v }.to_bits()), Relaxed);
        }
        crate::style::ON_TAIL.store(get_bool("own_tail").unwrap_or(true), Relaxed);
        let sway = get("tail_sway").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(5.0);
        viper::skin_slots::TAIL_SWAY.store((sway.clamp(0.0, 20.0) * 1000.0) as u32, Relaxed);
        crate::skin_hook::RECORD_MOTION.store(get_bool("record_motion").unwrap_or(false), Relaxed);
        crate::skin_hook::RECORD_POSES.store(get_bool("record_poses").unwrap_or(false), Relaxed);
        let v = get("native_room_scale").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0);
        viper::native_mesh::NATIVE_ROOM_SCALE.store(v.to_bits(), Relaxed);
    }
    viper::native_mesh::NATIVE_LINK_INSTANCE.store(get_bool("native_link_instance").unwrap_or(false), Relaxed);
    viper::native_mesh::NATIVE_STICKY_LINK.store(get_bool("native_sticky_link").unwrap_or(false), Relaxed);
    {
        // A comma list of channel numbers, e.g. "17,25,26".
        let mut m = 0u64;
        for c in get("native_lower_fill").unwrap_or("").trim().trim_matches('"').split(',') {
            if let Ok(c) = c.trim().parse::<u32>() {
                if c < 52 {
                    m |= 1 << c;
                }
            }
        }
        viper::native_mesh::NATIVE_LOWER_FILL.store(m, Relaxed);
    }
    if let Some(b) = get_bool("native_mips") {
        viper::textures::DDS_MIPS.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_slot_fix_inv") {
        viper::native_mesh::NATIVE_SLOT_FIX_INV.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_slot_fix") {
        viper::native_mesh::NATIVE_SLOT_FIX.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_spare_low") {
        viper::native_mesh::NATIVE_SPARE_LOW.store(b, Relaxed);
    }
    viper::native_mesh::NATIVE_KEEP_PALETTE.store(get_bool("native_keep_palette").unwrap_or(false), Relaxed);
    viper::native_mesh::NATIVE_SPARE_REST.store(get_bool("native_spare_rest").unwrap_or(false), Relaxed);
    if let Some(b) = get_bool("native_fit_all") {
        viper::native_mesh::NATIVE_FIT_ALL.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_face_fit") {
        viper::native_mesh::NATIVE_FACE_FIT.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_spare_face") {
        viper::native_mesh::NATIVE_SPARE_FACE.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_repose") {
        viper::native_mesh::NATIVE_REPOSE.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_head_all_body") {
        viper::native_mesh::NATIVE_HEAD_ALL_BODY.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_slot_shift") {
        viper::native_mesh::NATIVE_SLOT_SHIFT.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_face_same_bone") {
        viper::native_mesh::NATIVE_FACE_SAME_BONE.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_helper_slots") {
        viper::native_mesh::NATIVE_HELPER_SLOTS.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_forearm_blend") {
        viper::native_mesh::NATIVE_FOREARM_BLEND.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_exact_bones") {
        viper::native_mesh::NATIVE_EXACT_BONES.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_retarget") {
        viper::native_mesh::NATIVE_RETARGET.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_retarget_arms") {
        viper::native_mesh::NATIVE_RETARGET_ARMS.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_linear_tex") {
        viper::native_mesh::NATIVE_LINEAR_TEX.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_head_on_body") {
        viper::native_mesh::NATIVE_HEAD_ON_BODY.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_minimal") {
        viper::native_mesh::NATIVE_MINIMAL.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_hide_others") {
        viper::native_mesh::NATIVE_HIDE_OTHERS.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_in_place") {
        viper::native_mesh::NATIVE_IN_PLACE.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_own_palette") {
        viper::native_mesh::NATIVE_OWN_PALETTE.store(b, Relaxed);
    }
    if let Some(b) = get_bool("native_flip_winding") {
        viper::native_mesh::NATIVE_FLIP_WINDING.store(b, Relaxed);
    }}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "[keys]\nmenu = \"F3\"\n\n[mod]\n# scale = 9\nscale = 2\nto = \"glb:A.glb\" \nscale=3\n\n[other]\nx = 1\n";

    #[test]
    fn only_what_builds_the_model_changes_its_key() {
        let key = |t: &str| Settings::parse(&format!("[mod]\n{t}")).build_key();
        let a = key("skin_exact = true\nnative_hosts = \"0,3\"\nfacial_smile = 0.2");
        assert_eq!(a, key("native_hosts = \"0,3\"\nskin_exact = true\nphysics = false\ndebug = true"));
        assert_ne!(a, key("skin_exact = false\nnative_hosts = \"0,3\""));
        assert_ne!(a, key("skin_exact = true"));
    }

    #[test]
    fn reads_the_mod_table_only() {
        let s = Settings::parse(FILE);
        assert_eq!((s.get("scale"), s.get("TO"), s.get("menu"), s.get("x")), (Some("3"), Some("glb:A.glb"), None, None));
        assert_eq!((s.get_f32("scale"), s.get_bool("to")), (Some(3.0), None));
        assert_eq!(table(FILE, "keys"), [(String::from("menu"), String::from("\"F3\""))]);
        assert_eq!(table(FILE, "mod").len(), 3);
    }

    #[test]
    fn writes_one_key_and_leaves_the_rest() {
        let t = set_mod_key(FILE, "scale", "4");
        assert_eq!(t.matches("scale = 4").count(), 1);
        assert_eq!(Settings::parse(&t).get("scale"), Some("4"));
        assert!(t.contains("# scale = 9") && t.contains("[other]\nx = 1") && t.contains("menu = \"F3\""));
        let t = set_mod_key(FILE, "new", "true");
        assert_eq!((Settings::parse(&t).get_bool("new"), Settings::parse(&t).get("scale")), (Some(true), Some("3")));
        assert_eq!(Settings::parse(&set_mod_key("", "a", "1")).get("a"), Some("1"));
    }
}
