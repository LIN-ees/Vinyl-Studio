//! Unit tests for Stage 2B vinyl-widget (13 deterministic, GPU-free tests).

use std::time::{Duration, Instant};

use crate::autostart;
use crate::config::{resolve_config_path_with, FinishKind, PlinthKind, SpeedPreset, WidgetConfig};
use crate::hud_layout::{
    build_hud_data, compact_source_name, compute_hud_pill_width_dip, compute_hud_placement,
    format_timecode, hit_test_hud_zone, is_cursor_in_hover_zone, seek_pct_from_x,
    visual_bounds_rect, HudHitZone, HudSeekState,
};
use crate::hud_render::{
    hit_test_hud_button, hud_btn_centers, hud_vertical_layout, HudButton, HudRenderData,
    HudRenderer, HUD_PILL_H, HUD_PILL_W, HUD_SHADOW_PAD,
};
use crate::media_source::{
    are_all_browsers_blocked, friendly_source_name, handle_media_source_cmd, is_browser_source,
    is_safe_uwp_aumid, pick_best_session_index, pin_source, process_names_for_app_id,
    toggle_block_browsers, toggle_ignore_source, SessionSummary,
};
use crate::win32_shell::{
    CMD_SRC_AUTO, CMD_SRC_BLOCK_BROWSERS, CMD_SRC_CLEAR_BLOCKED, CMD_SRC_IGNORE_CURRENT,
    CMD_SRC_PIN_BASE, CMD_SRC_UNBLOCK_BASE,
};
use windows::Win32::Foundation::RECT;
use crate::drag::DragState;
use crate::palette::{
    curate_hud_accent_rgb, extract_vinyl_palette, oklab_to_rgb, rgb_to_oklab,
    wcag_contrast_ratio, DARK_AMBER_RGB, LIGHT_AMBER_RGB,
};
use crate::physics::{
    angle_for_radius, compute_smtc_progress, desired_frame_interval, hit_test_ndc,
    stylus_pos_for_angle, VirtualGravity, GROOVE_INNER, GROOVE_OUTER, SMTC_NO_DURATION_PROGRESS,
};
use crate::renderer::generate_rgba_mip_chain;
use crate::smtc::{crop_cover_square_rgba, fnv1a_64, SmtcSnapshot};
use crate::win32_shell::truncate_utf16_safe;

#[test]
fn tonearm_law_of_cosines_round_trip() {
    for i in 0..=20 {
        let r = GROOVE_INNER + (i as f32 / 20.0) * (GROOVE_OUTER - GROOVE_INNER);
        let a = angle_for_radius(r);
        let (_, _, rr) = stylus_pos_for_angle(a);
        assert!((rr - r).abs() < 1e-4, "r mismatch: {rr} vs {r}");
    }
}

#[test]
fn hit_test_joint_disc_and_tonearm() {
    assert!(hit_test_ndc(0.0, 0.0, 0.05, false));
    assert!(hit_test_ndc(0.78, 0.0, 0.05, false));
    assert!(hit_test_ndc(0.765, 0.585, 0.05, false)); // pivot outside disc
    assert!(hit_test_ndc(0.775, 0.76, 0.05, false)); // counterweight outside disc
    assert!(!hit_test_ndc(-0.96, 0.96, 0.05, false));
    assert!(!hit_test_ndc(-0.96, -0.96, 0.05, false));
}

#[test]
fn plinth_hit_test_and_scale_bounds() {
    assert!(hit_test_ndc(-0.78, 0.70, 0.0, true)); // inside plinth corner region
    assert!(!hit_test_ndc(-0.84, 0.84, 0.0, true)); // rounded corner cut-out
    assert!(!hit_test_ndc(-0.92, 0.0, 0.0, true)); // outside plinth
    assert_eq!(PlinthKind::None.scene_scale(), 1.0);
    assert_eq!(PlinthKind::Aluminum.scene_scale(), 0.84);
    assert!(0.845 + 0.028 + 0.085 < 1.0); // drop shadow margin strictly inside [-1, 1]
}

#[test]
fn smtc_progress_handles_no_duration_and_stale_ts() {
    assert_eq!(compute_smtc_progress(true, 0.0, 0.0, -1.0), SMTC_NO_DURATION_PROGRESS);
    assert_eq!(compute_smtc_progress(true, 10.0, 100.0, -1.0), 0.10);
    assert!((compute_smtc_progress(true, 10.0, 100.0, 15.0) - 0.25).abs() < 1e-5);
    assert!((compute_smtc_progress(false, 10.0, 100.0, 15.0) - 0.10).abs() < 1e-5);
    assert_eq!(compute_smtc_progress(true, 95.0, 100.0, 30.0), 1.0);
}

#[test]
fn utf16_tooltip_truncation_preserves_surrogate_pairs() {
    let short = truncate_utf16_safe("Vinyl Studio — ☾ - 沙皮", 127);
    assert_eq!(*short.last().unwrap(), 0);
    let with_emoji = format!("{}🎵🎵🎵🎵", "A".repeat(122));
    let trunc = truncate_utf16_safe(&with_emoji, 127);
    assert!(trunc.len() <= 128);
    assert_eq!(*trunc.last().unwrap(), 0);
    assert!(String::from_utf16(&trunc[..trunc.len() - 1]).is_ok());
}

#[test]
fn cover_center_square_crop_handles_16_by_9() {
    let mut wide = image::RgbaImage::new(320, 180);
    for y in 0..180 {
        for x in 0..320 {
            let p = if x >= 70 && x < 250 {
                image::Rgba([0, 220, 40, 255])
            } else {
                image::Rgba([220, 0, 0, 255])
            };
            wide.put_pixel(x, y, p);
        }
    }
    let dyn_img = image::DynamicImage::ImageRgba8(wide);
    let (out_size, out) = crop_cover_square_rgba(&dyn_img, 64);
    assert_eq!(out_size, 64);
    assert_eq!(out.len(), 64 * 64 * 4);
    assert!(out[1] > 180 && out[0] < 40);
    assert_ne!(fnv1a_64(b"abc"), fnv1a_64(b"abd"));
}

#[test]
fn cover_downscale_only_preserves_small_and_caps_large() {
    let small = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        135,
        135,
        image::Rgba([40, 80, 160, 255]),
    ));
    let (small_sz, small_rgba) = crop_cover_square_rgba(&small, 512);
    assert_eq!(small_sz, 135);
    assert_eq!(small_rgba.len(), 135 * 135 * 4);

    let mut wide = image::RgbaImage::new(1920, 1080);
    for y in 0..1080 {
        for x in 0..1920 {
            let p = if x >= 420 && x < 1500 {
                image::Rgba([10, 200, 30, 255])
            } else {
                image::Rgba([220, 10, 10, 255])
            };
            wide.put_pixel(x, y, p);
        }
    }
    let (lg_sz, lg_rgba) = crop_cover_square_rgba(&image::DynamicImage::ImageRgba8(wide), 512);
    assert_eq!(lg_sz, 512);
    assert_eq!(lg_rgba.len(), 512 * 512 * 4);
    assert!(lg_rgba[1] > 180 && lg_rgba[0] < 40);
}

#[test]
fn mip_chain_dimensions_match_npot_and_pot() {
    let npot = vec![128u8; 135 * 135 * 4];
    let npot_dims: Vec<u32> = generate_rgba_mip_chain(135, &npot).into_iter().map(|(sz, _)| sz).collect();
    assert_eq!(npot_dims, vec![135, 67, 33, 16, 8, 4, 2, 1]);

    let pot = vec![64u8; 512 * 512 * 4];
    let pot_dims: Vec<u32> = generate_rgba_mip_chain(512, &pot).into_iter().map(|(sz, _)| sz).collect();
    assert_eq!(pot_dims.len(), 10);
    assert_eq!(*pot_dims.first().unwrap(), 512);
    assert_eq!(*pot_dims.last().unwrap(), 1);
}

#[test]
fn linear_light_mip_preserves_bright_energy() {
    // Alternating pure black (0) & pure white (255) checkerboard in sRGB:
    // Naive sRGB avg = 128; true linear-light avg = sqrt(0.5) -> ~188!
    let lvl0 = [
        0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255,
    ];
    let chain = generate_rgba_mip_chain(2, &lvl0);
    assert_eq!(chain.len(), 2);
    let m1 = &chain[1].1;
    assert!(m1[0] >= 184 && m1[0] <= 192, "expected linear-light ~188, got {}", m1[0]);
    assert_eq!(m1[3], 255);
}

#[test]
fn oklab_round_trip_and_determinism() {
    let samples = [
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        [0.85, 0.22, 0.14],
        [0.12, 0.45, 0.88],
        [0.32, 0.72, 0.48],
    ];
    for s in samples {
        let lab = rgb_to_oklab(s[0], s[1], s[2]);
        let back = oklab_to_rgb(lab[0], lab[1], lab[2]);
        for c in 0..3 {
            assert!((s[c] - back[c]).abs() < 1e-3, "oklab mismatch {s:?} vs {back:?}");
        }
    }
}

#[test]
fn oklab_curated_contrast_invariants() {
    let mut img = vec![0u8; 64 * 64 * 4];
    for y in 0..64 {
        for x in 0..64 {
            let i = (y * 64 + x) * 4;
            if x < 32 {
                img[i] = 28;
                img[i + 1] = 52;
                img[i + 2] = 110;
            } else {
                img[i] = 210;
                img[i + 1] = 120;
                img[i + 2] = 58;
            }
            img[i + 3] = 255;
        }
    }
    let p1 = extract_vinyl_palette(&img, 64, 64);
    let p2 = extract_vinyl_palette(&img, 64, 64);
    assert_eq!(p1, p2);
    let rim_l = rgb_to_oklab(p1.rim_highlight[0], p1.rim_highlight[1], p1.rim_highlight[2])[0];
    assert!(rim_l >= 0.80, "rim highlight should be luminous, got L={rim_l}");
}

#[test]
fn virtual_gravity_decays_to_sleep() {
    let mut g = VirtualGravity::default();
    g.inject_shake(2.5, -1.8);
    assert!(g.should_step_fluid());
    for _ in 0..240 {
        g.step(0.05, 0.0);
    }
    assert!(!g.should_step_fluid(), "gravity failed to decay to sleep: energy={}", g.energy);
    assert!(g.is_settled());
}

#[test]
fn adaptive_frame_interval_rules() {
    let f30 = Duration::from_nanos(33_333_333);
    let f60 = Duration::from_nanos(16_666_667);
    assert_eq!(desired_frame_interval(SpeedPreset::Ambient, FinishKind::Holo, true, true, false, true), f30);
    assert_eq!(desired_frame_interval(SpeedPreset::Ambient, FinishKind::Holo, true, true, false, false), f60);
    assert_eq!(desired_frame_interval(SpeedPreset::Ambient, FinishKind::Holo, false, true, false, true), f60);
    assert_eq!(desired_frame_interval(SpeedPreset::Ambient, FinishKind::Holo, true, false, false, true), f60);
    assert_eq!(desired_frame_interval(SpeedPreset::Ambient, FinishKind::Liquid, true, true, true, true), f60);
    assert_eq!(desired_frame_interval(SpeedPreset::Ambient, FinishKind::Liquid, true, true, false, true), f30);
    assert_eq!(desired_frame_interval(SpeedPreset::Gentle, FinishKind::Holo, true, true, false, true), f60);
    assert_eq!(desired_frame_interval(SpeedPreset::Realistic, FinishKind::Holo, true, true, false, true), f60);
}

#[test]
fn drag_continuous_multi_step_no_drift_and_multimonitor() {
    let mut drag = DragState::default();
    let t0 = Instant::now();
    drag.on_left_down_at((100, 200), (500, 400), t0);
    assert!(drag.is_tracking());

    let mut t = t0;
    let mut last_win = (500, 400);
    // 25 continuous steps: steady move, reversal, and negative multi-monitor target (-300, -150).
    for i in 1..=25 {
        t += Duration::from_millis(8);
        let cursor = if i <= 10 {
            (100 + i * 20, 200 + i * 10)
        } else if i <= 18 {
            let k = i - 10;
            (300 - k * 35, 300 - k * 25)
        } else {
            let k = i - 18;
            // Final step hits cursor=(-700, -350) -> window=(-300, -150)
            (20 - k * 103 + if k == 7 { 1 } else { 0 }, 100 - k * 64 - if k == 7 { 2 } else { 0 })
        };
        let expected = (500 + (cursor.0 - 100), 400 + (cursor.1 - 200));
        let (win_pos, (ax, ay)) = drag.step_with_cursor(cursor, t).expect("expected drag step");
        assert_eq!(win_pos, expected, "step {i} drifted");
        assert!(ax >= -3.5 && ax <= 3.5 && ay >= -3.5 && ay <= 3.5, "unclamped impulse ({ax}, {ay})");
        last_win = win_pos;
    }
    assert_eq!(last_win, (-300, -150));
    let end = drag.on_left_up();
    assert!(end.was_drag);
    assert_eq!(end.final_pos, Some((-300, -150)));
    assert!(!drag.is_tracking());
}

#[test]
fn drag_single_click_under_threshold_never_marks_drag() {
    let mut drag = DragState::default();
    let t0 = Instant::now();
    drag.on_left_down_at((200, 200), (600, 500), t0);
    assert!(drag.step_with_cursor((202, 202), t0 + Duration::from_millis(10)).is_none()); // hypot 2.83 <= 4
    assert!(drag.step_with_cursor((204, 200), t0 + Duration::from_millis(20)).is_none()); // hypot 4.00 <= 4
    let end = drag.on_left_up();
    assert!(!end.was_drag);
    assert_eq!(end.final_pos, None);
    assert!(!drag.is_tracking());
}

