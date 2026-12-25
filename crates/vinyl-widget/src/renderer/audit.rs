//! Offscreen 512x512 RGBA readback helper validating corners, midpoints, and full 4-border alpha == 0.

use std::path::Path;

use crate::config::{FinishKind, PlinthKind};
use super::{BAKE_SIZE, VinylRenderer};

pub(crate) fn render_audit_png(
    renderer: &mut VinylRenderer,
    finish: FinishKind,
    plinth: PlinthKind,
    theta: f32,
    arm_angle: f32,
    lift_height: f32,
    out_path: &Path,
) -> (bool, bool, bool, u8) {
    renderer.set_plinth(plinth);
    renderer.set_finish(finish);
    let rt = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("audit-rt"),
        size: wgpu::Extent3d {
            width: BAKE_SIZE,
            height: BAKE_SIZE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = rt.create_view(&Default::default());
    // Step fluid a couple frames if auditing Liquid so ripples are settled naturally
    let fluid_step = finish == FinishKind::Liquid;
    renderer.render_to_view(&view, theta, 0.6283185, arm_angle, lift_height, 1.25, 0.0, 0.0, 0.35, fluid_step, true);

    let row_bytes = BAKE_SIZE * 4;
    let read_buf = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("audit-buf"),
        size: (row_bytes * BAKE_SIZE) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = renderer.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        rt.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read_buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_bytes),
                rows_per_image: Some(BAKE_SIZE),
            },
        },
        wgpu::Extent3d {
            width: BAKE_SIZE,
            height: BAKE_SIZE,
            depth_or_array_layers: 1,
        },
    );
    renderer.queue.submit(Some(enc.finish()));
    let slice = read_buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
    let data = slice.get_mapped_range();
    let mut straight = vec![0u8; data.len()];
    for (dst, src) in straight.chunks_exact_mut(4).zip(data.chunks_exact(4)) {
        let a = src[3];
        if a == 0 || a == 255 {
            dst.copy_from_slice(src);
        } else {
            let af = a as f32 / 255.0;
            dst[0] = ((src[0] as f32 / af).min(255.0)) as u8;
            dst[1] = ((src[1] as f32 / af).min(255.0)) as u8;
            dst[2] = ((src[2] as f32 / af).min(255.0)) as u8;
            dst[3] = a;
        }
    }
    let px = |x: u32, y: u32| straight[((y * BAKE_SIZE + x) * 4 + 3) as usize];
    let last = BAKE_SIZE - 1;
    let mid = BAKE_SIZE / 2;
    let corners_ok = px(0, 0) == 0 && px(last, 0) == 0 && px(0, last) == 0 && px(last, last) == 0;
    let midpoints_ok =
        px(mid, 0) == 0 && px(mid, last) == 0 && px(0, mid) == 0 && px(last, mid) == 0;
    let mut borders_max_alpha = 0u8;
    for i in 0..BAKE_SIZE {
        borders_max_alpha = borders_max_alpha
            .max(px(i, 0))
            .max(px(i, last))
            .max(px(0, i))
            .max(px(last, i));
    }
    let edges_ok = midpoints_ok && borders_max_alpha == 0;
    let center_ok = px(mid, mid) > 240;
    drop(data);
    read_buf.unmap();

    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let img = image::RgbaImage::from_raw(BAKE_SIZE, BAKE_SIZE, straight).expect("rgba image");
    img.save(out_path).expect("save audit png");
    (corners_ok, edges_ok, center_ok, borders_max_alpha)
}
