use std::env;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GetWindowRect, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HTCLIENT,
    HTTRANSPARENT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    WM_NCHITTEST, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

const PHYS_SIZE: u32 = 512;
const DISC_OUTER_R: f32 = 0.806;
const PIVOT_X: f32 = 0.765;
const PIVOT_Y: f32 = 0.585;
const GIMBAL_R: f32 = 0.115;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Uniforms {
    theta: f32,
    arm_angle: f32,
    _pad0: f32,
    _pad1: f32,
}

const SHADER_WGSL: &str = r#"
struct Uniforms {
  theta: f32,
  arm_angle: f32,
  _pad0: f32,
  _pad1: f32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_albedo: texture_2d<f32>;
@group(0) @binding(3) var tex_groove: texture_2d<f32>;
@group(0) @binding(4) var tex_label: texture_2d<f32>;
@group(0) @binding(5) var tex_fluid: texture_2d<f32>;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>( 3.0, -1.0),
    vec2<f32>(-1.0,  3.0),
  );
  var out: VsOut;
  let xy = p[vid];
  out.pos = vec4<f32>(xy, 0.0, 1.0);
  out.ndc = xy;
  return out;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
  return length(pa - ba * h);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let p = in.ndc;
  let r = length(p);
  let c = cos(u.theta);
  let s = sin(u.theta);
  let lp = vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
  let uv = lp * 0.5 + 0.5;

  let t0 = textureSample(tex_albedo, samp, uv).rgb;
  let t1 = textureSample(tex_groove, samp, uv).rgb;
  let t2 = textureSample(tex_label, samp, uv).rgb;
  let t3 = textureSample(tex_fluid, samp, p * 0.5 + 0.5).r;

  var col = vec3<f32>(0.0);
  var alpha = 0.0;

  let plat_a = 1.0 - smoothstep(0.788, 0.796, r);
  if (plat_a > 0.001) {
    let dir2 = p / max(r, 1e-4);
    let tvec = vec2<f32>(-dir2.y, dir2.x);
    let l1 = normalize(vec2<f32>(-0.56, 0.60));
    let w = clamp(1.0 - abs(dot(tvec, l1)), 0.0, 1.0);
    let bow = pow(w, 12.0);
    let wax = mix(vec3<f32>(0.035, 0.038, 0.048), t0 * 0.45 + t1 * 0.12, 0.55);
    col = wax + vec3<f32>(0.62, 0.66, 0.76) * bow * 0.6 + t3 * 0.02;
    if (r < 0.258) {
      col = mix(col, t2, 1.0 - smoothstep(0.252, 0.258, r));
    } else if (r > 0.745) {
      col = vec3<f32>(0.18, 0.19, 0.22);
    }
    alpha = plat_a;
  }

  // Simplified tonearm silhouette (pivot + tube + counterweight)
  let pivot = vec2<f32>(0.765, 0.585);
  let adir = vec2<f32>(-sin(u.arm_angle), -cos(u.arm_angle));
  let d_base = length(p - pivot) - 0.110;
  let d_tube = sd_segment(p, pivot - adir * 0.165, pivot + adir * 0.58) - 0.015;
  let d_arm = min(d_base, d_tube);
  let arm_a = 1.0 - smoothstep(-0.003, 0.003, d_arm);
  if (arm_a > 0.001) {
    let arm_col = select(vec3<f32>(0.78, 0.80, 0.84), vec3<f32>(0.14, 0.15, 0.18), d_base < d_tube);
    col = mix(col, arm_col, arm_a);
    alpha = max(alpha, arm_a);
  }

  return vec4<f32>(col * alpha, alpha);
}
"#;

fn emit(line: &str) {
    println!("{line}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

fn dist_to_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len2 = (vx * vx + vy * vy).max(1e-6);
    let t = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
    ((px - (ax + vx * t)).powi(2) + (py - (ay + vy * t)).powi(2)).sqrt()
}

/// Joint disc + tonearm capsule hit-test in NDC [-1, 1] (Y-up).
fn hit_test_ndc(nx: f32, ny: f32, arm_angle: f32) -> bool {
    if (nx * nx + ny * ny).sqrt() <= DISC_OUTER_R {
        return true;
    }
    if ((nx - PIVOT_X).powi(2) + (ny - PIVOT_Y).powi(2)).sqrt() <= GIMBAL_R {
        return true;
    }
    let dx = -arm_angle.sin();
    let dy = -arm_angle.cos();
    let rear_x = PIVOT_X - dx * 0.195;
    let rear_y = PIVOT_Y - dy * 0.195;
    let tip_x = PIVOT_X + dx * 0.62;
    let tip_y = PIVOT_Y + dy * 0.62;
    dist_to_seg(nx, ny, rear_x, rear_y, tip_x, tip_y) <= 0.045
}

extern "system" fn hit_test_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        let sx = (lparam.0 & 0xFFFF) as i16 as i32;
        let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
            let w = (rc.right - rc.left).max(1) as f32;
            let h = (rc.bottom - rc.top).max(1) as f32;
            let nx = ((sx - rc.left) as f32 / w) * 2.0 - 1.0;
            let ny = 1.0 - ((sy - rc.top) as f32 / h) * 2.0;
            if hit_test_ndc(nx, ny, 0.05) {
                return LRESULT(HTCLIENT as isize);
            }
            return LRESULT(HTTRANSPARENT as isize);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn get_display_hz() -> u32 {
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    if unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut dm) }.as_bool() {
        dm.dmDisplayFrequency
    } else {
        0
    }
}