#[test]
fn drag_cancel_stops_tracking_and_suppresses_trailing_click() {
    let mut drag = DragState::default();
    let t0 = Instant::now();
    drag.on_left_down_at((100, 100), (300, 300), t0);
    let step = drag.step_with_cursor((120, 115), t0 + Duration::from_millis(10));
    assert_eq!(step.map(|(p, _)| p), Some((320, 315)));

    let cancelled = drag.cancel(None, false);
    assert!(cancelled.was_drag);
    assert_eq!(cancelled.final_pos, Some((320, 315)));
    assert!(!drag.is_tracking());

    // Trailing WM_LBUTTONUP must neither fire a ghost click nor return final_pos to re-save widget.json.
    let trailing = drag.on_left_up();
    assert!(trailing.was_drag);
    assert_eq!(trailing.final_pos, None);

    // Next press cleanly resets state.
    drag.on_left_down_at((50, 50), (400, 400), t0 + Duration::from_millis(50));
    let click_end = drag.on_left_up();
    assert!(!click_end.was_drag);
    assert_eq!(click_end.final_pos, None);
}

fn temp_widget_cfg_path(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("vinyl_wcfg_test_{tag}_{nanos}"));
    let _ = std::fs::create_dir_all(&dir);
    dir.join("widget.json")
}

#[test]
fn config_atomic_save_and_load_roundtrip() {
    let p = temp_widget_cfg_path("roundtrip");
    let cfg = WidgetConfig {
        x: Some(123),
        y: Some(456),
        size_logical: 320,
        finish: FinishKind::Pearl,
        plinth: PlinthKind::Walnut,
        speed_preset: SpeedPreset::Gentle,
        always_on_top: false,
        click_through_locked: false,
        adaptive_30fps: true,
        show_hover_hud: false,
        hud_dynamic_accent: true,
        auto_hide_fullscreen: true,
        toggle_hotkey: Some("Ctrl+Alt+Shift+V".to_string()),
        pinned_source: Some("cloudmusic.exe".to_string()),
        ignored_sources: vec!["msedge.exe".to_string()],
        sleeve_direction: Default::default(),
        fetch_hd_cover: false,
        extra: serde_json::Map::new(),
    };
    cfg.save_to(&p).unwrap();
    let loaded = WidgetConfig::load_from(&p);
    assert_eq!(loaded.x, Some(123));
    assert_eq!(loaded.y, Some(456));
    assert_eq!(loaded.size_logical, 320);
    assert_eq!(loaded.finish, FinishKind::Pearl);
    assert_eq!(loaded.plinth, PlinthKind::Walnut);
    assert_eq!(loaded.speed_preset, SpeedPreset::Gentle);
    assert!(!loaded.always_on_top);
    assert_eq!(loaded.ignored_sources, vec!["msedge.exe"]);
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    assert!(!tmp.exists(), "leftover tmp file should not exist");
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn config_load_handles_missing_and_corrupt_json() {
    let p = temp_widget_cfg_path("corrupt");
    assert_eq!(WidgetConfig::load_from(&p).size_logical, 260);
    std::fs::write(&p, "").unwrap();
    assert_eq!(WidgetConfig::load_from(&p).finish, FinishKind::Holo);
    std::fs::write(&p, "{not valid json").unwrap();
    assert_eq!(WidgetConfig::load_from(&p).plinth, PlinthKind::None);
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn config_load_from_minimal_three_key_json_fills_defaults() {
    let p = temp_widget_cfg_path("minimal");
    std::fs::write(&p, r#"{"finish":"liquid","plinth":"acrylic","speed_preset":"realistic"}"#).unwrap();
    let cfg = WidgetConfig::load_from(&p);
    assert_eq!(cfg.finish, FinishKind::Liquid);
    assert_eq!(cfg.plinth, PlinthKind::Acrylic);
    assert_eq!(cfg.speed_preset, SpeedPreset::Realistic);
    assert_eq!(cfg.size_logical, 260);
    assert!(cfg.always_on_top);
    assert!(cfg.adaptive_30fps);
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn config_roundtrip_preserves_unknown_future_keys() {
    let p = temp_widget_cfg_path("future_keys");
    std::fs::write(&p, r#"{"finish":"holo","future_flag":{"nested":42}}"#).unwrap();
    let mut cfg = WidgetConfig::load_from(&p);
    cfg.finish = FinishKind::Classic;
    cfg.save_to(&p).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(raw["finish"], "classic");
    assert_eq!(raw["future_flag"]["nested"], 42);
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn autostart_registry_roundtrip_on_isolated_test_key() {
    let subkey = format!(r"Software\VinylStudioUnitTest_{}", std::process::id());
    let name = "VinylStudioTestEntry";
    let cmd = autostart::format_run_command(std::path::Path::new(r"C:\Apps\VinylStudio\vinyl-widget.exe"));
    assert_eq!(cmd, r#""C:\Apps\VinylStudio\vinyl-widget.exe""#);

    autostart::set_enabled_in(&subkey, name, &cmd, false).unwrap();
    assert!(!autostart::is_enabled_in(&subkey, name));

    autostart::set_enabled_in(&subkey, name, &cmd, true).unwrap();
    assert!(autostart::is_enabled_in(&subkey, name));

    autostart::set_enabled_in(&subkey, name, &cmd, false).unwrap();
    assert!(!autostart::is_enabled_in(&subkey, name));
    autostart::delete_test_subkey(&subkey);
}

#[test]
fn config_portable_flag_resolves_local_data_dir() {
    let dir = temp_widget_cfg_path("portable").parent().unwrap().to_path_buf();
    let local_app = std::path::PathBuf::from(r"C:\Users\Test\AppData\Local");
    assert_eq!(
        resolve_config_path_with(None, Some(&dir), Some(local_app.clone())),
        local_app.join("VinylStudio").join("widget.json")
    );
    std::fs::write(dir.join("portable.flag"), "").unwrap();
    assert_eq!(
        resolve_config_path_with(None, Some(&dir), Some(local_app.clone())),
        dir.join("data").join("widget.json")
    );
    let env_ov = std::path::PathBuf::from(r"C:\Temp\override.json");
    assert_eq!(
        resolve_config_path_with(Some(env_ov.clone()), Some(&dir), Some(local_app)),
        env_ov
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hud_placement_centers_below_widget_in_normal_space() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let widget = RECT { left: 800, top: 200, right: 1060, bottom: 460 };
    let vis = visual_bounds_rect(widget, false);
    let pl = compute_hud_placement(widget, work, 96, false);
    assert!(!pl.flipped_above);
    assert_eq!(pl.pill_w_dip, 240);
    assert_eq!(pl.pill_right - pl.pill_left, 240);
    assert_eq!(pl.pill_left, 800 + 10 + 3, "240 DIP centered with +3 DIP proportional optical shift");
    assert_eq!(pl.pill_top, vis.bottom + 13);
    assert!(pl.pill_top < widget.bottom + 13, "must anchor to visual platter edge, not HWND");
}

#[test]
fn hud_placement_anchors_to_plinth_visual_edge_tighter_than_hwnd() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let widget = RECT { left: 800, top: 200, right: 1060, bottom: 460 };
    let vis_naked = visual_bounds_rect(widget, false);
    let vis_plinth = visual_bounds_rect(widget, true);
    let pl_naked = compute_hud_placement(widget, work, 96, false);
    let pl_plinth = compute_hud_placement(widget, work, 96, true);
    assert_eq!(pl_naked.pill_top - vis_naked.bottom, 13);
    assert_eq!(pl_plinth.pill_top - vis_plinth.bottom, 11);
    assert_eq!(pl_plinth.pill_w_dip, 220, "260px plinth (219.7 DIP) aligns flush with 220 DIP pill");
    assert_eq!((pl_plinth.pill_left + pl_plinth.pill_right) / 2, (vis_plinth.left + vis_plinth.right) / 2);
    assert!(pl_plinth.pill_top > pl_naked.pill_top, "plinth extends farther than naked disc");
    // Flipped 160px naked disc: counterweight top is near ARM_PIVOT.y + ARM_REAR = 0.750 NDC (< 0.794).
    let s_widget = RECT { left: 1728, top: 840, right: 1888, bottom: 1000 };
    let vis_s = visual_bounds_rect(s_widget, false);
    let pl_s = compute_hud_placement(s_widget, work, 96, false);
    assert!(pl_s.flipped_above);
    assert_eq!(pl_s.pill_w_dip, 220);
    assert_eq!(vis_s.top - pl_s.pill_bottom, 13);
    assert_eq!(pl_s.pill_right, 1920 - 12, "clamp uses 220x58 pill body, not 22 DIP shadow pad");
}

#[test]
fn hud_placement_clamps_horizontally_for_160px_bottom_right_and_flips_above() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    // 160px widget docked 32px from bottom-right
    let widget = RECT { left: 1728, top: 840, right: 1888, bottom: 1000 };
    let vis = visual_bounds_rect(widget, false);
    let pl = compute_hud_placement(widget, work, 96, false);
    assert!(pl.flipped_above, "expected flip above taskbar");
    assert_eq!(pl.pill_right, 1920 - 12, "pill must clamp cleanly inside work.right");
    assert_eq!(pl.pill_left, 1920 - 12 - 220);
    assert_eq!(pl.pill_bottom, vis.top - 13);
}

#[test]
fn hud_placement_clamps_left_edge_for_small_widget() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let widget = RECT { left: 10, top: 100, right: 170, bottom: 260 };
    let pl = compute_hud_placement(widget, work, 96, false);
    assert!(!pl.flipped_above);
    assert_eq!(pl.pill_left, 12);
    assert_eq!(pl.pill_right, 12 + 220);
}

#[test]
fn hud_responsive_width_and_proportional_optical_offset() {
    assert_eq!(compute_hud_pill_width_dip(160.0, false), 220.0);
    assert_eq!(compute_hud_pill_width_dip(260.0, false), 240.0);
    assert_eq!(compute_hud_pill_width_dip(360.0, false), 300.0);
    assert_eq!(compute_hud_pill_width_dip(260.0, true), 220.0);
    assert_eq!(compute_hud_pill_width_dip(360.0, true), 300.0);
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    let w160 = RECT { left: 500, top: 200, right: 660, bottom: 360 };
    let p160 = compute_hud_placement(w160, work, 96, false);
    assert_eq!((p160.pill_left + p160.pill_right) / 2 - 580, 2); // (160 * 0.012).round() = 2
    let w260 = RECT { left: 500, top: 200, right: 760, bottom: 460 };
    let p260 = compute_hud_placement(w260, work, 96, false);
    assert_eq!((p260.pill_left + p260.pill_right) / 2 - 630, 3); // (260 * 0.012).round() = 3
}

#[test]
fn wgsl_and_rust_geometry_constants_stay_in_sync() {
    let common = include_str!("shaders/common.wgsl");
    let plinth = include_str!("shaders/plinth.wgsl");
    assert!(common.contains(&format!("PLATTER_OUTER: f32 = {:.3};", crate::physics::PLATTER_OUTER)));
    let half_line = plinth.lines().find(|l| l.contains("let half_ext = vec2<f32>(")).expect("half_ext line");
    let r_line = plinth.lines().find(|l| l.contains("let corner_r = ")).expect("corner_r line");
    let parse_f = |s: &str| s.trim().parse::<f32>().expect("float");
    let half_v = parse_f(half_line.split("vec2<f32>(").nth(1).unwrap().split(',').next().unwrap());
    let r_v = parse_f(r_line.split("corner_r = ").nth(1).unwrap().trim_end_matches(';'));
    assert!((half_v + r_v - crate::physics::PLINTH_HALF).abs() < 1e-4, "WGSL plinth extent drift: {half_v} + {r_v}");
}

#[test]
fn hud_hover_zone_includes_widget_pill_and_12px_bridge() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let widget = RECT { left: 800, top: 200, right: 1060, bottom: 460 };
    let vis = visual_bounds_rect(widget, false);
    let pl = compute_hud_placement(widget, work, 96, false);
    assert!(is_cursor_in_hover_zone((930, 330), widget, &pl, 96, false)); // inside widget
    assert!(is_cursor_in_hover_zone((930, vis.bottom + 6), widget, &pl, 96, false)); // inside gap bridge
    assert!(is_cursor_in_hover_zone((930, pl.pill_top + 20), widget, &pl, 96, false)); // inside pill
    assert!(!is_cursor_in_hover_zone((500, 330), widget, &pl, 96, false)); // far outside
}

#[test]
fn hud_hover_zone_160px_flipped_diagonal_bridge_stays_alive() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let widget = RECT { left: 1728, top: 840, right: 1888, bottom: 1000 };
    let vis = visual_bounds_rect(widget, false);
    let pl = compute_hud_placement(widget, work, 96, false);
    assert!(pl.flipped_above && pl.pill_bottom > widget.top, "reproduces inverted HWND bridge edge case");
    // Point diagonally between disc top-left and left-overhanging half of 260px pill
    let diag_x = (pl.pill_left + vis.left) / 2;
    let diag_y = (pl.pill_bottom + vis.top) / 2;
    assert!(is_cursor_in_hover_zone((diag_x, diag_y), widget, &pl, 96, false));
}

#[test]
fn hud_vertical_layout_and_hit_test_center_when_no_progress() {
    let with_p = hud_vertical_layout(true);
    let no_p = hud_vertical_layout(false);
    assert_eq!(with_p.btn_cy, HUD_SHADOW_PAD + 28.0);
    assert_eq!(no_p.btn_cy, HUD_SHADOW_PAD + 29.0);
    assert_eq!(no_p.title_top, HUD_SHADOW_PAD + 12.0);
    assert_eq!(HUD_PILL_H, 58.0);
    let d = HudRenderData { progress: None, can_toggle: true, ..Default::default() };
    let (_, play_cx, _) = hud_btn_centers(d.pill_w);
    assert_eq!(
        hit_test_hud_button(play_cx, HUD_SHADOW_PAD + 29.0, &d),
        Some(HudButton::PlayPause)
    );
}

#[test]
fn hud_button_hit_test_respects_disabled_flags() {
    let mut d = HudRenderData {
        can_prev: false,
        can_toggle: true,
        can_next: false,
        progress: Some(0.42),
        ..Default::default()
    };
    let cy = hud_vertical_layout(d.progress.is_some()).btn_cy;
    let (prev_cx, play_cx, next_cx) = hud_btn_centers(d.pill_w);
    assert_eq!(hit_test_hud_button(prev_cx, cy, &d), None);
    assert_eq!(hit_test_hud_button(play_cx, cy, &d), Some(HudButton::PlayPause));
    assert_eq!(hit_test_hud_button(next_cx, cy, &d), None);
    d.can_prev = true;
    d.can_next = true;
    assert_eq!(hit_test_hud_button(prev_cx, cy, &d), Some(HudButton::Prev));
    assert_eq!(hit_test_hud_button(next_cx, cy, &d), Some(HudButton::Next));
}

#[test]
fn hud_button_hit_test_is_seamless_and_blank_artist_has_no_orphan_dot() {
    let d = HudRenderData {
        can_prev: true,
        can_toggle: true,
        can_next: true,
        pill_w: 220.0,
        progress: None,
        ..Default::default()
    };
    let right = HUD_SHADOW_PAD + 220.0;
    let cy = hud_vertical_layout(false).btn_cy;
    for y in [cy, cy + 15.0] {
        assert_eq!(hit_test_hud_button(right - 55.1, y, &d), Some(HudButton::Prev));
        assert_eq!(hit_test_hud_button(right - 55.0, y, &d), Some(HudButton::PlayPause));
        assert_eq!(hit_test_hud_button(right - 29.1, y, &d), Some(HudButton::PlayPause));
        assert_eq!(hit_test_hud_button(right - 29.0, y, &d), Some(HudButton::Next));
    }
    assert_eq!(hit_test_hud_button(right - 82.0, cy, &d), None);
    assert_eq!(hit_test_hud_button(right - 2.0, cy, &d), None);
    assert_eq!(hit_test_hud_button(right - 42.0, cy + 20.0, &d), None);

    let snap = SmtcSnapshot {
        has_session: true,
        app_id: "MSEdge".to_string(),
        artist: "   ".to_string(),
        title: "Demo".to_string(),
        is_playing: false,
        ..Default::default()
    };
    let hud = build_hud_data(&snap, true, false, [0.89, 0.60, 0.27], false, true);
    assert_eq!(hud.formatted_subtitle(), "Edge");
    assert!(!hud.is_playing);
    assert_eq!(hud.accent_rgb, DARK_AMBER_RGB, "default/no external cover keeps classic Braun amber");
}

#[test]
fn hud_compact_source_and_two_segment_long_artist_renders_cleanly() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    assert_eq!(compact_source_name("NetEase Music"), "NetEase");
    assert_eq!(compact_source_name("QQ Music"), "QQ");
    assert_eq!(compact_source_name("Spotify"), "Spotify");
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    let data = HudRenderData {
        title: "千里之外 (Live Extended)".to_string(),
        artist: "周杰伦 / 费玉清 feat. 极长联名艺术家".to_string(),
        source: "NetEase Music".to_string(),
        pill_w: 220.0,
        has_session: true,
        is_playing: true,
        can_toggle: true,
        can_prev: true,
        can_next: true,
        progress: Some(0.42),
        end_sec: 226.0,
        light_theme: true,
        accent_rgb: [0.89, 0.60, 0.27],
        hover_btn: None,
        ..Default::default()
    };
    assert_eq!(data.formatted_subtitle(), "周杰伦 / 费玉清 feat. 极长联名艺术家 · NetEase");
    let (w, _h, px) = renderer.render_pbgra(120, &data).expect("render_pbgra");
    assert_eq!(w, ((220.0 + HUD_SHADOW_PAD * 2.0) * 1.25f32).round() as u32);
    // Verify non-background dark ink pixels appear in the right source-badge zone of subtitle row.
    let x0 = ((HUD_SHADOW_PAD + 220.0 - 135.0) * 1.25f32).round() as u32;
    let x1 = ((HUD_SHADOW_PAD + 220.0 - 89.0) * 1.25f32).round() as u32;
    let y0 = ((HUD_SHADOW_PAD + 31.0) * 1.25f32).round() as u32;
    let y1 = ((HUD_SHADOW_PAD + 44.0) * 1.25f32).round() as u32;
    let mut ink_px = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * w + x) * 4) as usize;
            if px[idx + 2] < 200 {
                ink_px += 1;
            }
        }
    }
    assert!(ink_px >= 10, "expected visible source badge pixels at 220 DIP, got {ink_px}");
}

