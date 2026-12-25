//! A character model and the files that lie beside it: `.tex` (colours), `.hair` (hair physics),
//! `.morph` (face shapes).

use core::sync::atomic::Ordering::Relaxed;

use crate::{model_file, tex_decode};

/// toml `tail_body`: how thick the tail's fur is, 1 as modelled (f32 bits).
pub static TAIL_BODY: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3FA6_6666);

/// toml `miami`: the look made for the game's light, for models that have one (`<stem>.miami.tex` and `.miami.surf`,
/// tools/holo_light.py).
pub static MIAMI: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Whether the model read last has one.
pub static HAS_MIAMI: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// A model read from its file, with the colours that go on it.
pub struct Look {
    pub asset: viper::glb::GlbAsset,
    /// Width, height, and the bytes with where in them the pixels (RGBA8) start.
    tex: Option<(u32, u32, Vec<u8>, usize)>,
}

impl Look {
    pub fn colours(&self) -> Option<(u32, u32, &[u8])> {
        self.tex.as_ref().map(|(w, h, b, at)| (*w, *h, &b[*at..]))
    }
}

/// Reads a model and what lies next to it. Its hair and face are kept for the next install. The error
/// says why the file can't be used; None if it isn't there.
pub fn read_look(glb_path: &str) -> Result<Look, Option<String>> {
    let full = viper::replace::resolve_glb_path(glb_path);
    let Ok(bytes) = model_file::read(&full, "native_mesh") else {
        return Err(None);
    };
    let mut asset = match viper::glb::GlbAsset::from_bytes_with_coords(&bytes, viper::glb::CoordSystem::GltfYUp) {
        Ok(a) => a,
        Err(e) => return Err(Some(format!("the file can't be read as a mesh ({e})"))),
    };
    if !asset.has_skin_weights() {
        asset.auto_skin_humanoid();
    }
    let fur = f32::from_bits(TAIL_BODY.load(Relaxed));
    let points = viper::tail_skin::smooth(&mut asset, fur);
    viper::dlog!("tail: {points} points follow a smooth curve, {fur} times as thick");
    // Baked colour texture next to the model: `<stem>.tex` = u32 width, u32 height, RGBA8.
    let stem = full.rfind('.').map_or(full.as_str(), |i| &full[..i]);
    let beside = |ending: &str, most: usize| {
        let wide: Vec<u16> = format!("{stem}{ending}").encode_utf16().collect();
        viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&wide], ""), most)
    };
    // (Both of its files, or it isn't there. The small one tells whether to offer it.)
    let surface = beside(".miami.surf", 2048 * 2048 * 4 + 8);
    HAS_MIAMI.store(surface.is_some(), Relaxed);
    let miami = surface.filter(|_| MIAMI.load(Relaxed)).and_then(|s| Some((s, beside(".miami.tex", 4096 * 4096 * 4 + 8)?)));
    let (surface, tex_path, tex_bytes) = match miami {
        Some((s, t)) => (Some(s), format!("{stem}.miami.tex"), Some(t)),
        None => (beside(".surf", 2048 * 2048 * 4 + 8), format!("{stem}.tex"), beside(".tex", 4096 * 4096 * 4 + 8)),
    };
    // Hair rig next to the model (`<stem>.hair`, tools/full_detail.py): hair physics.
    let hair_path = match full.rfind('.') {
        Some(i) => format!("{}.hair", &full[..i]),
        None => format!("{full}.hair"),
    };
    let hair_wide: Vec<u16> = hair_path.encode_utf16().collect();
    let rig = viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&hair_wide], ""), 4 * 1024 * 1024)
        .and_then(|b| core::str::from_utf8(&b).ok().and_then(viper::hair_sim::HairRig::parse));
    match &rig {
        Some(r) => viper::log!("hair physics: rig '{hair_path}' with {} chains", r.chains.len()),
        None => viper::dlog!("hair physics: no rig at '{hair_path}'"),
    }
    *viper::hair_sim::HAIR_RIG.lock() = rig;
    // Face shapes next to the model (`<stem>.morph`, tools/full_detail.py): blink and mouth.
    let morph_path = match full.rfind('.') {
        Some(i) => format!("{}.morph", &full[..i]),
        None => format!("{full}.morph"),
    };
    let morph_wide: Vec<u16> = morph_path.encode_utf16().collect();
    let shapes = viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&morph_wide], ""), 8 * 1024 * 1024)
        .and_then(|b| core::str::from_utf8(&b).ok().and_then(viper::face_morph::FaceShapes::parse));
    match &shapes {
        Some(f) => viper::log!("face animation: {} shapes from '{morph_path}'", f.shapes.len()),
        None => viper::dlog!("face animation: no shapes at '{morph_path}'"),
    }
    *viper::face_morph::FACE_SHAPES.lock() = shapes;
    // What she is made of (tools/holo_light.py), laid out like the `.tex`.
    let picture = |b: Vec<u8>| {
        let n = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
        let (w, h) = (n(0)?, n(4)?);
        (b.len() == 8 + w as usize * h as usize * 4).then(|| (w, h, b[8..].to_vec()))
    };
    let surface = surface.and_then(picture);
    // Its relief, if it has one: weave, seams, strands.
    let relief = beside(if tex_path.ends_with(".miami.tex") { ".miami.norm" } else { ".norm" }, 2048 * 2048 * 4 + 8).and_then(picture);
    let size = |p: &Option<(u32, u32, Vec<u8>)>| p.as_ref().map(|s| (s.0, s.1));
    viper::log!("colours from '{tex_path}', surface map {:?}, relief {:?}", size(&surface), size(&relief));
    // (The finer models are those with a relief: the others are to stay as they are, in everything.)
    viper::chains::GIVING.store(relief.is_some(), Relaxed);
    *viper::native_mesh::RELIEF_MAP.lock() = relief;
    *viper::native_mesh::SURFACE_MAP.lock() = surface;
    crate::style::load();
    let sidecar = tex_bytes.and_then(|b| {
        if b.len() < 8 {
            return None;
        }
        let w = u32::from_le_bytes(b[0..4].try_into().ok()?);
        let h = u32::from_le_bytes(b[4..8].try_into().ok()?);
        (b.len() == 8 + (w as usize) * (h as usize) * 4).then_some((w, h, b, 8))
    });
    let mut embedded_rgba: Option<(u32, u32, Vec<u8>)> = None;
    if sidecar.is_some() {
        viper::dlog!("using baked texture {tex_path}");
    } else if !asset.materials.is_empty() {
        // No `<stem>.tex` sidecar: decode the embedded `.glb` base-color texture from the
        // material that covers the most triangles so the model keeps its UVs and texture
        // instead of falling back to a flat vertex-colour palette.
        let mut mat_tris = vec![0usize; asset.materials.len()];
        for &mi in &asset.triangle_materials {
            if let Some(slot) = mat_tris.get_mut(mi as usize) {
                *slot += 1;
            }
        }
        let mut order: Vec<usize> = (0..asset.materials.len())
            .filter(|&mi| asset.materials[mi].base_color_image.is_some())
            .collect();
        order.sort_by(|&a, &b| mat_tris[b].cmp(&mat_tris[a]).then_with(|| a.cmp(&b)));
        for mi in order {
            if let Some(ref img) = asset.materials[mi].base_color_image {
                if let Some(dec) = tex_decode::decode_image_rgba8(&img.bytes) {
                    let mut rgba = Vec::with_capacity(dec.pixels.len() * 4);
                    for px in &dec.pixels {
                        rgba.extend_from_slice(px);
                    }
                    viper::log!(
                        "decoded embedded texture {}x{} (material #{mi}, {} tris) for native_mesh",
                        dec.width,
                        dec.height,
                        mat_tris[mi]
                    );
                    embedded_rgba = Some((dec.width, dec.height, rgba));
                    break;
                }
            }
        }
    }
    let tex = sidecar.or_else(|| embedded_rgba.map(|(w, h, px)| (w, h, px, 0)));
    let lined = viper::skirt_lining::line(&mut asset, |uv| {
        let (w, h, bytes, at) = tex.as_ref()?;
        let on = |x: f32, n: u32| (((x - x.floor()) * n as f32) as usize).min(n as usize - 1);
        let i = at + 4 * (on(uv[1], *h) * *w as usize + on(uv[0], *w));
        bytes.get(i..i + 3)?.try_into().ok()
    });
    viper::dlog!("skirt: {lined} points of lining");
    Ok(Look { asset, tex })
}
