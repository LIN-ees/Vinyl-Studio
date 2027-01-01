//! `Windows.UI.Composition` `HostBackdropBrush` companion HUD backend (Path A — DX12 queue reuse).
//! - 3 sibling `SpriteVisual`s under a `ContainerVisual` (NO `LayerVisual`, NO `DropShadow`).
//! - Dynamic `LoadLibraryExW("coremessaging.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)`.
//! - Drops `DesktopWindowTarget`, `Compositor`, visuals, and DX12 objects strictly BEFORE `_dqc`
//!   and never blocks on `ShutdownQueueAsync`.
//! - On `hide_window()`, unbinds DWM brushes/surfaces before releasing DX12 swapchains so post-hide
//!   Shared VRAM delta returns to ~0.00 MB.

use std::ffi::c_void;

use windows::core::{s, w, HSTRING, Interface};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectBrush, CompositionPath, CompositionSurfaceBrush,
    Compositor, ContainerVisual, ICompositionSurface, SpriteVisual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Factory;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, KillTimer, SetTimer, SetWindowPos, ShowWindow, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WNDPROC,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_numerics::Vector2;

use crate::hud_dx12::{extract_wgpu_dx12, Dx12Error, Dx12HudUploader};
use crate::hud_effects::{
    build_squircle_clip_source, build_vibrancy_graph, compute_vibrancy_params, VibrancyParams,
};
use crate::hud_layered::ensure_hud_class_registered;
use crate::hud_layout::HudPlacement;

type FnCreateDqc =
    unsafe extern "system" fn(DispatcherQueueOptions, *mut *mut c_void) -> windows::core::HRESULT;