#[test]
fn hud_cnc_gradient_inner_highlight_wraps_upper_corners_smoothly() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    let data = HudRenderData { pill_w: 240.0, light_theme: false, ..Default::default() };
    let (w, _h, px) = renderer.render_pbgra(96, &data).expect("render_pbgra");
    let top_mid = (((HUD_SHADOW_PAD + 1.0).round() as u32) * w + (w / 2)) as usize * 4;
    let top_left_arc = (((HUD_SHADOW_PAD + 4.0).round() as u32) * w + ((HUD_SHADOW_PAD + 4.0).round() as u32)) as usize * 4;
    let bot_mid = (((HUD_SHADOW_PAD + HUD_PILL_H - 2.0).round() as u32) * w + (w / 2)) as usize * 4;
    // Upper highlight brighter than bottom interior in dark mode.
    assert!(px[top_mid] >= px[bot_mid], "expected angled CNC highlight on top edge");
    assert!(px[top_left_arc + 3] > 0, "upper-left corner must be rendered");
}

#[test]
fn friendly_source_name_handles_netease_spotify_qq_and_firefox_hash() {
    assert_eq!(friendly_source_name("cloudmusic.exe"), "NetEase Music");
    assert_eq!(friendly_source_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
    assert_eq!(friendly_source_name("Spotify.exe"), "Spotify");
    assert_eq!(friendly_source_name("308046B0AF4A39CB"), "Firefox");
    assert_eq!(friendly_source_name("QQMusic.exe"), "QQ Music");
    assert_eq!(friendly_source_name("MSEdge"), "Edge");
    assert_eq!(friendly_source_name("chrome.exe"), "Chrome");
}

#[test]
fn pick_session_auto_prefers_playing_non_ignored() {
    let sessions = vec![
        SessionSummary { app_id: "MSEdge".into(), friendly_name: "Edge".into(), is_playing: true, title: "Video".into() },
        SessionSummary { app_id: "cloudmusic.exe".into(), friendly_name: "NetEase Music".into(), is_playing: false, title: "Song A".into() },
        SessionSummary { app_id: "Spotify.exe".into(), friendly_name: "Spotify".into(), is_playing: true, title: "Song B".into() },
    ];
    let ignored = vec!["msedge".to_string()];
    assert_eq!(pick_best_session_index(&sessions, Some(1), None, &ignored), Some(2));
}

#[test]
fn pick_session_pinned_stays_offline_when_absent_never_hijacked() {
    let sessions = vec![
        SessionSummary { app_id: "MSEdge".into(), friendly_name: "Edge".into(), is_playing: true, title: "Video".into() },
    ];
    assert_eq!(pick_best_session_index(&sessions, Some(0), Some("cloudmusic.exe"), &[]), None);
}

#[test]
fn block_browsers_batch_toggle_unpins_blocked_browser_and_allows_single_unblock() {
    let mut ignored = Vec::new();
    let mut pinned = Some("MSEdge".to_string());
    assert!(toggle_block_browsers(&mut ignored, &mut pinned));
    assert!(are_all_browsers_blocked(&ignored));
    assert_eq!(pinned, None, "blocking pinned browser must auto-unpin to Auto");
    // Unblock only Edge while keeping the rest blocked
    assert!(!toggle_ignore_source(&mut ignored, &mut pinned, "msedge"));
    assert!(!are_all_browsers_blocked(&ignored));
    assert!(ignored.iter().any(|s| s.eq_ignore_ascii_case("chrome")));
}

#[test]
fn ignore_current_source_clears_matching_pin_and_pin_unblocks_ignored() {
    let mut ignored = Vec::new();
    let mut pinned = Some("cloudmusic.exe".to_string());
    assert!(toggle_ignore_source(&mut ignored, &mut pinned, "cloudmusic.exe"));
    assert_eq!(pinned, None);
    pin_source(&mut ignored, &mut pinned, "cloudmusic.exe");
    assert_eq!(pinned.as_deref(), Some("cloudmusic.exe"));
    assert!(ignored.is_empty());
}

#[test]
fn config_v010_json_upgrades_cleanly_with_v020_defaults() {
    let p = temp_widget_cfg_path("v010_upgrade");
    std::fs::write(&p, r#"{"x":10,"y":20,"size_logical":260,"finish":"holo","plinth":"none","speed_preset":"ambient","always_on_top":true,"click_through_locked":false,"adaptive_30fps":true,"ignored_sources":[]}"#).unwrap();
    let cfg = WidgetConfig::load_from(&p);
    assert!(cfg.show_hover_hud);
    assert_eq!(cfg.pinned_source, None);
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn hud_render_software_d2d_produces_valid_premultiplied_pbgra_dark_and_light() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    for light in [false, true] {
        let data = HudRenderData {
            title: "夜曲 ☾".to_string(),
            artist: "周杰伦".to_string(),
            source: "NetEase Music".to_string(),
            pill_w: HUD_PILL_W,
            has_session: true,
            is_playing: true,
            can_toggle: true,
            can_prev: true,
            can_next: true,
            progress: Some(0.42),
            end_sec: 226.0,
            light_theme: light,
            accent_rgb: [0.89, 0.60, 0.27],
            hover_btn: Some(HudButton::PlayPause),
            ..Default::default()
        };
        let (w, h, px) = renderer.render_pbgra(120, &data).expect("render_pbgra");
        assert_eq!(px.len(), (w * h * 4) as usize);
        // 4 outer corners must be fully transparent (shadow padding prevents clipping!)
        for &(cx, cy) in &[(0u32, 0u32), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(px[((cy * w + cx) * 4 + 3) as usize], 0, "corner ({cx},{cy}) not transparent");
        }
        // Pill interior must be high-opacity matte
        let mid_a = px[(((h / 2) * w + (w / 2)) * 4 + 3) as usize];
        assert!(mid_a >= 220, "expected matte pill alpha >= 220, got {mid_a}");
        let _ = HUD_PILL_H;
    }
}

#[test]
#[ignore = "local single-threaded wall-clock perf bench; run with -- --ignored --test-threads=1"]
fn hud_render_software_d2d_perf_under_80ms() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    for light in [false, true] {
        let data = HudRenderData {
            title: "夜曲 ☾".to_string(),
            artist: "周杰伦".to_string(),
            source: "NetEase Music".to_string(),
            pill_w: HUD_PILL_W,
            has_session: true,
            is_playing: true,
            can_toggle: true,
            can_prev: true,
            can_next: true,
            progress: Some(0.42),
            end_sec: 226.0,
            light_theme: light,
            accent_rgb: [0.89, 0.60, 0.27],
            hover_btn: Some(HudButton::PlayPause),
            ..Default::default()
        };
        let t0 = Instant::now();
        let _ = renderer.render_pbgra(120, &data).expect("render_pbgra");
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(ms < 80.0, "software D2D render too slow: {ms:.2} ms (limit 80 ms)");
    }
}

#[test]
fn hud_sdf_shadow_has_zero_border_alpha_and_smooth_monotonic_falloff() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    let scale = 120.0f32 / 96.0;
    let pill_bottom = ((HUD_SHADOW_PAD + HUD_PILL_H) * scale).round() as u32 + 1;
    for light in [false, true] {
        let data = HudRenderData { light_theme: light, ..Default::default() };
        let (w, h, px) = renderer.render_pbgra(120, &data).expect("render_pbgra");
        // Strictly zero alpha along all 4 outer 1px borders (no shadow clipping).
        for x in 0..w {
            assert_eq!(px[(x * 4 + 3) as usize], 0, "top edge alpha != 0 at x={x}");
            assert_eq!(px[(((h - 1) * w + x) * 4 + 3) as usize], 0, "bottom edge alpha != 0 at x={x}");
        }
        for y in 0..h {
            assert_eq!(px[((y * w) * 4 + 3) as usize], 0, "left edge alpha != 0 at y={y}");
            assert_eq!(px[((y * w + (w - 1)) * 4 + 3) as usize], 0, "right edge alpha != 0 at y={y}");
        }
        // Smooth monotonic falloff below pill bottom center (zero concentric step spikes).
        let cx = w / 2;
        let mut prev = 255u8;
        for y in pill_bottom..h {
            let a = px[((y * w + cx) * 4 + 3) as usize];
            assert!(a <= prev.saturating_add(1), "shadow spike at y={y} (light={light}): {prev} -> {a}");
            prev = a;
        }
    }
}

#[test]
fn hud_light_shadow_is_warm_tinted_directional_1030_and_valid_premultiplied() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    let data = HudRenderData { light_theme: true, ..Default::default() };
    let (w, _h, px) = renderer.render_pbgra(96, &data).expect("render_pbgra");
    let cx = w / 2;
    let top_1dip = (HUD_SHADOW_PAD - 1.5).round() as u32;
    let bot_1dip = (HUD_SHADOW_PAD + HUD_PILL_H + 1.0).round() as u32;
    let top_a = px[((top_1dip * w + cx) * 4 + 3) as usize];
    let bot_idx = ((bot_1dip * w + cx) * 4) as usize;
    let (bb, bg, br, ba) = (px[bot_idx], px[bot_idx + 1], px[bot_idx + 2], px[bot_idx + 3]);
    assert!(top_a <= 4, "light top edge halo too strong: {top_a}/255");
    assert!(ba >= 15 && ba <= 40, "light bottom shadow alpha out of expected range: {ba}/255");
    assert!(br >= bg && bg >= bb, "expected warm brown-gray tint (r>=g>=b), got rgb=({br},{bg},{bb})");
    assert!(br <= ba && bg <= ba && bb <= ba, "invalid premultiplied BGRA: rgb=({br},{bg},{bb}) a={ba}");
}