fn make_placeholder_rgba(size: u32, mode: u8) -> Vec<u8> {
    let mut data = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            let fx = (x as f32 / size as f32) * 2.0 - 1.0;
            let fy = (y as f32 / size as f32) * 2.0 - 1.0;
            let r = (fx * fx + fy * fy).sqrt();
            match mode {
                0 => {
                    data[i] = (40.0 + 90.0 * r.min(1.0)) as u8;
                    data[i + 1] = (44.0 + 60.0 * (fx * 0.5 + 0.5)) as u8;
                    data[i + 2] = (72.0 + 110.0 * (fy * 0.5 + 0.5)) as u8;
                }
                1 => {
                    let g = (128.0 + 80.0 * (r * 90.0).sin()) as u8;
                    data[i] = g;
                    data[i + 1] = 128;
                    data[i + 2] = 220;
                }
                2 => {
                    data[i] = 36;
                    data[i + 1] = 74;
                    data[i + 2] = 148;
                }
                _ => {
                    data[i] = (128.0 + 64.0 * (r * 8.0).cos()) as u8;
                    data[i + 1] = 0;
                    data[i + 2] = 0;
                }
            }
            data[i + 3] = 255;
        }
    }
    data
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Stage {
    Spin60,
    Spin30,
    Idle,
    Done,
}

struct GpuState {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buf: wgpu::Buffer,
    _textures: Vec<wgpu::Texture>,
}

struct App {
    t_start: Instant,
    spin60_sec: u64,
    spin30_sec: u64,
    idle_sec: u64,
    selftest: bool,
    window: Option<Arc<Window>>,
    gpu: Option<GpuState>,
    stage: Stage,
    stage_start: Instant,
    next_frame: Instant,
    stage_frames: u64,
    theta: f32,
    first_frame_sent: bool,
}

impl App {
    fn render_once(&mut self) {
        let Some(g) = &self.gpu else { return };
        let u = Uniforms {
            theta: self.theta,
            arm_angle: 0.05,
            _pad0: 0.0,
            _pad1: 0.0,
        };
        g.queue.write_buffer(&g.uniform_buf, 0, bytemuck::bytes_of(&u));
        let frame = match g.surface.get_current_texture() {
            Ok(f) => f,
            Err(_) => return,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = g.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vinyl-b1b"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            rp.set_pipeline(&g.pipeline);
            rp.set_bind_group(0, &g.bind_group, &[]);
            rp.draw(0..3, 0..1);
        }
        g.queue.submit(Some(enc.finish()));
        frame.present();
        self.stage_frames += 1;

        if !self.first_frame_sent {
            self.first_frame_sent = true;
            emit(&format!("FIRST_FRAME_MS={:.2}", self.t_start.elapsed().as_secs_f64() * 1000.0));
        }
    }