fn create_dqc_dynamic() -> Result<DispatcherQueueController, String> {
    unsafe {
        let hmod = LoadLibraryExW(w!("coremessaging.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            .map_err(|e| format!("LoadLibraryExW coremessaging.dll: {e}"))?;
        let proc = GetProcAddress(hmod, s!("CreateDispatcherQueueController"))
            .ok_or_else(|| "GetProcAddress CreateDispatcherQueueController missing".to_string())?;
        let func: FnCreateDqc = std::mem::transmute(proc);
        let opts = DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        let mut raw: *mut c_void = std::ptr::null_mut();
        func(opts, &mut raw)
            .ok()
            .map_err(|e| format!("CreateDispatcherQueueController: {e}"))?;
        Ok(DispatcherQueueController::from_raw(raw))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShadowKey {
    pub w: u32,
    pub h: u32,
    pub dpi: u32,
    pub is_sleeve: bool,
    pub light_theme: bool,
}

pub(crate) struct HudComp {
    hud_hwnd: HWND,
    always_on_top: bool,
    dx12: Dx12HudUploader,
    effect_brush: CompositionEffectBrush,
    last_vibrancy: VibrancyParams,
    last_clip_key: Option<(u32, u32, u32, bool)>,
    shadow_key: Option<ShadowKey>,
    shadow_brush: Option<CompositionSurfaceBrush>,
    fg_brush: Option<CompositionSurfaceBrush>,
    shadow_vis: SpriteVisual,
    backdrop_vis: SpriteVisual,
    fg_vis: SpriteVisual,
    root: ContainerVisual,
    _target: DesktopWindowTarget,
    compositor: Compositor,
    // Keep DispatcherQueueController strictly as the LAST field so it drops AFTER Compositor/Target.
    _dqc: DispatcherQueueController,
}

impl HudComp {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        owner_hwnd: HWND,
        always_on_top: bool,
        wnd_proc: WNDPROC,
        wgpu_dev: &wgpu::Device,
        dpi: u32,
        light_theme: bool,
        accent_rgb: [f32; 3],
    ) -> Result<Self, String> {
        let (d12, q12) =
            extract_wgpu_dx12(wgpu_dev).ok_or_else(|| "wgpu backend is not DX12".to_string())?;
        let dx12 = Dx12HudUploader::new(d12, q12)?;
        let dqc = create_dqc_dynamic()?;
        let compositor = Compositor::new().map_err(|e| format!("Compositor::new: {e}"))?;

        let class_name = ensure_hud_class_registered(wnd_proc);
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let ex = WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | if always_on_top { WS_EX_TOPMOST } else { Default::default() };
        let hud_hwnd = unsafe {
            CreateWindowExW(
                ex,
                class_name,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                Some(owner_hwnd),
                None,
                Some(hinst.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW comp HUD: {e}"))?
        };

        // Required on Windows 11 (Build >= 22000) so DWM permits HostBackdropBrush sampling;
        // safely ignored on Windows 10 1809–21H2 where it is unnecessary.
        let use_hbb: i32 = 1;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hud_hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                &use_hbb as *const _ as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }

        let desk_interop: ICompositorDesktopInterop = match compositor.cast() {
            Ok(i) => i,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hud_hwnd); }
                return Err(format!("cast ICompositorDesktopInterop: {e}"));
            }
        };
        let target = match unsafe { desk_interop.CreateDesktopWindowTarget(hud_hwnd, true) } {
            Ok(t) => t,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hud_hwnd); }
                return Err(format!("CreateDesktopWindowTarget: {e}"));
            }
        };

        let init_res = (|| -> Result<(CompositionEffectBrush, VibrancyParams, ContainerVisual, SpriteVisual, SpriteVisual, SpriteVisual), String> {
            let vib = compute_vibrancy_params(dpi, light_theme, accent_rgb);
            let (graph, anim_props) = build_vibrancy_graph(&vib)?;
            let factory = compositor
                .CreateEffectFactoryWithProperties(&graph, &anim_props)
                .map_err(|e| format!("CreateEffectFactoryWithProperties: {e}"))?;
            let effect_brush = factory
                .CreateBrush()
                .map_err(|e| format!("CreateBrush: {e}"))?;
            let host_backdrop = compositor
                .CreateHostBackdropBrush()
                .map_err(|e| format!("CreateHostBackdropBrush: {e}"))?;
            effect_brush
                .SetSourceParameter(&HSTRING::from("Backdrop"), &host_backdrop)
                .map_err(|e| format!("SetSourceParameter: {e}"))?;

            let root = compositor
                .CreateContainerVisual()
                .map_err(|e| format!("CreateContainerVisual: {e}"))?;
            root.SetOpacity(0.0).map_err(|e| format!("root SetOpacity: {e}"))?;

            let shadow_vis = compositor
                .CreateSpriteVisual()
                .map_err(|e| format!("shadow SpriteVisual: {e}"))?;
            let backdrop_vis = compositor
                .CreateSpriteVisual()
                .map_err(|e| format!("backdrop SpriteVisual: {e}"))?;
            backdrop_vis
                .SetBrush(&effect_brush)
                .map_err(|e| format!("backdrop SetBrush: {e}"))?;
            backdrop_vis
                .SetIsVisible(false)
                .map_err(|e| format!("backdrop SetIsVisible: {e}"))?;
            let fg_vis = compositor
                .CreateSpriteVisual()
                .map_err(|e| format!("fg SpriteVisual: {e}"))?;

            let children = root.Children().map_err(|e| format!("root Children: {e}"))?;
            children.InsertAtTop(&shadow_vis).map_err(|e| format!("Insert shadow: {e}"))?;
            children.InsertAtTop(&backdrop_vis).map_err(|e| format!("Insert backdrop: {e}"))?;
            children.InsertAtTop(&fg_vis).map_err(|e| format!("Insert fg: {e}"))?;
            target.SetRoot(&root).map_err(|e| format!("SetRoot: {e}"))?;

            Ok((effect_brush, vib, root, shadow_vis, backdrop_vis, fg_vis))
        })();

        let (effect_brush, last_vibrancy, root, shadow_vis, backdrop_vis, fg_vis) = match init_res {
            Ok(v) => v,
            Err(e) => {
                drop(target);
                unsafe { let _ = DestroyWindow(hud_hwnd); }
                return Err(e);
            }
        };

        Ok(Self {
            hud_hwnd,
            always_on_top,
            dx12,
            effect_brush,
            last_vibrancy,
            last_clip_key: None,
            shadow_key: None,
            shadow_brush: None,
            fg_brush: None,
            shadow_vis,
            backdrop_vis,
            fg_vis,
            root,
            _target: target,
            compositor,
            _dqc: dqc,
        })
    }

    #[inline]
    pub(crate) fn hwnd(&self) -> HWND {
        self.hud_hwnd
    }

    #[inline]
    pub(crate) fn needs_shadow_upload(&self, key: ShadowKey) -> bool {
        self.shadow_key != Some(key) || self.shadow_brush.is_none()
    }

    #[inline]
    pub(crate) fn check_device_ok(&self) -> bool {
        self.dx12.check_device_ok()
    }

    #[inline]
    pub(crate) fn last_upload_ms(&self) -> f64 {
        self.dx12.last_upload_ms()
    }

    fn update_vibrancy_props(&mut self, dpi: u32, light_theme: bool, accent_rgb: [f32; 3]) {
        let next = compute_vibrancy_params(dpi, light_theme, accent_rgb);
        if next == self.last_vibrancy {
            return;
        }
        if let Ok(props) = self.effect_brush.Properties() {
            if (next.blur_px - self.last_vibrancy.blur_px).abs() > 0.05 {
                let _ = props.InsertScalar(&HSTRING::from("Blur.BlurAmount"), next.blur_px);
            }
            if next.lum_color != self.last_vibrancy.lum_color {
                let _ = props.InsertColor(&HSTRING::from("Lum.Color"), next.lum_color);
            }
            if next.tint_color != self.last_vibrancy.tint_color {
                let _ = props.InsertColor(&HSTRING::from("Tint.Color"), next.tint_color);
            }
        }
        self.last_vibrancy = next;
    }

    fn update_clip_and_sizes(
        &mut self,
        w: u32,
        h: u32,
        dpi: u32,
        pill_w_dip: f32,
        is_sleeve: bool,
        d2d: &ID2D1Factory,
    ) -> Result<(), Dx12Error> {
        let key = (w, h, dpi, is_sleeve);
        if self.last_clip_key == Some(key) {
            return Ok(());
        }
        let sz = Vector2 { X: w as f32, Y: h as f32 };
        let _ = self.root.SetSize(sz);
        let _ = self.shadow_vis.SetSize(sz);
        let _ = self.backdrop_vis.SetSize(sz);
        let _ = self.fg_vis.SetSize(sz);

        let geo_src = build_squircle_clip_source(d2d, dpi, pill_w_dip, is_sleeve)
            .map_err(Dx12Error::Other)?;
        let comp_path = CompositionPath::Create(&geo_src)
            .map_err(|e| Dx12Error::Other(format!("CompositionPath::Create: {e}")))?;
        let comp_geom = self
            .compositor
            .CreatePathGeometryWithPath(&comp_path)
            .map_err(|e| Dx12Error::Other(format!("CreatePathGeometryWithPath: {e}")))?;
        let clip = self
            .compositor
            .CreateGeometricClipWithGeometry(&comp_geom)
            .map_err(|e| Dx12Error::Other(format!("CreateGeometricClipWithGeometry: {e}")))?;
        self.backdrop_vis
            .SetClip(&clip)
            .map_err(|e| Dx12Error::Other(format!("backdrop SetClip: {e}")))?;
        self.last_clip_key = Some(key);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn upload_layers(
        &mut self,
        pl: HudPlacement,
        w: u32,
        h: u32,
        dpi: u32,
        is_sleeve: bool,
        light_theme: bool,
        accent_rgb: [f32; 3],
        shadow_pbgra: Option<&[u8]>,
        fg_pbgra: &[u8],
        alpha: u8,
        d2d: &ID2D1Factory,
    ) -> Result<(), Dx12Error> {
        unsafe {
            let z = if self.always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(
                self.hud_hwnd,
                Some(z),
                pl.win_x,
                pl.win_y,
                w as i32,
                h as i32,
                SWP_NOACTIVATE,
            );
        }
        self.update_vibrancy_props(dpi, light_theme, accent_rgb);
        self.update_clip_and_sizes(w, h, dpi, pl.pill_w_dip as f32, is_sleeve, d2d)?;

        let (surf_sh, surf_fg, recreated) = self.dx12.ensure_swap_pair(&self.compositor, w, h)?;
        if recreated || self.shadow_brush.is_none() || self.fg_brush.is_none() {
            let sb = self
                .compositor
                .CreateSurfaceBrushWithSurface(surf_sh)
                .map_err(|e| Dx12Error::Other(format!("shadow SurfaceBrush: {e}")))?;
            let fb = self
                .compositor
                .CreateSurfaceBrushWithSurface(surf_fg)
                .map_err(|e| Dx12Error::Other(format!("fg SurfaceBrush: {e}")))?;
            let _ = self.shadow_vis.SetBrush(&sb);
            let _ = self.fg_vis.SetBrush(&fb);
            self.shadow_brush = Some(sb);
            self.fg_brush = Some(fb);
        }

        if let Some(sh_px) = shadow_pbgra {
            self.dx12.upload_pbgra(false, w, h, sh_px)?;
            self.shadow_key = Some(ShadowKey { w, h, dpi, is_sleeve, light_theme });
        }
        self.dx12.upload_pbgra(true, w, h, fg_pbgra)?;

        let _ = self.backdrop_vis.SetIsVisible(true);
        let _ = self.root.SetOpacity(alpha as f32 / 255.0);
        Ok(())
    }

    #[inline]
    pub(crate) fn apply_alpha_only(&self, alpha: u8) {
        let _ = self.root.SetOpacity(alpha as f32 / 255.0);
    }

    #[inline]
    pub(crate) fn show_noactivate(&self) {
        let _ = self.backdrop_vis.SetIsVisible(true);
        unsafe {
            let _ = ShowWindow(self.hud_hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// Hides HUD and cleanly unbinds DWM surfaces before releasing DX12 swapchains so post-hide
    /// Shared VRAM delta returns to ~0.00 MB (strict DX12 teardown order).
    pub(crate) fn hide_window(&mut self) {
        let _ = self.backdrop_vis.SetIsVisible(false);
        let _ = self.root.SetOpacity(0.0);
        unsafe {
            let _ = ShowWindow(self.hud_hwnd, SW_HIDE);
        }
        let _ = self.shadow_vis.SetBrush(None::<&CompositionBrush>);
        let _ = self.fg_vis.SetBrush(None::<&CompositionBrush>);
        if let Some(b) = self.shadow_brush.take() {
            let _ = b.SetSurface(None::<&ICompositionSurface>);
        }
        if let Some(b) = self.fg_brush.take() {
            let _ = b.SetSurface(None::<&ICompositionSurface>);
        }
        self.dx12.release_swap_pair();
        self.shadow_key = None;
    }

    #[inline]
    pub(crate) fn sync_topmost(&mut self, topmost: bool) {
        self.always_on_top = topmost;
        unsafe {
            let z = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(
                self.hud_hwnd,
                Some(z),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    #[inline]
    pub(crate) fn set_timer(&self, timer_id: usize, ms: u32) {
        unsafe {
            if ms == 0 {
                let _ = KillTimer(Some(self.hud_hwnd), timer_id);
            } else {
                SetTimer(Some(self.hud_hwnd), timer_id, ms, None);
            }
        }
    }
}

impl Drop for HudComp {
    fn drop(&mut self) {
        self.hide_window();
        if !self.hud_hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hud_hwnd);
                self.hud_hwnd = HWND::default();
            }
        }
    }
}