#[test]
fn media_source_menu_cmd_dispatch_updates_policy_cleanly() {
    let mut cfg = WidgetConfig::default();
    let sessions = vec![
        SessionSummary { app_id: "cloudmusic.exe".into(), friendly_name: "NetEase Music".into(), is_playing: true, title: "Song".into() },
        SessionSummary { app_id: "MSEdge".into(), friendly_name: "Edge".into(), is_playing: false, title: "Tab".into() },
    ];
    assert!(handle_media_source_cmd(CMD_SRC_BLOCK_BROWSERS, &mut cfg, "MSEdge", &sessions));
    assert!(are_all_browsers_blocked(&cfg.ignored_sources));
    assert!(handle_media_source_cmd(CMD_SRC_PIN_BASE, &mut cfg, "MSEdge", &sessions));
    assert_eq!(cfg.pinned_source.as_deref(), Some("cloudmusic.exe"));
    assert!(handle_media_source_cmd(CMD_SRC_IGNORE_CURRENT, &mut cfg, "cloudmusic.exe", &sessions));
    assert_eq!(cfg.pinned_source, None);
    assert!(handle_media_source_cmd(CMD_SRC_UNBLOCK_BASE, &mut cfg, "", &sessions));
    assert!(handle_media_source_cmd(CMD_SRC_CLEAR_BLOCKED, &mut cfg, "", &sessions));
    assert!(cfg.ignored_sources.is_empty());
    assert!(handle_media_source_cmd(CMD_SRC_AUTO, &mut cfg, "", &sessions));
    assert_eq!(cfg.pinned_source, None);
}

#[test]
fn oklab_hud_accent_preserves_amber_on_default_prism_and_grayscale() {
    assert_eq!(curate_hud_accent_rgb([0.1, 0.7, 0.9], false, false, true), DARK_AMBER_RGB);
    assert_eq!(curate_hud_accent_rgb([0.1, 0.7, 0.9], true, false, true), LIGHT_AMBER_RGB);
    assert_eq!(curate_hud_accent_rgb([0.1, 0.7, 0.9], false, true, false), DARK_AMBER_RGB);
    // Low-chroma monochrome cover falls back cleanly to Braun amber.
    assert_eq!(curate_hud_accent_rgb([0.52, 0.52, 0.53], false, true, true), DARK_AMBER_RGB);
    assert_eq!(curate_hud_accent_rgb([0.52, 0.52, 0.53], true, true, true), LIGHT_AMBER_RGB);
}

#[test]
fn oklab_hud_accent_gamut_maps_and_meets_wcag_contrast_dark_and_light() {
    let dark_bg = [0.078f32, 0.086, 0.114];
    let light_bg = [0.980f32, 0.973, 0.961];
    let samples = [
        [0.05, 0.25, 1.0],  // pure blue
        [0.0, 0.95, 0.35],  // neon green
        [1.0, 0.86, 0.12],  // bright Coldplay yellow
        [0.75, 0.06, 0.14], // deep crimson
        [0.10, 0.18, 0.45], // dark navy
    ];
    for c in samples {
        let d = curate_hud_accent_rgb(c, false, true, true);
        let l = curate_hud_accent_rgb(c, true, true, true);
        for v in d.iter().chain(l.iter()) {
            assert!(*v >= 0.0 && *v <= 1.0);
        }
        assert!(wcag_contrast_ratio(d, dark_bg) >= 4.5, "dark contrast low for {c:?}: {:?}", d);
        assert!(wcag_contrast_ratio(l, light_bg) >= 3.8, "light contrast low for {c:?}: {:?}", l);
    }
    // Bright yellow on light background must nudge out of muddy olive zone [80°, 115°].
    let y_light = curate_hud_accent_rgb([1.0, 0.86, 0.12], true, true, true);
    let lab = rgb_to_oklab(y_light[0], y_light[1], y_light[2]);
    let h_deg = lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0);
    assert!(!(80.0..=115.0).contains(&h_deg), "light yellow stayed muddy at h={h_deg:.1}°");
}

#[test]
fn hud_hit_zone_separates_title_and_asymmetric_seek_bar_cleanly() {
    let mut d = HudRenderData {
        has_session: true,
        can_seek: true,
        progress: Some(0.42),
        end_sec: 226.0,
        pill_w: 240.0,
        ..Default::default()
    };
    let pl = HUD_SHADOW_PAD;
    let pt = HUD_SHADOW_PAD;
    assert_eq!(hit_test_hud_zone(pl + 40.0, pt + 45.0, &d), HudHitZone::TitleArea);
    assert_eq!(hit_test_hud_zone(pl + 40.0, pt + 47.5, &d), HudHitZone::ProgressBar);
    assert_eq!(hit_test_hud_zone(pl + 40.0, pt + 56.0, &d), HudHitZone::ProgressBar);
    assert!((seek_pct_from_x(pl + 14.0, 240.0) - 0.0).abs() < 1e-4);
    assert!((seek_pct_from_x(pl + 226.0, 240.0) - 1.0).abs() < 1e-4);
    d.can_seek = false;
    assert_eq!(hit_test_hud_zone(pl + 40.0, pt + 49.0, &d), HudHitZone::None);
}

#[test]
fn hud_seek_state_throttles_1000hz_drag_and_locks_rubberband() {
    let mut st = HudSeekState::default();
    let t0 = Instant::now();
    assert!(st.should_repaint_drag(t0, 100));
    assert!(!st.should_repaint_drag(t0 + Duration::from_millis(1), 102), "1000Hz event must throttle");
    assert!(!st.should_repaint_drag(t0 + Duration::from_millis(20), 100), "same X must skip");
    assert!(st.should_repaint_drag(t0 + Duration::from_millis(20), 101));

    st.arm_lock(0.75, t0, 5000);
    assert!((st.resolve_incoming_progress(t0 + Duration::from_millis(200), 0.12, 4900) - 0.75).abs() < 1e-4);
    // Newer timeline timestamp unlocks immediately.
    assert!((st.resolve_incoming_progress(t0 + Duration::from_millis(200), 0.74, 5100) - 0.74).abs() < 1e-4);
}

#[test]
fn hud_timecode_formatting_handles_mmss_and_hours() {
    assert_eq!(format_timecode(102.0, 226.0), "01:42 / 03:46");
    assert_eq!(format_timecode(3725.0, 4200.0), "1:02:05 / 1:10:00");
}

