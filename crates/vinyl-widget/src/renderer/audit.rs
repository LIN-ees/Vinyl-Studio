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
    let rt_w = if plinth.is_sleeve() {
        ((BAKE_SIZE as f32) * crate::sleeve::SLEEVE_ASPECT).round() as u32
    } else {
        BAKE_SIZE
    };
    let rt_h = BAKE_SIZE;
    let rt = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("audit-rt"),
        size: wgpu::Extent3d {
            width: rt_w,
            height: rt_h,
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
    renderer.render_to_view(&view, theta, 0.6283185, arm_angle, lift_height, 1.25, 0.0, 0.0, 0.35, fluid_step, true, 0.0);

    // Align bytes_per_row to 256 (required by DX12 copy_texture_to_buffer for non-512 widths like 737).
    let unpadded = rt_w * 4;
    let padded = unpadded.div_ceil(256) * 256;
    let read_buf = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("audit-buf"),
        size: (padded * rt_h) as u64,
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
                bytes_per_row: Some(padded),
                rows_per_image: Some(rt_h),
            },
        },
        wgpu::Extent3d {
            width: rt_w,
            height: rt_h,
            depth_or_array_layers: 1,
        },
    );
    renderer.queue.submit(Some(enc.finish()));
    let slice = read_buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
    let data = slice.get_mapped_range();
    let mut straight = vec![0u8; (unpadded * rt_h) as usize];
    for y in 0..rt_h {
        let src_row = &data[(y * padded) as usize..(y * padded + unpadded) as usize];
        let dst_row = &mut straight[(y * unpadded) as usize..((y + 1) * unpadded) as usize];
        for (dst, src) in dst_row.chunks_exact_mut(4).zip(src_row.chunks_exact(4)) {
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
    }
    let px = |x: u32, y: u32| straight[((y * rt_w + x) * 4 + 3) as usize];
    let last_x = rt_w - 1;
    let last_y = rt_h - 1;
    let mid_x = rt_w / 2;
    let mid_y = rt_h / 2;
    let center_x = if plinth.is_sleeve() {
        let scx = renderer.sleeve_state.0;
        (((scx / crate::sleeve::SLEEVE_ASPECT) * 0.5 + 0.5) * (rt_w as f32)).round().clamp(0.0, last_x as f32) as u32
    } else {
        mid_x
    };
    let corners_ok = px(0, 0) == 0 && px(last_x, 0) == 0 && px(0, last_y) == 0 && px(last_x, last_y) == 0;
    let midpoints_ok =
        px(mid_x, 0) == 0 && px(mid_x, last_y) == 0 && px(0, mid_y) == 0 && px(last_x, mid_y) == 0;
    let mut borders_max_alpha = 0u8;
    for x in 0..rt_w {
        borders_max_alpha = borders_max_alpha.max(px(x, 0)).max(px(x, last_y));
    }
    for y in 0..rt_h {
        borders_max_alpha = borders_max_alpha.max(px(0, y)).max(px(last_x, y));
    }
    let edges_ok = midpoints_ok && borders_max_alpha == 0;
    let center_ok = px(center_x, mid_y) > 240;
    drop(data);
    read_buf.unmap();

    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let img = image::RgbaImage::from_raw(rt_w, rt_h, straight).expect("rgba image");
    img.save(out_path).expect("save audit png");
    (corners_ok, edges_ok, center_ok, borders_max_alpha)
}
