//! Downscale-only cover texture management with linear-light 2x2 mipmap generation
//! (256-entry sRGB LUT -> linear box filter -> sRGB encoding; uploaded via `queue.write_texture`).

use std::sync::OnceLock;

use crate::palette::{linear_to_srgb, srgb_to_linear};

fn srgb_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            *slot = srgb_to_linear(i as f32 / 255.0);
        }
        t
    })
}

/// Generates a complete linear-light, alpha-weighted 2x2 box-filter RGBA8 mipmap chain down to 1x1.
/// Preserves stroke brightness/contrast on white-on-indigo label typography (avoids sRGB darkening!).
pub fn generate_rgba_mip_chain(size: u32, level0: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let sz0 = size.max(1);
    let expected = (sz0 as usize) * (sz0 as usize) * 4;
    assert_eq!(level0.len(), expected, "level0 RGBA byte length mismatch");
    let lut = srgb_lut();
    let mut levels: Vec<(u32, Vec<u8>)> = Vec::with_capacity(10);
    levels.push((sz0, level0.to_vec()));
    let mut cur_sz = sz0;
    while cur_sz > 1 {
        let next_sz = (cur_sz / 2).max(1);
        let prev = &levels.last().unwrap().1;
        let stride = cur_sz as usize;
        let mut next = vec![0u8; (next_sz as usize) * (next_sz as usize) * 4];
        for ny in 0..next_sz {
            let y0 = (ny * 2).min(cur_sz - 1) as usize;
            let y1 = (ny * 2 + 1).min(cur_sz - 1) as usize;
            for nx in 0..next_sz {
                let x0 = (nx * 2).min(cur_sz - 1) as usize;
                let x1 = (nx * 2 + 1).min(cur_sz - 1) as usize;
                let idxs = [
                    (y0 * stride + x0) * 4,
                    (y0 * stride + x1) * 4,
                    (y1 * stride + x0) * 4,
                    (y1 * stride + x1) * 4,
                ];
                let mut sum_a = 0.0f32;
                let mut sum_rgb = [0.0f32; 3];
                for i in idxs {
                    let a = prev[i + 3] as f32 / 255.0;
                    sum_a += a;
                    sum_rgb[0] += lut[prev[i] as usize] * a;
                    sum_rgb[1] += lut[prev[i + 1] as usize] * a;
                    sum_rgb[2] += lut[prev[i + 2] as usize] * a;
                }
                let dst = ((ny as usize) * (next_sz as usize) + (nx as usize)) * 4;
                if sum_a <= 1e-5 {
                    next[dst..dst + 4].fill(0);
                } else {
                    for c in 0..3 {
                        let srgb = linear_to_srgb(sum_rgb[c] / sum_a);
                        next[dst + c] = (srgb * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                    next[dst + 3] = ((sum_a * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        levels.push((next_sz, next));
        cur_sz = next_sz;
    }
    levels
}

pub(crate) fn upload_cover_mips(queue: &wgpu::Queue, tex: &wgpu::Texture, size: u32, rgba: &[u8]) {
    let mips = generate_rgba_mip_chain(size, rgba);
    for (level, (sz, data)) in mips.iter().enumerate() {
        // `queue.write_texture` handles non-256-aligned row pitches (e.g. 135*4 = 540 B) automatically.
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(sz * 4),
                rows_per_image: Some(*sz),
            },
            wgpu::Extent3d {
                width: *sz,
                height: *sz,
                depth_or_array_layers: 1,
            },
        );
    }
}

pub(crate) fn create_cover_texture_and_upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: u32,
    rgba: &[u8],
) -> (wgpu::Texture, wgpu::TextureView) {
    let sz = size.max(1);
    let mip_level_count = (sz as f32).log2().floor() as u32 + 1;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vinyl-cover"),
        size: wgpu::Extent3d {
            width: sz,
            height: sz,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    upload_cover_mips(queue, &tex, sz, rgba);
    let view = tex.create_view(&Default::default());
    (tex, view)
}
