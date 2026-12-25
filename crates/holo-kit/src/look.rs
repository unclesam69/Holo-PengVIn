//! A character model and the files that lie beside it: `.tex` (colours), `.hair` (hair physics),
//! `.morph` (face shapes).

use crate::{model_file, tex_decode};

/// toml `tail_body`: how thick the tail's fur is, 1 as modelled (f32 bits).
pub static TAIL_BODY: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3FA6_6666);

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
    let fur = f32::from_bits(TAIL_BODY.load(core::sync::atomic::Ordering::Relaxed));
    let points = viper::tail_skin::smooth(&mut asset, fur);
    viper::dlog!("tail: {points} points follow a smooth curve, {fur} times as thick");
    // Baked colour texture next to the model: `<stem>.tex` = u32 width, u32 height, RGBA8.
    let tex_path = match full.rfind('.') {
        Some(i) => format!("{}.tex", &full[..i]),
        None => format!("{full}.tex"),
    };
    let tex_wide: Vec<u16> = tex_path.encode_utf16().collect();
    let tex_bytes = viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&tex_wide], ""), 4096 * 4096 * 4 + 8);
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