#[test]
fn media_source_process_names_and_safe_uwp_aumid_validation() {
    assert_eq!(process_names_for_app_id("cloudmusic.exe"), vec!["cloudmusic.exe"]);
    assert_eq!(process_names_for_app_id("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), vec!["spotify.exe"]);
    assert_eq!(process_names_for_app_id("308046B0AF4A39CB"), vec!["firefox.exe"]);
    assert!(is_browser_source("MSEdge"));
    assert!(is_browser_source("308046B0AF4A39CB"));
    assert!(!is_browser_source("cloudmusic.exe"));
    assert!(is_safe_uwp_aumid("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
    assert!(!is_safe_uwp_aumid("Bad!App; calc.exe"));
    assert!(!is_safe_uwp_aumid("cloudmusic.exe"));
}

#[test]
fn display_reclamp_recovers_only_offscreen_windows() {
    let primary = (0, 0, 2560, 1380);
    let secondary = (2560, 0, 4480, 1080);
    // On secondary monitor while still connected -> no move needed.
    assert_eq!(
        crate::config::resolve_reclamped_pos_in_areas(2900, 300, 325, 325, &[primary, secondary], primary),
        None
    );
    // Secondary monitor unplugged -> docks cleanly to primary bottom-right with 32px margin.
    assert_eq!(
        crate::config::resolve_reclamped_pos_in_areas(2900, 300, 325, 325, &[primary], primary),
        Some((2560 - 325 - 32, 1380 - 325 - 32))
    );
    // Already visible on primary -> no move.
    assert_eq!(
        crate::config::resolve_reclamped_pos_in_areas(400, 200, 325, 325, &[primary], primary),
        None
    );
}

#[test]
fn drag_reanchor_preserves_normalized_proportion_across_dpi_changes() {
    let mut d = crate::drag::DragState::default();
    let t0 = Instant::now();
    // Window at (1000, 200), size 325x325 (125% DPI), grabbed at 75% width / 25% height.
    let start_cursor = (1000 + (0.75 * 325.0f32).round() as i32, 200 + (0.25 * 325.0f32).round() as i32);
    d.on_left_down_at(start_cursor, (1000, 200), t0);
    // Dragged onto a 100% monitor (260x260) while cursor sits at (2600, 400).
    let cur = (2600, 400);
    let (nx, ny) = d.reanchor_for_resize(325, 260, cur).expect("reanchor");
    let fx = (cur.0 - nx) as f32 / 260.0;
    let fy = (cur.1 - ny) as f32 / 260.0;
    assert!((fx - 0.75).abs() < 0.01, "expected fx~0.75, got {fx:.3}");
    assert!((fy - 0.25).abs() < 0.01, "expected fy~0.25, got {fy:.3}");

    // Dragged back onto 150% monitor (390x390).
    let cur2 = (2500, 450);
    let (nx2, ny2) = d.reanchor_for_resize(260, 390, cur2).expect("reanchor back");
    let fx2 = (cur2.0 - nx2) as f32 / 390.0;
    let fy2 = (cur2.1 - ny2) as f32 / 390.0;
    assert!((fx2 - 0.75).abs() < 0.01, "expected fx2~0.75, got {fx2:.3}");
    assert!((fy2 - 0.25).abs() < 0.01, "expected fy2~0.25, got {fy2:.3}");
}

#[test]
fn adaptive_tray_icon_is_straight_bgra_contrasted_and_centered() {
    for sz in [16u32, 20, 24, 32] {
        let dark_tb = crate::tray_icon::render_tray_icon_straight_bgra(sz, false);
        let light_tb = crate::tray_icon::render_tray_icon_straight_bgra(sz, true);
        assert_eq!(dark_tb.len(), (sz * sz * 4) as usize);
        assert_eq!(light_tb.len(), (sz * sz * 4) as usize);
        // Corners must be fully transparent.
        assert_eq!(dark_tb[3], 0);
        assert_eq!(light_tb[3], 0);
        // Straight (non-premultiplied) alpha invariant: bright AA rim pixels must retain high RGB > alpha.
        let mut saw_straight = false;
        for px in dark_tb.chunks_exact(4) {
            let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
            if a > 8 && a < 200 && (r > a || g > a || b > a) {
                saw_straight = true;
                break;
            }
        }
        assert!(saw_straight, "size {sz} appears premultiplied instead of straight BGRA");
    }
    // At 20x20, outer rim on dark taskbar must be significantly brighter than on light taskbar.
    let d20 = crate::tray_icon::render_tray_icon_straight_bgra(20, false);
    let l20 = crate::tray_icon::render_tray_icon_straight_bgra(20, true);
    let rim_idx = (1 * 20 + 10) * 4;
    let d_luma = (d20[rim_idx] as u32 + d20[rim_idx + 1] as u32 + d20[rim_idx + 2] as u32) / 3;
    let l_luma = (l20[rim_idx] as u32 + l20[rim_idx + 1] as u32 + l20[rim_idx + 2] as u32) / 3;
    assert!(d_luma > l_luma + 60, "expected bright rim on dark taskbar ({d_luma}) vs light ({l_luma})");
    // Centered 2x2 spindle dot at (9..=10, 9..=10) must be bright & symmetric.
    for &(px, py) in &[(9usize, 9usize), (10, 9), (9, 10), (10, 10)] {
        let i = (py * 20 + px) * 4;
        assert_eq!(d20[i + 3], 255);
        assert!(d20[i + 2] >= 220 && d20[i + 1] >= 220 && d20[i] >= 220, "spindle ({px},{py}) not bright silver");
    }
}

#[test]
fn power_suspend_gates_animation_even_while_playing() {
    use crate::app_commands::{compute_widget_visible, should_animate};
    // Pure visibility matrix (all 8 combinations).
    assert!(compute_widget_visible(false, false, false));
    for (uh, fs, sus) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, true, false),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        assert!(!compute_widget_visible(uh, fs, sus));
    }
    // Active playback/transitions animate normally when visible.
    assert!(should_animate(true, true, true, true, false, false));
    assert!(should_animate(true, false, false, true, false, false));
    assert!(should_animate(true, false, true, false, false, false));
    assert!(should_animate(true, false, true, true, true, false));
    assert!(should_animate(true, false, true, true, false, true)); // paused track-switch crossfade
    assert!(!should_animate(true, false, true, true, false, false));
    // Hidden/fullscreen/suspended MUST return false even if playing, unsettled, sloshing, or crossfading.
    assert!(!should_animate(false, true, false, false, true, true));
}

#[test]
fn hotkey_parser_enforces_modifiers_norepeat_and_bounds() {
    use crate::hotkey::{parse_hotkey, MOD_ALT_U32, MOD_CONTROL_U32, MOD_NOREPEAT_U32, MOD_SHIFT_U32, MOD_WIN_U32};
    let h1 = parse_hotkey("Ctrl+Alt+Shift+V").unwrap();
    assert_eq!(h1.vk, b'V' as u32);
    assert_eq!(h1.modifiers, MOD_CONTROL_U32 | MOD_ALT_U32 | MOD_SHIFT_U32 | MOD_NOREPEAT_U32);

    let h2 = parse_hotkey("alt + f12").unwrap();
    assert_eq!(h2.vk, 0x7B);
    assert_eq!(h2.modifiers, MOD_ALT_U32 | MOD_NOREPEAT_U32);

    let h3 = parse_hotkey("Win+Shift+0").unwrap();
    assert_eq!(h3.vk, b'0' as u32);
    assert_eq!(h3.modifiers, MOD_WIN_U32 | MOD_SHIFT_U32 | MOD_NOREPEAT_U32);

    // Reject bare keys (no modifiers), duplicates, empty strings, and unsupported keys.
    assert!(parse_hotkey("V").is_err());
    assert!(parse_hotkey("F1").is_err());
    assert!(parse_hotkey("").is_err());
    assert!(parse_hotkey("Ctrl+Ctrl+V").is_err());
    assert!(parse_hotkey("Ctrl+A+B").is_err());
    assert!(parse_hotkey("Ctrl+Space").is_err());
    assert!(parse_hotkey("Ctrl+").is_err());
}

#[test]
fn fullscreen_state_unions_appbar_and_quns_and_clears_stale() {
    use crate::fullscreen_guard::compute_fullscreen_state;
    // Chrome/Edge F11 video: ABN_FULLSCREENAPP(TRUE) even if QUNS stays false.
    assert_eq!(compute_fullscreen_state(true, false, false, false), (true, true));
    // Foreground change while F11 video still covers monitor retains appbar_fs.
    assert_eq!(compute_fullscreen_state(true, false, true, true), (true, true));
    // Alt-Tab to normal window after missing ABN_FULLSCREENAPP(FALSE) clears stale appbar_fs.
    assert_eq!(compute_fullscreen_state(true, false, false, true), (false, false));
    // QUNS alone suppresses widget.
    assert_eq!(compute_fullscreen_state(false, true, false, true), (false, true));
    // Clicking into a borderless monitor-covering window (excluding shell/own/maximized) re-hides.
    assert_eq!(compute_fullscreen_state(false, false, true, true), (true, true));
}

#[test]
fn space_gray_plinth_and_v040_config_defaults() {
    let json_old = r#"{ "finish": "holo", "plinth": "aluminum", "speed_preset": "ambient" }"#;
    let cfg: WidgetConfig = serde_json::from_str(json_old).unwrap();
    assert!(cfg.auto_hide_fullscreen);
    assert_eq!(cfg.toggle_hotkey, None);

    let json_sg = r#"{ "plinth": "space_gray", "auto_hide_fullscreen": false, "toggle_hotkey": "Ctrl+Alt+Shift+V" }"#;
    let cfg_sg: WidgetConfig = serde_json::from_str(json_sg).unwrap();
    assert_eq!(cfg_sg.plinth, PlinthKind::SpaceGray);
    assert_eq!(cfg_sg.plinth.plinth_id(), 4);
    assert!(cfg_sg.plinth.has_plinth());
    assert_eq!(cfg_sg.plinth.scene_scale(), 0.84);
    assert!(!cfg_sg.auto_hide_fullscreen);
    assert_eq!(cfg_sg.toggle_hotkey.as_deref(), Some("Ctrl+Alt+Shift+V"));
    let ser = serde_json::to_string(&cfg_sg).unwrap();
    assert!(ser.contains(r#""plinth":"space_gray""#));
    assert!(!ser.contains("user_hidden"));
}

#[test]
fn oklab_lerp_preserves_mid_saturation_and_gamut_bounds() {
    use crate::palette::{lerp_oklab_srgb, VinylPalette};
    let blue = [0.10, 0.35, 0.88];
    let amber = [0.92, 0.56, 0.18];
    assert_eq!(lerp_oklab_srgb(blue, amber, 0.0), blue);
    assert_eq!(lerp_oklab_srgb(blue, amber, 1.0), amber);
    let mid = lerp_oklab_srgb(blue, amber, 0.5);
    for c in mid {
        assert!((0.0..=1.0).contains(&c), "out of sRGB bounds: {c}");
    }
    let mid_lab = rgb_to_oklab(mid[0], mid[1], mid[2]);
    let mid_chroma = mid_lab[1].hypot(mid_lab[2]);
    assert!(mid_chroma > 0.04, "OKLab midpoint should stay vibrant, got C={mid_chroma:.4}");

    let p0 = VinylPalette { base_tint: blue, swirl_accent: blue, rim_highlight: [0.8, 0.85, 0.95] };
    let p1 = VinylPalette { base_tint: amber, swirl_accent: amber, rim_highlight: [0.98, 0.90, 0.78] };
    assert_eq!(VinylPalette::lerp_oklab(p0, p1, 0.0), p0);
    assert_eq!(VinylPalette::lerp_oklab(p0, p1, 1.0), p1);
}

// Serialize headless DX12 WARP tests to avoid concurrent `d3d10warp.dll` access violations on CI runners.
static HEADLESS_GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn crossfade_lazy_alloc_and_settlement_headless() {
    let _gpu_guard = HEADLESS_GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use crate::renderer::VinylRenderer;
    let cover_a = vec![40u8; 64 * 64 * 4];
    let mut cover_b = vec![20u8; 64 * 64 * 4];
    for px in cover_b.chunks_exact_mut(4) {
        px[0] = 210;
        px[1] = 110;
        px[2] = 45;
        px[3] = 255;
    }
    let pal_a = VinylRenderer::default_palette_for_cover(&cover_a, 64);
    let pal_b = VinylRenderer::default_palette_for_cover(&cover_b, 64);
    let mut r = VinylRenderer::new_headless(FinishKind::Holo, 64, &cover_a, pal_a);
    assert!(!r.crossfade_allocated(), "prev_albedo must be lazy before first cover switch");
    assert!(!r.is_crossfading());

    r.set_cover_and_palette(64, &cover_b, pal_b);
    assert!(r.crossfade_allocated());
    assert!(r.is_crossfading());

    r.step_crossfade(0.15);
    assert!(r.is_crossfading());
    r.step_crossfade(0.25);
    assert!(!r.is_crossfading(), "crossfade must settle cleanly after 350ms");
}

#[test]
fn crossfade_midframe_t05_linear_blend_no_gray_mud() {
    let _gpu_guard = HEADLESS_GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use crate::renderer::{VinylRenderer, BAKE_SIZE};
    let make_cover = |r: u8, g: u8, b: u8| -> Vec<u8> {
        let mut out = vec![0u8; 64 * 64 * 4];
        for (i, px) in out.chunks_exact_mut(4).enumerate() {
            let x = (i % 64) as i32;
            let y = (i / 64) as i32;
            let stripe = if (x - 32).abs() < 4 && (y - 32).abs() < 16 { 30i32 } else { 0 };
            px[0] = (r as i32 + stripe).clamp(0, 255) as u8;
            px[1] = (g as i32 + stripe).clamp(0, 255) as u8;
            px[2] = (b as i32 + stripe).clamp(0, 255) as u8;
            px[3] = 255;
        }
        out
    };
    let cobalt = make_cover(24, 72, 210);
    let crimson = make_cover(220, 68, 32);
    let pal_a = VinylRenderer::default_palette_for_cover(&cobalt, 64);
    let pal_b = VinylRenderer::default_palette_for_cover(&crimson, 64);
    let mut r = VinylRenderer::new_headless(FinishKind::Pearl, 64, &cobalt, pal_a);
    let dump_dir = std::env::var_os("VINYL_DUMP_CROSSFADE_DIR").map(std::path::PathBuf::from);
    let tmp_dir = dump_dir.unwrap_or_else(|| std::env::temp_dir().join("vinyl_cf_test"));
    let _ = std::fs::create_dir_all(&tmp_dir);

    let p00 = tmp_dir.join("v040b_crossfade_t00.png");
    let p05 = tmp_dir.join("v040b_crossfade_t05.png");
    let p10 = tmp_dir.join("v040b_crossfade_t10.png");
    r.render_audit_png(FinishKind::Pearl, PlinthKind::None, 0.25, -0.10, 0.0, &p00);

    r.set_cover_and_palette(64, &crimson, pal_b);
    r.step_crossfade(0.175); // exact t = 0.50 (smoothstep(0.5) = 0.5)
    assert!(r.is_crossfading());
    r.render_audit_png(FinishKind::Pearl, PlinthKind::None, 0.25, -0.10, 0.0, &p05);

    r.step_crossfade(0.25); // settled t = 1.0
    assert!(!r.is_crossfading());
    r.render_audit_png(FinishKind::Pearl, PlinthKind::None, 0.25, -0.10, 0.0, &p10);

    let sample_avg = |path: &std::path::Path, x0: u32, y0: u32, x1: u32, y1: u32| -> [f32; 3] {
        let img = image::open(path).unwrap().to_rgba8();
        let mut s = [0f32; 3];
        let mut n = 0f32;
        for y in y0..y1 {
            for x in x0..x1 {
                let px = img.get_pixel(x, y);
                s[0] += px[0] as f32;
                s[1] += px[1] as f32;
                s[2] += px[2] as f32;
                n += 1.0;
            }
        }
        [s[0] / n, s[1] / n, s[2] / n]
    };
    let cx = BAKE_SIZE / 2;
    let cy = BAKE_SIZE / 2;
    // Center-label sample (offset from spindle)
    let lbl0 = sample_avg(&p00, cx - 44, cy - 16, cx - 22, cy + 16);
    let lbl5 = sample_avg(&p05, cx - 44, cy - 16, cx - 22, cy + 16);
    let lbl1 = sample_avg(&p10, cx - 44, cy - 16, cx - 22, cy + 16);
    assert!(lbl0[2] > lbl0[0] + 80.0, "t=0 label must be cobalt blue: {lbl0:?}");
    assert!(lbl1[0] > lbl1[2] + 80.0, "t=1 label must be warm crimson: {lbl1:?}");
    assert!(lbl5[0] > lbl0[0] + 45.0 && lbl5[0] < lbl1[0] - 45.0, "t=0.5 label R not between endpoints: {lbl5:?}");
    assert!(lbl5[2] > lbl1[2] + 45.0 && lbl5[2] < lbl0[2] - 45.0, "t=0.5 label B not between endpoints: {lbl5:?}");
    // Linear-light blend stays brighter than naive sRGB avg (no dark gray collapse).
    let naive_luma = 0.5 * ((lbl0[0] + lbl0[1] + lbl0[2]) / 3.0 + (lbl1[0] + lbl1[1] + lbl1[2]) / 3.0);
    let mid_luma = (lbl5[0] + lbl5[1] + lbl5[2]) / 3.0;
    assert!(mid_luma >= naive_luma - 4.0, "t=0.5 label collapsed dark: mid={mid_luma:.1} naive={naive_luma:.1}");
    // Outer Pearl groove band sample must sit cleanly between endpoints across all changed channels.
    let grv0 = sample_avg(&p00, cx - 140, cy + 70, cx - 110, cy + 100);
    let grv5 = sample_avg(&p05, cx - 140, cy + 70, cx - 110, cy + 100);
    let grv1 = sample_avg(&p10, cx - 140, cy + 70, cx - 110, cy + 100);
    let dist_01: f32 = (0..3).map(|i| (grv1[i] - grv0[i]).abs()).sum();
    assert!(dist_01 > 30.0, "expected distinct Pearl palettes: {grv0:?} vs {grv1:?}");
    for i in 0..3 {
        let lo = grv0[i].min(grv1[i]) - 1.5;
        let hi = grv0[i].max(grv1[i]) + 1.5;
        assert!(grv5[i] >= lo && grv5[i] <= hi, "t=0.5 groove ch{i} outside endpoints: {grv0:?} -> {grv5:?} -> {grv1:?}");
    }
    if std::env::var_os("VINYL_DUMP_CROSSFADE_DIR").is_none() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}

#[test]
fn sleeve_extract_lift_float_layer_swap_invariant() {
    use crate::sleeve::{SleevePhase, SleeveState, SwapAction, LAYER_SWAP_MIN_DX_DIP};
    let mut s = SleeveState::default();
    assert_eq!(s.phase, SleevePhase::Paused);
    assert!(!s.disc_on_top);

    let step_all = |st: &mut SleeveState| {
        let mut saw_cf = false;
        let mut saw_commit = false;
        for _ in 0..400 {
            if !st.is_animating() { break; }
            let prev_top = st.disc_on_top;
            let act = st.step(0.004);
            if st.disc_on_top != prev_top {
                assert!(st.dx_dip.abs() >= LAYER_SWAP_MIN_DX_DIP, "swap violated |dx|>=214: {}", st.dx_dip);
            }
            if matches!(act, SwapAction::StartSleeveCrossfade | SwapAction::Both) { saw_cf = true; }
            if matches!(act, SwapAction::CommitDiscCover | SwapAction::Both) { saw_commit = true; }
        }
        (saw_cf, saw_commit)
    };

    // Pause -> Play (820ms)
    s.set_playing(true);
    step_all(&mut s);
    assert_eq!(s.phase, SleevePhase::Floating);
    assert!(s.disc_on_top);
    assert!(s.dx_dip.abs() < 1e-3);

    // Play -> Pause (580ms)
    s.set_playing(false);
    step_all(&mut s);
    assert_eq!(s.phase, SleevePhase::Paused);
    assert!(!s.disc_on_top);

    // Mid-flight reversal during Extracting (never flips layer below 214 DIP!)
    s.set_playing(true);
    for _ in 0..25 { s.step(0.004); }
    assert!(!s.disc_on_top);
    let mid_dx = s.dx_dip;
    assert!(mid_dx > 30.0);
    s.set_playing(false);
    assert!((s.dx_dip - mid_dx).abs() < 1e-3);
    step_all(&mut s);
    assert_eq!(s.phase, SleevePhase::Paused);

    // Mid-flight reversal during FloatingIn (withdraws cleanly before dropping behind!)
    s.set_playing(true);
    for _ in 0..120 { s.step(0.004); }
    assert!(s.disc_on_top);
    s.set_playing(false);
    step_all(&mut s);
    assert_eq!(s.phase, SleevePhase::Paused);
    assert!(!s.disc_on_top);

    // Full 960ms Swap ceremony fires sleeve crossfade at ~360ms & disc commit at ~440ms
    s.snap(true);
    let t0 = Instant::now();
    assert!(!s.notify_track_change("Song A", "Artist", t0)); // seeds initial track key
    assert!(s.notify_track_change("Song B", "Artist", t0 + Duration::from_secs(2)));
    let (saw_cf, saw_commit) = step_all(&mut s);
    assert!(saw_cf && saw_commit, "expected both sleeve cf & hidden disc commit during 960ms swap");
    assert_eq!(s.phase, SleevePhase::Floating);
}

#[test]
fn sleeve_track_swap_debounce_and_dedup() {
    use crate::sleeve::SleeveState;
    let mut s = SleeveState::default();
    s.snap(true);
    let t0 = Instant::now();
    assert!(!s.notify_track_change("Track 1", "A", t0));
    // Same (title, artist) — delayed SMTC artwork update must NEVER trigger swap!
    assert!(!s.notify_track_change("Track 1", "A", t0 + Duration::from_secs(5)));
    // Genuine new track triggers 960ms swap
    assert!(s.notify_track_change("Track 2", "A", t0 + Duration::from_secs(5)));
    // Rapid skip < 500ms OR while still Swapping -> blocked (zero infinite juggling!)
    assert!(!s.notify_track_change("Track 3", "A", t0 + Duration::from_millis(5300)));
    assert!(!s.notify_track_change("Track 4", "A", t0 + Duration::from_millis(5700)));
}

#[test]
fn sleeve_flip_persistence_no_drift_and_sleeve_rect_clamping() {
    use crate::config::{resolve_reclamped_pos_in_areas, SleeveDirection};
    use crate::sleeve::{
        canonical_unflipped_x, resolve_sleeve_flipped, sleeve_left_offset_px, window_physical_dims,
    };
    let (w, h) = window_physical_dims(260, 96, true);
    assert_eq!(h, 260);
    assert_eq!(w, 500);
    let off_r = sleeve_left_offset_px(w as i32, h as i32, false);
    let off_l = sleeve_left_offset_px(w as i32, h as i32, true);
    assert_eq!(off_r, 20);
    assert_eq!(off_l, 260);
    assert_eq!(off_l - off_r, 240);

    // Exiting while flipped on right edge persists canonical unflipped X (zero -240 DIP restart drift!).
    let sleeve_screen_x = 1660;
    let flipped_win_x = sleeve_screen_x - off_l; // 1400
    let canon_x = canonical_unflipped_x(flipped_win_x, w as i32, h as i32, true);
    assert_eq!(canon_x + off_r, sleeve_screen_x);

    // Narrow vertical screen: always picks the side with MORE room (prevents flip-flop loops).
    assert!(resolve_sleeve_flipped(SleeveDirection::Auto, 160, 220, 0, 480, 1.0));
    assert!(!resolve_sleeve_flipped(SleeveDirection::Auto, 100, 220, 0, 480, 1.0));
    // Negative X secondary monitor [-1920, 0]
    assert!(!resolve_sleeve_flipped(SleeveDirection::Auto, -1500, 220, -1920, 0, 1.0));
    assert!(resolve_sleeve_flipped(SleeveDirection::Auto, -260, 220, -1920, 0, 1.0));
    assert!(!resolve_sleeve_flipped(SleeveDirection::Right, -260, 220, -1920, 0, 1.0));
    assert!(resolve_sleeve_flipped(SleeveDirection::Left, -1500, 220, -1920, 0, 1.0));

    // sleeve_rect center remains inside primary [0..1920] even when right 260 DIP runway extends past!
    let primary = (0, 0, 1920, 1080);
    assert_eq!(resolve_reclamped_pos_in_areas(1680, 200, 220, 220, &[primary], primary), None);
}

#[test]
fn sleeve_hud_anchors_stationary_square_220_dip_normal_and_flipped() {
    use crate::hud_layout::{
        compute_hud_placement_for_mode, is_cursor_in_hover_zone_for_mode,
        visual_bounds_rect_for_mode, VisualLayoutMode,
    };
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let widget = RECT { left: 400, top: 200, right: 900, bottom: 460 };
    let vis_r = visual_bounds_rect_for_mode(widget, VisualLayoutMode::Sleeve { flipped: false });
    let pl_r = compute_hud_placement_for_mode(widget, work, 96, VisualLayoutMode::Sleeve { flipped: false });
    assert_eq!(pl_r.pill_w_dip, 220);
    assert_eq!(vis_r.left, 420);
    assert_eq!(vis_r.right, 640);
    assert!((pl_r.pill_left + pl_r.pill_right) / 2 - (vis_r.left + vis_r.right) / 2 <= 1);
    assert_eq!(pl_r.pill_top - vis_r.bottom, 11);
    assert!(is_cursor_in_hover_zone_for_mode((vis_r.left + 40, vis_r.bottom + 5), widget, &pl_r, 96, VisualLayoutMode::Sleeve { flipped: false }));

    let fwidget = RECT { left: 1400, top: 200, right: 1900, bottom: 460 };
    let vis_l = visual_bounds_rect_for_mode(fwidget, VisualLayoutMode::Sleeve { flipped: true });
    let pl_l = compute_hud_placement_for_mode(fwidget, work, 96, VisualLayoutMode::Sleeve { flipped: true });
    assert_eq!(pl_l.pill_w_dip, 220);
    assert_eq!(vis_l.left, 1660);
    assert_eq!(vis_l.right, 1880);
    assert!((pl_l.pill_left + pl_l.pill_right) / 2 - (vis_l.left + vis_l.right) / 2 <= 1);
}

#[test]
fn sleeve_hit_test_covers_square_body_and_excludes_empty_runway() {
    use crate::sleeve::{hit_test_sleeve, SleeveState, SLEEVE_ASPECT};
    let mut s = SleeveState::default();
    s.snap(false);
    // Inside right-extract sleeve (world x = -0.923 -> ndc = -0.48)
    assert!(hit_test_sleeve(-0.48, 0.0, s.disc_cx(), false));
    // Empty right runway (world x = +1.15 -> ndc = +0.60) MUST NOT hit when paused or floating!
    assert!(!hit_test_sleeve(0.60, 0.0, s.disc_cx(), false));
    s.snap(true);
    assert!(!hit_test_sleeve(0.60, 0.0, s.disc_cx(), false));
    // At apex (+222 DIP), protruding vinyl IS hit.
    s.set_cli_pose("apex");
    assert!(hit_test_sleeve(s.disc_cx() / SLEEVE_ASPECT, 0.0, s.disc_cx(), false));
}

#[test]
fn hud_paused_dot_zero_x_shift_and_legible_progress_bar() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    let mk = |playing: bool| HudRenderData {
        title: "夜曲 ☾".to_string(),
        artist: "周杰伦".to_string(),
        source: "NetEase Music".to_string(),
        pill_w: 220.0,
        has_session: true,
        is_playing: playing,
        is_sleeve: true,
        can_toggle: true,
        can_prev: true,
        can_next: true,
        progress: Some(0.45),
        end_sec: 226.0,
        light_theme: false,
        accent_rgb: [0.89, 0.60, 0.27],
        ..Default::default()
    };
    let (w, _h, px_play) = renderer.render_pbgra(96, &mk(true)).expect("play");
    let (_w2, _h2, px_pause) = renderer.render_pbgra(96, &mk(false)).expect("pause");
    let first_bright_x = |px: &[u8], y0: u32, y1: u32, x0: u32, x1: u32| -> u32 {
        for x in x0..x1 {
            for y in y0..y1 {
                let i = ((y * w + x) * 4) as usize;
                if px[i] > 60 || px[i + 1] > 60 || px[i + 2] > 60 { return x; }
            }
        }
        0
    };
    // Subtitle dot stays at the EXACT same X when paused vs playing (zero 9 DIP jump!).
    let x_play = first_bright_x(&px_play, (HUD_SHADOW_PAD + 33.0) as u32, (HUD_SHADOW_PAD + 42.0) as u32, (HUD_SHADOW_PAD + 10.0) as u32, (HUD_SHADOW_PAD + 32.0) as u32);
    let x_pause = first_bright_x(&px_pause, (HUD_SHADOW_PAD + 33.0) as u32, (HUD_SHADOW_PAD + 42.0) as u32, (HUD_SHADOW_PAD + 10.0) as u32, (HUD_SHADOW_PAD + 32.0) as u32);
    assert_eq!(x_play, x_pause, "paused dot shifted! play_x={x_play} pause_x={x_pause}");
    // Paused progress bar filled segment (x=50) must be strictly brighter than unfilled track (x=180).
    let py_bar = (HUD_SHADOW_PAD + HUD_PILL_H - 5.5).round() as u32;
    let i_fill = ((py_bar * w + (HUD_SHADOW_PAD as u32 + 50)) * 4) as usize;
    let i_empty = ((py_bar * w + (HUD_SHADOW_PAD as u32 + 180)) * 4) as usize;
    assert!(px_pause[i_fill + 2] > px_pause[i_empty + 2], "paused progress bar invisible vs track bg");
}

#[test]
fn fullscreen_guard_click_back_into_borderless_game_rehides() {
    use crate::fullscreen_guard::compute_fullscreen_state;
    // Monitor 1 borderless game clicked back (from_fg_event=true, fg_covers_monitor=true) re-hides
    // even when Explorer does not resend ABN_FULLSCREENAPP(TRUE) and QUNS is still false.
    assert_eq!(compute_fullscreen_state(false, false, true, true), (true, true));
    // Alt-Tab back to normal desktop window clears suppression cleanly.
    assert_eq!(compute_fullscreen_state(true, false, false, true), (false, false));
}

#[test]
fn sleeve_cross_resolution_135_to_512_crossfade_headless() {
    let _gpu_guard = HEADLESS_GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use crate::renderer::VinylRenderer;
    use crate::sleeve::SleeveState;
    let make_cov = |sz: u32, r: u8, g: u8, b: u8| -> Vec<u8> {
        let mut out = vec![0u8; (sz * sz * 4) as usize];
        for (i, px) in out.chunks_exact_mut(4).enumerate() {
            let x = (i as u32) % sz;
            let y = (i as u32) / sz;
            let ring = if ((x as i32 - sz as i32 / 2).abs() < (sz as i32 / 8))
                && ((y as i32 - sz as i32 / 2).abs() < (sz as i32 / 8))
            { 40i32 } else { 0 };
            px[0] = (r as i32 + ring).clamp(0, 255) as u8;
            px[1] = (g as i32 + ring).clamp(0, 255) as u8;
            px[2] = (b as i32 + ring).clamp(0, 255) as u8;
            px[3] = 255;
        }
        out
    };
    let cov135 = make_cov(135, 32, 82, 200);
    let cov512 = make_cov(512, 210, 88, 36);
    let pal_a = VinylRenderer::default_palette_for_cover(&cov135, 135);
    let pal_b = VinylRenderer::default_palette_for_cover(&cov512, 512);
    let mut r = VinylRenderer::new_headless(FinishKind::Pearl, 135, &cov135, pal_a);
    let mut st = SleeveState::default();
    st.set_cli_pose("floating");
    r.set_sleeve_state(st.render_state(false));

    let tmp_dir = std::env::temp_dir().join("vinyl_sleeve_cf_test");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let p05 = tmp_dir.join("v050_glass_cf_t05.png");

    // Cross-resolution switch: 135x135 -> 512x512 (zero panic, smooth mid-frame dissolve).
    r.set_cover_and_palette(512, &cov512, pal_b);
    r.step_crossfade(0.175);
    assert!(r.is_crossfading());
    let (c_ok, e_ok, m_ok, bmax) = r.render_audit_png(FinishKind::Pearl, PlinthKind::Sleeve, 0.25, 0.0, 0.0, &p05);
    assert!(c_ok && e_ok && m_ok && bmax == 0, "sleeve cf borders invalid: bmax={bmax}");
    r.step_crossfade(0.25);
    assert!(!r.is_crossfading());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn hd_cover_url_allowlist_blocks_http_port_userinfo_and_suffix_spoof() {
    use crate::cover_hd::parse_allowed_https_url;
    assert_eq!(
        parse_allowed_https_url("https://itunes.apple.com/search?term=test"),
        Some(("itunes.apple.com".to_string(), "/search?term=test".to_string()))
    );
    assert_eq!(
        parse_allowed_https_url("https://is1-ssl.mzstatic.com:443/image/thumb/a/600x600bb.jpg"),
        Some(("is1-ssl.mzstatic.com".to_string(), "/image/thumb/a/600x600bb.jpg".to_string()))
    );
    // Reject HTTP, non-443 ports, userinfo, suffix spoofing, bare mzstatic.com, IP literals, dot-dot
    for bad in [
        "http://itunes.apple.com/search?term=a",
        "https://itunes.apple.com:8443/search?term=a",
        "https://user:pass@itunes.apple.com/search",
        "https://mzstatic.com.evil.com/img.jpg",
        "https://evilmzstatic.com/img.jpg",
        "https://mzstatic.com/img.jpg",
        "https://127.0.0.1/img.jpg",
        "https://is1..mzstatic.com/img.jpg",
        "https://itunes.apple.com@evil.com/x",
    ] {
        assert_eq!(parse_allowed_https_url(bad), None, "expected reject for {bad}");
    }
}

#[test]
fn hd_cover_script_country_routing_and_query_sanitizer() {
    use crate::cover_hd::{clean_query_title, primary_artist, route_itunes_country};
    assert_eq!(route_itunes_country("夜曲", "周杰伦", "十一月的萧邦"), "TW");
    assert_eq!(route_itunes_country("Lemon", "米津玄師", "BOOTLEG"), "TW");
    assert_eq!(route_itunes_country("夜に駆ける", "YOASOBI", ""), "JP");
    assert_eq!(route_itunes_country("아이유", "IU", ""), "US");
    assert_eq!(route_itunes_country("Get Lucky", "Daft Punk", "RAM"), "US");

    assert_eq!(clean_query_title("夜曲 (Live)"), "夜曲");
    assert_eq!(clean_query_title("晴天（伴奏） [电影插曲]"), "晴天");
    assert_eq!(clean_query_title("Midnight City feat. Someone"), "Midnight City");
    assert_eq!(clean_query_title("(OnlyParens)"), "(OnlyParens)");

    assert_eq!(primary_artist("周杰伦 / 费玉清"), "周杰伦");
    assert_eq!(primary_artist("Daft Punk, Pharrell Williams"), "Daft Punk");
    assert_eq!(primary_artist("Aimer feat. One"), "Aimer");
}

#[test]
fn hd_cover_aspect_and_size_filter_blocks_16x9_videos_and_hd_sources() {
    use crate::cover_hd::qualifies_for_hd;
    assert!(qualifies_for_hd(135, 135, "夜曲"));
    assert!(qualifies_for_hd(200, 180, "Track"));
    assert!(!qualifies_for_hd(320, 180, "Bilibili Video")); // 16:9 privacy guard
    assert!(!qualifies_for_hd(180, 320, "Vertical Clip"));
    assert!(!qualifies_for_hd(300, 300, "Spotify HD"));     // already >= 256
    assert!(!qualifies_for_hd(640, 640, "Apple Music"));
    assert!(!qualifies_for_hd(135, 135, "   "));            // empty title
}

#[test]
fn hd_cover_dhash_and_oklab_accepts_compressed_dark_portrait_and_rejects_mismatch_or_recolor() {
    use crate::cover_hd::{verify_cover_match, CoverFingerprint};
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    // Synthesize a dark atmospheric portrait-like gradient with subtle face oval
    let make_portrait = |tint: (i32, i32, i32)| -> DynamicImage {
        let mut im = RgbImage::new(256, 256);
        for y in 0..256u32 {
            for x in 0..256u32 {
                let fx = x as f32 / 255.0;
                let fy = y as f32 / 255.0;
                let dx = (fx - 0.52) / 0.20;
                let dy = (fy - 0.44) / 0.27;
                let face = (-(dx * dx + dy * dy) * 2.2).exp();
                let r = (18.0 + 18.0 * fy + 85.0 * face + tint.0 as f32).clamp(0.0, 255.0) as u8;
                let g = (20.0 + 14.0 * fy + 68.0 * face + tint.1 as f32).clamp(0.0, 255.0) as u8;
                let b = (28.0 + 16.0 * (1.0 - fy) + 58.0 * face + tint.2 as f32).clamp(0.0, 255.0) as u8;
                im.put_pixel(x, y, Rgb([r, g, b]));
            }
        }
        DynamicImage::ImageRgb8(im)
    };
    let hd = make_portrait((0, 0, 0));
    let small = hd.resize_exact(135, 135, image::imageops::FilterType::Lanczos3);
    let mut jpg_buf = Vec::new();
    small.write_to(&mut Cursor::new(&mut jpg_buf), ImageFormat::Jpeg).unwrap();
    let smtc = image::load_from_memory(&jpg_buf).unwrap();

    let (ok_same, eh, _rh, de) = verify_cover_match(
        &CoverFingerprint::from_image(&smtc),
        &CoverFingerprint::from_image(&hd),
    );
    assert!(ok_same, "compressed dark portrait rejected: eff_h={eh} de={de:.3}");

    // Recolored duplicate (identical structure, shifted red/blue hue) must fail OKLab ΔE gate
    let recolored = make_portrait((110, -10, -25));
    let (ok_recol, _eh2, _rh2, de2) = verify_cover_match(
        &CoverFingerprint::from_image(&smtc),
        &CoverFingerprint::from_image(&recolored),
    );
    assert!(!ok_recol && de2 > 0.14, "recolored duplicate should fail OKLab gate: de={de2:.3}");

    // Opposite diagonal gradient must fail dHash
    let mut opp = RgbImage::new(256, 256);
    for y in 0..256u32 {
        for x in 0..256u32 {
            let v = ((255 - x) + (255 - y)) / 2;
            opp.put_pixel(x, y, Rgb([v as u8, (v / 2) as u8, (255 - v) as u8]));
        }
    }
    let (ok_diff, eh3, _rh3, _de3) = verify_cover_match(
        &CoverFingerprint::from_image(&smtc),
        &CoverFingerprint::from_image(&DynamicImage::ImageRgb8(opp)),
    );
    assert!(!ok_diff, "unrelated image passed verify_cover_match: eff_h={eh3}");
}

#[test]
fn hd_cover_disk_cache_atomic_lru_eviction_and_corrupt_auto_heal() {
    use crate::cover_hd::{evict_cache_lru, read_cached_hd_jpeg, write_cached_hd_jpeg, NegativeCache};
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    let make_jpg = |val: u8| -> Vec<u8> {
        let im = RgbImage::from_pixel(320, 320, Rgb([val, val / 2, 255 - val]));
        let mut buf = Vec::new();
        DynamicImage::ImageRgb8(im).write_to(&mut Cursor::new(&mut buf), ImageFormat::Jpeg).unwrap();
        buf
    };
    let dir = std::env::temp_dir().join(format!("vinyl_hd_cache_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    write_cached_hd_jpeg(&dir, 0x1111, &make_jpg(40)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(25));
    write_cached_hd_jpeg(&dir, 0x2222, &make_jpg(120)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(25));
    // Touch 0x1111 via read hit so TRUE LRU evicts 0x2222 (older mtime), NOT 0x1111!
    assert!(read_cached_hd_jpeg(&dir, 0x1111).is_some());
    std::thread::sleep(std::time::Duration::from_millis(25));
    write_cached_hd_jpeg(&dir, 0x3333, &make_jpg(200)).unwrap();

    evict_cache_lru(&dir, 2, 16 * 1024 * 1024);
    assert!(dir.join("0000000000001111.jpg").exists(), "LRU evicted hot entry 0x1111");
    assert!(!dir.join("0000000000002222.jpg").exists(), "LRU failed to evict oldest 0x2222");
    assert!(dir.join("0000000000003333.jpg").exists());

    // Corrupt file must auto-delete and return None
    let bad_path = dir.join("0000000000004444.jpg");
    std::fs::write(&bad_path, b"not a jpeg").unwrap();
    assert!(read_cached_hd_jpeg(&dir, 0x4444).is_none());
    assert!(!bad_path.exists(), "corrupt cache entry was not deleted");

    // Negative cache key is (hash, norm_title) so one title miss never poisons another title
    let mut neg = NegativeCache::default();
    neg.insert(0x9999, "weird live title".to_string());
    assert!(neg.contains(0x9999, "weird live title"));
    assert!(!neg.contains(0x9999, "normal album title"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hd_cover_config_default_false_and_in_place_gpu_upgrade_preserves_palette_without_rebake() {
    let _gpu_guard = HEADLESS_GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use crate::palette::VinylPalette;
    use crate::renderer::VinylRenderer;
    use crate::sleeve::SleeveState;
    assert!(!WidgetConfig::default().fetch_hd_cover, "fetch_hd_cover must default to false");
    let cfg: WidgetConfig = serde_json::from_str(r#"{"finish":"pearl","plinth":"sleeve"}"#).unwrap();
    assert!(!cfg.fetch_hd_cover);

    let cov135 = vec![90u8; 135 * 135 * 4];
    let cov512 = vec![200u8; 512 * 512 * 4];
    let pal = VinylPalette {
        base_tint: [0.22, 0.34, 0.56],
        swirl_accent: [0.78, 0.42, 0.24],
        rim_highlight: [0.92, 0.86, 0.78],
    };
    let mut r = VinylRenderer::new_headless(FinishKind::Pearl, 135, &cov135, pal);
    let mut st = SleeveState::default();
    st.set_cli_pose("paused");
    r.set_sleeve_state(st.render_state(false));
    let before_cf_alloc = r.crossfade_allocated();

    // In-place HD upgrade must NOT allocate prev_albedo or disturb palette!
    r.upgrade_cover_in_place(512, &cov512);
    assert_eq!(r.crossfade_allocated(), before_cf_alloc, "upgrade_cover_in_place must not allocate prev_albedo");
    assert!(r.is_crossfading(), "expected smooth 350ms sleeve dissolve");
    r.step_crossfade(0.40);
    assert!(!r.is_crossfading());
}

#[test]
fn hd_cover_in_place_upgrade_never_flashes_prev_albedo_on_disc_center_label() {
    let _gpu_guard = HEADLESS_GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use crate::palette::VinylPalette;
    use crate::renderer::VinylRenderer;
    use crate::sleeve::SleeveState;

    let make_cov = |sz: u32, r: u8, g: u8, b: u8| -> Vec<u8> {
        let mut out = vec![0u8; (sz * sz * 4) as usize];
        for px in out.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        out
    };
    // Track A = bright red (220,30,30), Track B = teal (20,190,175), Track B HD = teal (20,195,180).
    let cov_a = make_cov(135, 220, 30, 30);
    let cov_b = make_cov(135, 20, 190, 175);
    let cov_b_hd = make_cov(512, 20, 195, 180);
    let pal_a = VinylPalette {
        base_tint: [0.60, 0.12, 0.12],
        swirl_accent: [0.88, 0.22, 0.18],
        rim_highlight: [0.98, 0.72, 0.68],
    };
    let pal_b = VinylPalette {
        base_tint: [0.08, 0.42, 0.40],
        swirl_accent: [0.16, 0.76, 0.70],
        rim_highlight: [0.68, 0.96, 0.92],
    };
    let mut r = VinylRenderer::new_headless(FinishKind::Liquid, 135, &cov_a, pal_a);
    let mut st = SleeveState::default();
    st.set_cli_pose("floating");
    r.set_sleeve_state(st.render_state(false));
    // Switch A -> B so `tex_prev_albedo` holds Track A (bright red!), then finish transition.
    r.set_cover_and_palette(135, &cov_b, pal_b);
    r.step_crossfade(0.50);
    assert!(!r.is_crossfading());

    // Trigger in-place HD upgrade (sets `sleeve_cf_active = true, sleeve_cf_t = 0.0`).
    r.upgrade_cover_in_place(512, &cov_b_hd);
    assert!(r.is_crossfading());

    let tmp_dir = std::env::temp_dir().join(format!("vinyl_p1_flash_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let out_png = tmp_dir.join("floating_upgrade_t0.png");
    let _ = r.render_audit_png(FinishKind::Liquid, PlinthKind::Sleeve, 0.0, 0.0, 0.0, &out_png);
    let img = image::open(&out_png).expect("read audit png").to_rgba8();
    let (w, h) = img.dimensions();
    // Floating disc sits centered directly over the sleeve center (`x = 130/500 * w`, `y = h/2`).
    let cx = ((130.0 / 500.0) * w as f32).round() as u32;
    let cy = h / 2;
    let sample_lbl = img.get_pixel(cx + 22, cy).0; // inside center label (outside hollow hole)
    let sample_groove = img.get_pixel(cx + 120, cy).0; // inside outer Liquid groove zone
    let _ = std::fs::remove_dir_all(&tmp_dir);

    assert!(
        sample_lbl[1] > sample_lbl[0].saturating_add(40),
        "center label flashed back to red prev_albedo: rgba={sample_lbl:?}"
    );
    assert!(
        sample_groove[1] > sample_groove[0].saturating_add(10),
        "outer Liquid groove flashed back to red prev_albedo: rgba={sample_groove:?}"
    );
}

#[test]
fn hd_cover_dhash_blocks_unrelated_flat_dark_minimalist_covers() {
    use crate::cover_hd::{verify_cover_match, CoverFingerprint};
    use image::{DynamicImage, Rgb, RgbImage};

    // 1. Featureless solid dark-gray covers (`active_bits == 0 < 8`) must be rejected.
    let s1 = DynamicImage::ImageRgb8(RgbImage::from_pixel(135, 135, Rgb([16, 16, 18])));
    let s2 = DynamicImage::ImageRgb8(RgbImage::from_pixel(135, 135, Rgb([24, 24, 26])));
    let (ok_solid, _, _, de_solid) = verify_cover_match(
        &CoverFingerprint::from_image(&s1),
        &CoverFingerprint::from_image(&s2),
    );
    assert!(!ok_solid, "unrelated solid dark covers must be rejected (de={de_solid:.3})");

    // 2. Low-structure minimalist covers (`8 <= active_bits < 20`) with subtle tone shift (de > 0.04) must be rejected.
    let make_min = |bg: [u8; 3], bar: [u8; 3]| -> DynamicImage {
        let mut im = RgbImage::from_pixel(135, 135, Rgb(bg));
        for y in 52..82u32 {
            for x in 55..80u32 {
                im.put_pixel(x, y, Rgb(bar));
            }
        }
        DynamicImage::ImageRgb8(im)
    };
    let m1 = make_min([20, 20, 24], [52, 54, 62]);
    let m2 = make_min([40, 38, 44], [74, 72, 80]);
    let f1 = CoverFingerprint::from_image(&m1);
    let f2 = CoverFingerprint::from_image(&m2);
    let act = (f1.active_mask | f2.active_mask).count_ones();
    let (ok_min, eff_h, raw_h, de_min) = verify_cover_match(&f1, &f2);
    assert!((8..20).contains(&act), "expected low active_bits in 8..20, got {act}");
    assert!(
        !ok_min,
        "low-structure shifted dark covers must be rejected: active={act} eff_h={eff_h} raw_h={raw_h} de={de_min:.3}"
    );
}

#[test]
fn custom_cover_key_blacklist_and_preserves_parentheses() {
    use crate::cover_custom::{custom_cover_key, is_placeholder_album, CustomCoverScope};

    for ph in ["", "unknown album", "未知专辑", "single", "EP", "Unknown", "none", "null", "n/a", "various", "default"] {
        assert!(is_placeholder_album(&ph.to_lowercase()), "expected placeholder: {ph:?}");
    }
    let (k_studio, s_studio) = custom_cover_key("周杰伦", "晚安", "Single").expect("studio key");
    let (k_live, s_live) = custom_cover_key("周杰伦", "晚安 (Live)", "unknown").expect("live key");
    assert_eq!(s_studio, CustomCoverScope::Track);
    assert_eq!(s_live, CustomCoverScope::Track);
    assert_ne!(k_studio, k_live, "Studio vs (Live) must never collide!");

    let (ka1, sa1) = custom_cover_key("Jay / Guest", "Track A", "  Fantasy   World ").expect("album 1");
    let (ka2, sa2) = custom_cover_key("Jay", "Track B", "fantasy world").expect("album 2");
    assert_eq!(sa1, CustomCoverScope::Album);
    assert_eq!(sa2, CustomCoverScope::Album);
    assert_eq!(ka1, ka2, "same artist+album shares override key");
    assert_eq!(custom_cover_key("Jay", "", ""), None);
}

#[test]
fn custom_cover_exif_matte_512_and_atomic_save() {
    use crate::cover_custom::{
        composite_alpha_over_matte, delete_custom_cover, load_and_prepare_drop_image,
        load_custom_cover, save_custom_cover_atomic,
    };
    use image::{Rgba, RgbaImage};

    // Transparent 900x600 PNG -> center-crop 600x600 -> downscale 512x512, matte #12141A, save Q92 .jpg, reload, delete.
    let tmp = std::env::temp_dir().join(format!("vinyl_custom_cov_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src = tmp.join("alpha_src.png");
    let mut im = RgbaImage::from_pixel(900, 600, Rgba([0, 0, 0, 0]));
    for y in 220..380u32 {
        for x in 370..530u32 {
            im.put_pixel(x, y, Rgba([240, 120, 60, 255]));
        }
    }
    im.save(&src).unwrap();

    let (sz, rgba, jpg) = load_and_prepare_drop_image(&src).expect("prepare drop");
    assert_eq!(sz, 512);
    assert_eq!(rgba.len(), 512 * 512 * 4);
    assert!(jpg.starts_with(&[0xFF, 0xD8, 0xFF]));
    // Corner pixel was transparent -> composited onto #12141A matte with alpha == 255.
    assert_eq!(&rgba[0..4], &[18, 20, 26, 255]);

    // Also test composite_alpha_over_matte on 50% alpha white.
    let mut half = [255u8, 255, 255, 128];
    composite_alpha_over_matte(&mut half);
    assert_eq!(half[3], 255);
    assert!(half[0] > 120 && half[0] < 160);

    let key = 0x1234_5678_9ABC_DEF0u64;
    let dst = save_custom_cover_atomic(&tmp, key, &jpg).expect("atomic save");
    assert_eq!(dst.extension().and_then(|e| e.to_str()), Some("jpg"));
    let (lsz, lrgba) = load_custom_cover(&tmp, key).expect("reload custom cover");
    assert_eq!(lsz, 512);
    assert_eq!(lrgba.len(), 512 * 512 * 4);
    assert!(delete_custom_cover(&tmp, key));
    assert!(load_custom_cover(&tmp, key).is_none());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn custom_cover_limits_rejects_oversize_and_non_file() {
    use crate::cover_custom::{
        decode_bytes_safe_with_exif, is_supported_image_ext, load_and_prepare_drop_image,
    };

    assert!(is_supported_image_ext(std::path::Path::new("a.PNG")));
    assert!(is_supported_image_ext(std::path::Path::new("a.jpg")));
    assert!(is_supported_image_ext(std::path::Path::new("a.jpeg")));
    assert!(is_supported_image_ext(std::path::Path::new("a.webp")));
    assert!(is_supported_image_ext(std::path::Path::new("a.bmp")));
    assert!(!is_supported_image_ext(std::path::Path::new("song.flac")));
    assert!(!is_supported_image_ext(std::path::Path::new("notes.txt")));

    let tmp = std::env::temp_dir().join(format!("vinyl_custom_lim_{}", std::process::id()));
    let fake_dir = tmp.join("folder.png");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&fake_dir).unwrap();
    assert!(load_and_prepare_drop_image(&fake_dir).is_err(), "directory named .png must be rejected");

    // Huge-dimension BMP header (9000x9000 > MAX_IMAGE_DIM 8192) must be rejected without OOM.
    let mut bmp = vec![0u8; 54];
    bmp[0..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&54u32.to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&9000i32.to_le_bytes());
    bmp[22..26].copy_from_slice(&9000i32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    assert!(decode_bytes_safe_with_exif(&bmp).is_err(), "9000x9000 header must be blocked by Limits");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn custom_cover_uniforms_is_playing_hover_packing() {
    use crate::renderer::Uniforms;

    assert_eq!(std::mem::size_of::<Uniforms>(), 112, "Uniforms must remain strictly 112 bytes (zero growth!)");
    for playing in [false, true] {
        for hover in [0.0f32, 0.25, 0.5, 1.0] {
            let packed = (if playing { 2.0 } else { 0.0 }) + hover;
            let dec_playing = if packed >= 1.5 { 1.0 } else { 0.0 };
            let dec_hover = (packed - 2.0 * dec_playing).clamp(0.0, 1.0);
            assert_eq!(dec_playing > 0.5, playing, "playing mismatch for packed={packed}");
            assert!((dec_hover - hover).abs() < 1e-6, "hover mismatch for packed={packed}");
        }
    }
}

#[test]
fn custom_cover_generation_guard_and_batch_dedup() {
    use crate::cover_custom::{CustomCoverJob, CustomCoverScope, CustomCoverWorker};
    use image::{Rgb, RgbImage};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    let tmp = std::env::temp_dir().join(format!("vinyl_custom_gen_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let img_path = tmp.join("ok.png");
    RgbImage::from_pixel(64, 64, Rgb([40, 120, 200])).save(&img_path).unwrap();

    // Verify stale generation job is skipped and current generation succeeds.
    std::env::set_var("VINYL_CUSTOM_COVERS_DIR", &tmp);
    let gen = Arc::new(AtomicU64::new(0));
    let (tx, rx) = mpsc::channel();
    let worker = CustomCoverWorker::spawn(Arc::clone(&gen), move |res| {
        let _ = tx.send(res);
    });
    // Enqueue gen 1 then immediately supersede with gen 2.
    gen.store(2, Ordering::Release);
    worker.enqueue(CustomCoverJob {
        generation: 1,
        key: 0xAAAA,
        scope: CustomCoverScope::Track,
        path: img_path.clone(),
    });
    worker.enqueue(CustomCoverJob {
        generation: 2,
        key: 0xBBBB,
        scope: CustomCoverScope::Track,
        path: img_path,
    });
    let res = rx.recv_timeout(Duration::from_secs(5)).expect("custom cover result");
    assert_eq!(res.generation, 2);
    assert_eq!(res.key, 0xBBBB);
    assert!(rx.recv_timeout(Duration::from_millis(120)).is_err(), "stale gen 1 must not fire");
    std::env::remove_var("VINYL_CUSTOM_COVERS_DIR");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn custom_cover_smtc_state_emits_before_cover_and_restores_same_hash() {
    let smtc_src = include_str!("smtc.rs");
    let state_pos = smtc_src
        .find("on_event(SmtcEvent::State(snap.clone()))")
        .expect("State(snap.clone()) must be emitted right after populating track props");
    let cover_pos = smtc_src
        .find("on_event(SmtcEvent::CoverRgba {")
        .expect("CoverRgba emit site");
    assert!(
        state_pos < cover_pos,
        "SmtcEvent::State must be emitted BEFORE SmtcEvent::CoverRgba to prevent stale track_changed wipes"
    );

    let sync_src = include_str!("media_sync.rs");
    assert!(sync_src.contains("if !snap.has_session {\n                self.last_smtc_cover = None;\n            }")
        || sync_src.contains("if !snap.has_session {\r\n                self.last_smtc_cover = None;\r\n            }"),
        "last_smtc_cover must survive same-hash track switches while session stays active");
    assert!(sync_src.contains("if !custom_applied && had_custom"),
        "switching off a custom-covered track must immediately restore cached/in-memory cover");
}

#[test]
fn hud_backdrop_eligibility_4_conditions_and_env_veto() {
    use crate::hud_effects::{env_backdrop_disabled, should_use_composition, MIN_COMP_OS_BUILD};
    assert_eq!(MIN_COMP_OS_BUILD, 17763);
    assert!(!should_use_composition(17134, true, false, None));
    assert!(!should_use_composition(17762, true, false, None));
    assert!(should_use_composition(17763, true, false, None));
    assert!(should_use_composition(26300, true, false, None));
    assert!(!should_use_composition(26300, false, false, None));
    assert!(!should_use_composition(26300, true, true, None));
    for v in ["off", "OFF", " 0 ", "false", "False"] {
        assert!(env_backdrop_disabled(Some(v)));
        assert!(!should_use_composition(26300, true, false, Some(v)));
    }
    assert!(!env_backdrop_disabled(Some("on")));
    assert!(should_use_composition(26300, true, false, Some("on")));
}

#[test]
fn hud_vibrancy_params_dark_light_dpi_and_tint_bounds() {
    use crate::hud_effects::compute_vibrancy_params;
    let d96 = compute_vibrancy_params(96, false, [0.2, 0.7, 0.5]);
    let d144 = compute_vibrancy_params(144, false, [2.0, -1.0, 0.5]);
    let l120 = compute_vibrancy_params(120, true, [0.2, 0.7, 0.5]);
    assert!((d96.blur_px - 22.0).abs() < 1e-3);
    assert!((d144.blur_px - 33.0).abs() < 1e-3);
    assert!((l120.blur_px - 27.5).abs() < 1e-3);
    assert!((184..=199).contains(&d96.tint_color.A), "dark tint alpha={}", d96.tint_color.A);
    assert!((199..=215).contains(&l120.tint_color.A), "light tint alpha={}", l120.tint_color.A);
    let d_clamped = compute_vibrancy_params(144, false, [1.0, 0.0, 0.5]);
    assert_eq!(d144.tint_color, d_clamped.tint_color);
}

#[test]
fn hud_hollow_squircle_shadow_strict_zero_interior_and_borders() {
    use crate::hud_glass::{
        exact_squircle_sdf, render_hollow_squircle_shadow_pbgra, SLEEVE_HUD_RADIUS, SQUIRCLE_N,
        TURNTABLE_HUD_RADIUS,
    };
    for (is_sleeve, r) in [(true, SLEEVE_HUD_RADIUS), (false, TURNTABLE_HUD_RADIUS)] {
        for light in [false, true] {
            let dpi = 120u32;
            let scale = dpi as f32 / 96.0;
            let pill_w = if is_sleeve { 220.0f32 } else { 240.0f32 };
            let phys_w = ((pill_w + HUD_SHADOW_PAD * 2.0) * scale).round() as u32;
            let phys_h = ((HUD_PILL_H + HUD_SHADOW_PAD * 2.0) * scale).round() as u32;
            let px = render_hollow_squircle_shadow_pbgra(
                phys_w, phys_h, dpi, pill_w, HUD_PILL_H, HUD_SHADOW_PAD, r, SQUIRCLE_N, light,
            );
            let cx = HUD_SHADOW_PAD + pill_w * 0.5;
            let cy = HUD_SHADOW_PAD + HUD_PILL_H * 0.5;
            let mut max_outside_a = 0u8;
            for py in 0..phys_h {
                let ly = (py as f32 + 0.5) / scale;
                for pxx in 0..phys_w {
                    let lx = (pxx as f32 + 0.5) / scale;
                    let a = px[((py * phys_w + pxx) * 4 + 3) as usize];
                    let d = exact_squircle_sdf(lx, ly, cx, cy, pill_w, HUD_PILL_H, r, SQUIRCLE_N);
                    if d <= 0.0 {
                        assert_eq!(a, 0, "interior shadow bleed at ({pxx},{py}) d={d:.3} sleeve={is_sleeve} light={light}");
                    }
                    if pxx == 0 || py == 0 || pxx == phys_w - 1 || py == phys_h - 1 {
                        assert_eq!(a, 0, "outer border shadow clip at ({pxx},{py})");
                    }
                    if d > 1.5 && ly > cy + HUD_PILL_H * 0.45 {
                        max_outside_a = max_outside_a.max(a);
                    }
                }
            }
            assert!(max_outside_a >= 10, "expected visible exterior shadow, got max_a={max_outside_a}");
        }
    }
}

#[test]
fn hud_foreground_only_has_transparent_interior_and_visible_text_and_rims() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let renderer = HudRenderer::new().expect("HudRenderer::new");
    let data = HudRenderData {
        title: "夜曲 ☾".to_string(),
        artist: "周杰伦".to_string(),
        source: "NetEase Music".to_string(),
        pill_w: 220.0,
        has_session: true,
        is_playing: true,
        can_toggle: true,
        can_prev: true,
        can_next: true,
        progress: Some(0.42),
        end_sec: 226.0,
        is_sleeve: true,
        ..Default::default()
    };
    let (w, _h, px) = renderer.render_foreground_pbgra(120, &data).expect("render_foreground_pbgra");
    // Empty interior gap pixels (strictly between title text column and Prev button hitbox).
    let scale = 120.0f32 / 96.0;
    let gap_x = ((HUD_SHADOW_PAD + 220.0 - 84.0) * scale).round() as u32;
    let gap_y = ((HUD_SHADOW_PAD + 16.0) * scale).round() as u32;
    let gap_a = px[((gap_y * w + gap_x) * 4 + 3) as usize];
    assert_eq!(gap_a, 0, "foreground layer must NOT draw opaque 94% background fill");
    let px0 = ((HUD_SHADOW_PAD + 10.0) * scale).round() as u32;
    let px1 = ((HUD_SHADOW_PAD + 210.0) * scale).round() as u32;
    let py0 = ((HUD_SHADOW_PAD + 6.0) * scale).round() as u32;
    let py1 = ((HUD_SHADOW_PAD + HUD_PILL_H - 6.0) * scale).round() as u32;
    let mut empty_in = 0usize;
    let mut total_in = 0usize;
    for yy in py0..py1 {
        for xx in px0..px1 {
            total_in += 1;
            if px[((yy * w + xx) * 4 + 3) as usize] == 0 {
                empty_in += 1;
            }
        }
    }
    assert!(empty_in * 2 > total_in, "expected >50% transparent interior, got {empty_in}/{total_in}");
    // Outer corners strictly transparent, and text/rim pixels strictly present
    assert_eq!(px[3], 0);
    let non_zero = px.chunks_exact(4).filter(|c| c[3] > 20).count();
    assert!(non_zero > 200, "expected visible foreground rims/text pixels, got {non_zero}");
}

#[test]
fn hud_button_zone_wants_hand_cursor_and_shadow_margin_does_not() {
    use crate::hud_layout::{hit_test_hud_zone, HudHitZone};
    let data = HudRenderData {
        pill_w: 240.0,
        has_session: true,
        can_prev: true,
        can_toggle: true,
        can_next: true,
        can_seek: true,
        progress: Some(0.5),
        end_sec: 200.0,
        ..Default::default()
    };
    let (prev_cx, play_cx, next_cx) = crate::hud_layout::hud_btn_centers(240.0);
    let btn_cy = crate::hud_layout::hud_vertical_layout(true).btn_cy;
    for cx in [prev_cx, play_cx, next_cx] {
        assert!(matches!(hit_test_hud_zone(cx, btn_cy, &data), HudHitZone::Button(_)));
    }
    assert_eq!(hit_test_hud_zone(4.0, 4.0, &data), HudHitZone::None);
    let hud_src = include_str!("hud.rs");
    assert!(hud_src.contains("HudHitZone::TitleArea | HudHitZone::ProgressBar | HudHitZone::Button(_)"));
}