    fn verify_transparent_corners(g: &GpuState) {
        let tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("audit-rt"),
            size: wgpu::Extent3d {
                width: PHYS_SIZE,
                height: PHYS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let bgl = g.pipeline.get_bind_group_layout(0);
        let pl_layout = g.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("audit-layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let shader = g.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("audit-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
        });
        let rp_pl = g.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("audit-pl"),
            layout: Some(&pl_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let row_bytes = PHYS_SIZE * 4;
        let read_buf = g.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("audit-read"),
            size: (row_bytes * PHYS_SIZE) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let view = tex.create_view(&Default::default());
        let mut enc = g.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            rp.set_pipeline(&rp_pl);
            rp.set_bind_group(0, &g.bind_group, &[]);
            rp.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(PHYS_SIZE),
                },
            },
            wgpu::Extent3d {
                width: PHYS_SIZE,
                height: PHYS_SIZE,
                depth_or_array_layers: 1,
            },
        );
        g.queue.submit(Some(enc.finish()));
        let slice = read_buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = g.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range();
        let px = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * PHYS_SIZE + x) * 4) as usize;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        let corners = [
            px(0, 0),
            px(PHYS_SIZE - 1, 0),
            px(0, PHYS_SIZE - 1),
            px(PHYS_SIZE - 1, PHYS_SIZE - 1),
        ];
        let center = px(PHYS_SIZE / 2, PHYS_SIZE / 2);
        let corners_ok = corners.iter().all(|c| c[3] == 0);
        let center_ok = center[3] > 240;
        drop(data);
        read_buf.unmap();
        emit(&format!(
            "CORNER_ALPHA_OK={corners_ok} CENTER_OK={center_ok} corners={corners:?} center={center:?}"
        ));
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("VinylBench1bWgpu")
            .with_inner_size(PhysicalSize::new(PHYS_SIZE, PHYS_SIZE))
            .with_position(PhysicalPosition::new(40, 40))
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop);
        let window = Arc::new(event_loop.create_window(attrs).expect("create_window"));

        let raw_hwnd = match window.window_handle().expect("window_handle").as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => panic!("expected win32 handle"),
        };

        unsafe {
            let ex = GetWindowLongPtrW(raw_hwnd, GWL_EXSTYLE);
            let want = ex
                | (WS_EX_NOREDIRECTIONBITMAP.0 as isize)
                | (WS_EX_TOOLWINDOW.0 as isize)
                | (WS_EX_TOPMOST.0 as isize);
            SetWindowLongPtrW(raw_hwnd, GWL_EXSTYLE, want);
            let _ = SetWindowPos(
                raw_hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            let _ = SetWindowSubclass(raw_hwnd, Some(hit_test_subclass), 1, 0);
        }

        let win_dpi = unsafe { GetDpiForWindow(raw_hwnd) };
        let hz = get_display_hz();
        emit(&format!(
            "HOST_INFO mode=b pid={} dpi={} scale={:.3} display_hz={} phys_size={}x{}",
            std::process::id(),
            win_dpi,
            win_dpi as f64 / 96.0,
            hz,
            PHYS_SIZE,
            PHYS_SIZE
        ));

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: wgpu::BackendOptions {
                dx12: wgpu::Dx12BackendOptions {
                    presentation_system: wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        });
        let surface = instance.create_surface(window.clone()).expect("create_surface");

        // Force Intel UHD (0x8086) so A1 and B run on the EXACT same GPU!
        let adapters = instance.enumerate_adapters(wgpu::Backends::DX12);
        let adapter = adapters
            .into_iter()
            .find(|a| a.get_info().vendor == 0x8086)
            .unwrap_or_else(|| {
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: false,
                }))
                .expect("request_adapter")
            });
        let ainfo = adapter.get_info();
        emit(&format!(
            "ADAPTER={} DRIVER={} BACKEND={:?} VENDOR=0x{:04x}",
            ainfo.name, ainfo.driver_info, ainfo.backend, ainfo.vendor
        ));

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("vinyl-b1b-dev"),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .expect("request_device");

        let caps = surface.get_capabilities(&adapter);
        let has_premult = caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied);
        emit(&format!(
            "ALPHA_MODES={:?} HAS_PREMULTIPLIED={has_premult}",
            caps.alpha_modes
        ));
        let alpha_mode = if has_premult {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else {
            caps.alpha_modes[0]
        };
        let format = caps.formats[0];
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: PHYS_SIZE,
            height: PHYS_SIZE,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        // Allocate 3x 512x512 RGBA + 1x 160x160 RGBA placeholder textures (~3.1 MB + ~2 MB swapchain = ~5.1 MB VRAM)
        let specs = [(512u32, 0u8), (512, 1), (512, 2), (160, 3)];
        let mut textures = Vec::new();
        let mut views = Vec::new();
        let mut total_tex_bytes = 0u64;
        for (sz, mode) in specs {
            let pixels = make_placeholder_rgba(sz, mode);
            total_tex_bytes += pixels.len() as u64;
            let tex = device.create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("vinyl-placeholder"),
                    size: wgpu::Extent3d {
                        width: sz,
                        height: sz,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &pixels,
            );
            views.push(tex.create_view(&Default::default()));
            textures.push(tex);
        }
        emit(&format!(
            "PLACEHOLDER_TEX_BYTES={total_tex_bytes} (~{:.2} MB, +2x512 swapchain ~2.0 MB)",
            total_tex_bytes as f64 / 1_048_576.0
        ));

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("uniforms"),
            contents: bytemuck::bytes_of(&Uniforms {
                theta: 0.0,
                arm_angle: 0.05,
                _pad0: 0.0,
                _pad1: 0.0,
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vinyl-b1b-wgsl"),
            source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vinyl-b1b-pl"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vinyl-b1b-bg"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[0]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&views[1]) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&views[2]) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&views[3]) },
            ],
        });

        let gpu = GpuState {
            surface,
            device,
            queue,
            config,
            pipeline,
            bind_group,
            uniform_buf,
            _textures: textures,
        };
        if self.selftest {
            Self::verify_transparent_corners(&gpu);
            let pts = [
                ("center", 0.0, 0.0, true),
                ("edge_in", 0.78, 0.0, true),
                ("tonearm_pivot", 0.765, 0.585, true),
                ("counterweight", 0.775, 0.76, true),
                ("corner_tl", -0.96, 0.96, false),
                ("corner_bl", -0.96, -0.96, false),
            ];
            let all_ok = pts
                .iter()
                .all(|(_, x, y, expect)| hit_test_ndc(*x, *y, 0.05) == *expect);
            emit(&format!("NCHITTEST_SELFTEST_OK={all_ok}"));
            self.gpu = Some(gpu);
            self.window = Some(window);
            event_loop.exit();
            return;
        }

        let _ = &gpu.config;
        self.gpu = Some(gpu);
        self.window = Some(window);
        self.stage = Stage::Spin60;
        self.stage_start = Instant::now();
        self.next_frame = self.stage_start;
        self.stage_frames = 0;
        emit("STAGE_START=spin60");
        self.render_once();
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            self.stage_start + Duration::from_nanos(16_666_667),
        ));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_none() || self.selftest {
            return;
        }
        let now = Instant::now();
        let omega_6rpm = (6.0 * std::f32::consts::TAU) / 60.0;

        match self.stage {
            Stage::Spin60 => {
                let elapsed = now.duration_since(self.stage_start);
                if elapsed >= Duration::from_secs(self.spin60_sec) {
                    let fps = self.stage_frames as f64 / elapsed.as_secs_f64();
                    emit(&format!("FPS:spin60:{fps:.2}:FRAMES={}", self.stage_frames));
                    emit("STAGE_END=spin60");
                    self.stage = Stage::Spin30;
                    self.stage_start = now;
                    self.next_frame = now;
                    self.stage_frames = 0;
                    emit("STAGE_START=spin30");
                } else if now >= self.next_frame {
                    self.theta += omega_6rpm * (1.0 / 60.0);
                    self.render_once();
                    self.next_frame += Duration::from_nanos(16_666_667);
                    if self.next_frame < now {
                        self.next_frame = now + Duration::from_nanos(16_666_667);
                    }
                }
                event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
            }
            Stage::Spin30 => {
                let elapsed = now.duration_since(self.stage_start);
                if elapsed >= Duration::from_secs(self.spin30_sec) {
                    let fps = self.stage_frames as f64 / elapsed.as_secs_f64();
                    emit(&format!("FPS:spin30:{fps:.2}:FRAMES={}", self.stage_frames));
                    emit("STAGE_END=spin30");
                    self.stage = Stage::Idle;
                    self.stage_start = now;
                    self.stage_frames = 0;
                    emit("STAGE_START=idle");
                    // True event-driven sleep: single WaitUntil wake at idle end (0 draws, 0 Hz!)
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        self.stage_start + Duration::from_secs(self.idle_sec),
                    ));
                } else if now >= self.next_frame {
                    self.theta += omega_6rpm * (1.0 / 30.0);
                    self.render_once();
                    self.next_frame += Duration::from_nanos(33_333_333);
                    if self.next_frame < now {
                        self.next_frame = now + Duration::from_nanos(33_333_333);
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
                } else {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
                }
            }
            Stage::Idle => {
                let elapsed = now.duration_since(self.stage_start);
                if elapsed >= Duration::from_secs(self.idle_sec) {
                    emit(&format!("FPS:idle:0.00:FRAMES={}", self.stage_frames));
                    emit("STAGE_END=idle");
                    self.stage = Stage::Done;
                    event_loop.exit();
                } else {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        self.stage_start + Duration::from_secs(self.idle_sec),
                    ));
                }
            }
            Stage::Done => {
                event_loop.exit();
            }
        }
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mut spin60_sec = 30u64;
    let mut spin30_sec = 30u64;
    let mut idle_sec = 45u64;
    let mut selftest = false;
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--spin60" => spin60_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(spin60_sec),
            "--spin30" => spin30_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(spin30_sec),
            "--idle" => idle_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(idle_sec),
            "--selftest" => selftest = true,
            _ => {}
        }
    }

    let event_loop = EventLoop::new().expect("EventLoop");
    let mut app = App {
        t_start: Instant::now(),
        spin60_sec,
        spin30_sec,
        idle_sec,
        selftest,
        window: None,
        gpu: None,
        stage: Stage::Spin60,
        stage_start: Instant::now(),
        next_frame: Instant::now(),
        stage_frames: 0,
        theta: 0.0,
        first_frame_sent: false,
    };
    event_loop.run_app(&mut app).expect("run_app");
}
