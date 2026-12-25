//! Tightly clipped mesh builders for Stage 2A vinyl disc and ambient shadow annulus.

use crate::physics::{DISC_MESH_R, PLATTER_OUTER};

pub(crate) fn build_disc_mesh(segments: u32) -> (Vec<[f32; 2]>, Vec<u16>) {
    let outer_r = DISC_MESH_R / (std::f32::consts::PI / segments as f32).cos();
    let mut verts = Vec::with_capacity((segments + 1) as usize);
    verts.push([0.0, 0.0]);
    for i in 0..segments {
        let a = (i as f32 / segments as f32) * std::f32::consts::TAU;
        verts.push([a.cos() * outer_r, a.sin() * outer_r]);
    }
    let mut indices = Vec::with_capacity((segments * 3) as usize);
    for i in 0..segments {
        indices.push(0);
        indices.push((i + 1) as u16);
        indices.push((((i + 1) % segments) + 1) as u16);
    }
    (verts, indices)
}

pub(crate) fn build_shadow_annulus(segments: u32) -> (Vec<[f32; 2]>, Vec<u16>) {
    let inner_r = PLATTER_OUTER - 0.14;
    let outer_r = PLATTER_OUTER + 0.155;
    let cx = 0.025f32;
    let cy = -0.040f32;
    let mut verts = Vec::with_capacity((segments * 2) as usize);
    let mut indices = Vec::with_capacity((segments * 6) as usize);
    for i in 0..segments {
        let a = (i as f32 / segments as f32) * std::f32::consts::TAU;
        let (ca, sa) = (a.cos(), a.sin());
        verts.push([cx + ca * inner_r, cy + sa * inner_r]);
        verts.push([cx + ca * outer_r, cy + sa * outer_r]);
        let cur = (i * 2) as u16;
        let next = (((i + 1) % segments) * 2) as u16;
        indices.extend_from_slice(&[cur, cur + 1, next + 1, cur, next + 1, next]);
    }
    (verts, indices)
}
