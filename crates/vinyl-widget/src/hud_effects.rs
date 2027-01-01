//! Stateless WinRT/COM Vibrancy effect graph, G2 Squircle geometry interop bridge,
//! optical parameter mapping, and 4-condition OS eligibility checks (fully offline-testable in CI).

use std::cell::RefCell;

use windows::core::{implement, s, w, GUID, HSTRING, IInspectable, Interface, PCWSTR, Result as WinResult};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
};
use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::UI::Color;
use windows::UI::Composition::CompositionEffectSourceParameter;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BLEND_MODE_COLOR, D2D1_BORDER_MODE_HARD, D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Blend, CLSID_D2D1Composite, CLSID_D2D1Flood, CLSID_D2D1GaussianBlur,
    CLSID_D2D1Saturation, ID2D1Factory, ID2D1Geometry, D2D1_BLEND_PROP_MODE,
    D2D1_COMPOSITE_PROP_MODE, D2D1_FLOOD_PROP_COLOR, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
    D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_SATURATION_PROP_SATURATION,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGeometrySource2DInterop, IGeometrySource2DInterop_Impl, IGraphicsEffectD2D1Interop,
    IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
    GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows_collections::IIterable;

use crate::hud_glass::{
    build_squircle_path_steps, SLEEVE_HUD_RADIUS, SQUIRCLE_N, TURNTABLE_HUD_RADIUS,
};
use crate::hud_render::{HUD_PILL_H, HUD_SHADOW_PAD};

/// Minimum Windows 10 build supporting `CompositionGeometricClip` (1809).
pub const MIN_COMP_OS_BUILD: u32 = 17763;
pub const HUD_BLUR_SIGMA_DIP: f32 = 22.0;
pub const HUD_CLIP_INSET_PX: f32 = 0.35;
pub const HUD_CLIP_CORNER_STEPS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VibrancyParams {
    pub blur_px: f32,
    pub saturation: f32,
    pub lum_color: Color,
    pub tint_color: Color,
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn color_to_f32x4(c: Color) -> [f32; 4] {
    [
        c.R as f32 / 255.0,
        c.G as f32 / 255.0,
        c.B as f32 / 255.0,
        c.A as f32 / 255.0,
    ]
}

/// Computes DPI-scaled optical parameters for the 4-step Vibrancy effect graph:
/// - Dark: smoked glass (`75%` tint `#14161D` + `84%` luminosity `#1D202A`, `sat = 1.40`).
/// - Light: warm frosted pearl (`81%` tint `#FAF8F5` + `86%` luminosity `#F7F5F1`, `sat = 1.45`).
pub fn compute_vibrancy_params(dpi: u32, light_theme: bool, accent_rgb: [f32; 3]) -> VibrancyParams {
    let scale = dpi.max(96) as f32 / 96.0;
    let ar = accent_rgb[0].clamp(0.0, 1.0);
    let ag = accent_rgb[1].clamp(0.0, 1.0);
    let ab = accent_rgb[2].clamp(0.0, 1.0);
    if light_theme {
        let k = 0.035f32;
        VibrancyParams {
            blur_px: HUD_BLUR_SIGMA_DIP * scale,
            saturation: 1.45,
            lum_color: Color { A: 219, R: 247, G: 245, B: 241 },
            tint_color: Color {
                A: 207, // 81.2% (inside 78%..=84% frosted pearl band)
                R: to_u8(0.980 * (1.0 - k) + ar * k),
                G: to_u8(0.973 * (1.0 - k) + ag * k),
                B: to_u8(0.961 * (1.0 - k) + ab * k),
            },
        }
    } else {
        let k = 0.045f32;
        VibrancyParams {
            blur_px: HUD_BLUR_SIGMA_DIP * scale,
            saturation: 1.40,
            lum_color: Color { A: 214, R: 29, G: 32, B: 42 },
            tint_color: Color {
                A: 191, // 74.9% (inside 72%..=78% smoked glass band)
                R: to_u8(0.078 * (1.0 - k) + ar * k),
                G: to_u8(0.086 * (1.0 - k) + ag * k),
                B: to_u8(0.114 * (1.0 - k) + ab * k),
            },
        }
    }
}

pub fn env_backdrop_disabled(val: Option<&str>) -> bool {
    matches!(
        val.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("off") | Some("0") | Some("false")
    )
}

/// 4-condition eligibility check with absolute `VINYL_HUD_BACKDROP=off` veto.
pub fn should_use_composition(
    os_build: u32,
    transparency_enabled: bool,
    high_contrast: bool,
    env_val: Option<&str>,
) -> bool {
    if env_backdrop_disabled(env_val) {
        return false;
    }
    os_build >= MIN_COMP_OS_BUILD && transparency_enabled && !high_contrast
}

#[repr(C)]
struct OsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

type FnRtlGetVersion = unsafe extern "system" fn(*mut OsVersionInfoW) -> i32;

pub fn read_windows_build_number() -> u32 {
    unsafe {
        let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
            return 0;
        };
        let Some(proc) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
            return 0;
        };
        let func: FnRtlGetVersion = std::mem::transmute(proc);
        let mut info = OsVersionInfoW {
            dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
            dw_major_version: 0,
            dw_minor_version: 0,
            dw_build_number: 0,
            dw_platform_id: 0,
            sz_csd_version: [0u16; 128],
        };
        if func(&mut info) == 0 {
            info.dw_build_number
        } else {
            0
        }
    }
}

pub fn is_high_contrast_enabled() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

pub fn should_use_composition_live() -> bool {
    let env_val = std::env::var("VINYL_HUD_BACKDROP").ok();
    should_use_composition(
        read_windows_build_number(),
        crate::win32_shell::is_transparency_enabled(),
        is_high_contrast_enabled(),
        env_val.as_deref(),
    )
}

#[derive(Clone)]
enum PropVal {
    Float(f32),
    U32(u32),
    Color4([f32; 4]),
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct D2D1EffectNode {
    name: RefCell<HSTRING>,
    clsid: GUID,
    props: Vec<(u32, Option<&'static str>, PropVal, GRAPHICS_EFFECT_PROPERTY_MAPPING)>,
    sources: Vec<IGraphicsEffectSource>,
}

impl IGraphicsEffectSource_Impl for D2D1EffectNode_Impl {}

impl IGraphicsEffect_Impl for D2D1EffectNode_Impl {
    fn Name(&self) -> WinResult<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> WinResult<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for D2D1EffectNode_Impl {
    fn GetEffectId(&self) -> WinResult<GUID> {
        Ok(self.clsid)
    }
    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> WinResult<()> {
        let req = unsafe { name.to_string().unwrap_or_default() };
        for (prop_idx, prop_name, _, map) in &self.props {
            if let Some(n) = prop_name {
                if req.eq_ignore_ascii_case(n) {
                    unsafe {
                        *index = *prop_idx;
                        *mapping = *map;
                    }
                    return Ok(());
                }
            }
        }
        Err(windows::core::Error::from(E_INVALIDARG))
    }
    fn GetPropertyCount(&self) -> WinResult<u32> {
        Ok(self.props.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
        let (_, _, val, _) = self
            .props
            .iter()
            .find(|(idx, _, _, _)| *idx == index)
            .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        let insp: IInspectable = match val {
            PropVal::Float(f) => PropertyValue::CreateSingle(*f)?,
            PropVal::U32(u) => PropertyValue::CreateUInt32(*u)?,
            PropVal::Color4(c) => PropertyValue::CreateSingleArray(c)?,
        };
        insp.cast()
    }
    fn GetSource(&self, index: u32) -> WinResult<IGraphicsEffectSource> {
        self.sources
            .get(index as usize)
            .cloned()
            .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))
    }
    fn GetSourceCount(&self) -> WinResult<u32> {
        Ok(self.sources.len() as u32)
    }
}

/// Builds the 4-step Vibrancy effect graph:
/// `HostBackdrop -> GaussianBlur(HARD) -> Saturation -> Blend(COLOR [dwmcore Luminosity], [sat, Lum]) -> Composite(SOURCE_OVER, [lum_blend, Tint])`.
pub fn build_vibrancy_graph(params: &VibrancyParams) -> Result<(IGraphicsEffect, IIterable<HSTRING>), String> {
    let src_param: IGraphicsEffectSource =
        CompositionEffectSourceParameter::Create(&HSTRING::from("Backdrop"))
            .map_err(|e| format!("SourceParameter: {e}"))?
            .cast()
            .map_err(|e| format!("cast SourceParameter: {e}"))?;

    let blur: IGraphicsEffectSource = IGraphicsEffect::from(D2D1EffectNode {
        name: RefCell::new(HSTRING::from("Blur")),
        clsid: CLSID_D2D1GaussianBlur,
        props: vec![
            (
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                Some("BlurAmount"),
                PropVal::Float(params.blur_px),
                GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
            ),
            (
                D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
                None,
                PropVal::U32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32),
                GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
            ),
            (
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                None,
                PropVal::U32(D2D1_BORDER_MODE_HARD.0 as u32),
                GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
            ),
        ],
        sources: vec![src_param],
    })
    .cast()
    .map_err(|e| format!("cast Blur: {e}"))?;

    let sat: IGraphicsEffectSource = IGraphicsEffect::from(D2D1EffectNode {
        name: RefCell::new(HSTRING::from("Sat")),
        clsid: CLSID_D2D1Saturation,
        props: vec![(
            D2D1_SATURATION_PROP_SATURATION.0 as u32,
            None,
            PropVal::Float(params.saturation),
            GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
        )],
        sources: vec![blur],
    })
    .cast()
    .map_err(|e| format!("cast Sat: {e}"))?;

    let lum_flood: IGraphicsEffectSource = IGraphicsEffect::from(D2D1EffectNode {
        name: RefCell::new(HSTRING::from("Lum")),
        clsid: CLSID_D2D1Flood,
        props: vec![(
            D2D1_FLOOD_PROP_COLOR.0 as u32,
            Some("Color"),
            PropVal::Color4(color_to_f32x4(params.lum_color)),
            GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4,
        )],
        sources: vec![],
    })
    .cast()
    .map_err(|e| format!("cast Lum: {e}"))?;

    // Input 0 = saturated blurred backdrop, Input 1 = Luminosity color source.
    // `dwmcore.dll` swaps `COLOR`/`LUMINOSITY` blend semantics in Composition effect graphs
    // (same quirk handled by WinUI `AcrylicBrush`); `D2D1_BLEND_MODE_COLOR` keeps backdrop
    // hue/saturation while applying `lum_flood`'s luminosity floor/ceiling.
    // Applies consistently across Windows 10 1809+ (Build 17763+) and Windows 11.
    let lum_blend: IGraphicsEffectSource = IGraphicsEffect::from(D2D1EffectNode {
        name: RefCell::new(HSTRING::from("LumBlend")),
        clsid: CLSID_D2D1Blend,
        props: vec![(
            D2D1_BLEND_PROP_MODE.0 as u32,
            None,
            PropVal::U32(D2D1_BLEND_MODE_COLOR.0 as u32),
            GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
        )],
        sources: vec![sat, lum_flood],
    })
    .cast()
    .map_err(|e| format!("cast LumBlend: {e}"))?;

    let tint_flood: IGraphicsEffectSource = IGraphicsEffect::from(D2D1EffectNode {
        name: RefCell::new(HSTRING::from("Tint")),
        clsid: CLSID_D2D1Flood,
        props: vec![(
            D2D1_FLOOD_PROP_COLOR.0 as u32,
            Some("Color"),
            PropVal::Color4(color_to_f32x4(params.tint_color)),
            GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4,
        )],
        sources: vec![],
    })
    .cast()
    .map_err(|e| format!("cast Tint: {e}"))?;

    // Input 0 = Destination (lum_blend), Input 1 = Source (tint_flood) for SOURCE_OVER.
    let graph: IGraphicsEffect = D2D1EffectNode {
        name: RefCell::new(HSTRING::from("Final")),
        clsid: CLSID_D2D1Composite,
        props: vec![(
            D2D1_COMPOSITE_PROP_MODE.0 as u32,
            None,
            PropVal::U32(D2D1_COMPOSITE_MODE_SOURCE_OVER.0 as u32),
            GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
        )],
        sources: vec![lum_blend, tint_flood],
    }
    .into();

    let anim_props = IIterable::<HSTRING>::from(vec![
        HSTRING::from("Blur.BlurAmount"),
        HSTRING::from("Lum.Color"),
        HSTRING::from("Tint.Color"),
    ]);
    Ok((graph, anim_props))
}

#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct SquircleGeoSource {
    geom: ID2D1Geometry,
}

impl IGeometrySource2D_Impl for SquircleGeoSource_Impl {}

impl IGeometrySource2DInterop_Impl for SquircleGeoSource_Impl {
    fn GetGeometry(&self) -> WinResult<ID2D1Geometry> {
        Ok(self.geom.clone())
    }
    fn TryGetGeometryUsingFactory(
        &self,
        _factory: windows::core::Ref<ID2D1Factory>,
    ) -> WinResult<ID2D1Geometry> {
        Ok(self.geom.clone())
    }
}

/// Builds a 20-segment/corner `n = 3.6` squircle geometry inset by `0.35 px` to prevent
/// sub-pixel seams against the software D2D `foreground_visual` dual prism rims.
pub fn build_squircle_clip_source(
    d2d: &ID2D1Factory,
    dpi: u32,
    pill_w_dip: f32,
    is_sleeve: bool,
) -> Result<IGeometrySource2D, String> {
    let scale = dpi.max(96) as f32 / 96.0;
    let pad_px = HUD_SHADOW_PAD * scale;
    let clip_rect = D2D_RECT_F {
        left: pad_px + HUD_CLIP_INSET_PX,
        top: pad_px + HUD_CLIP_INSET_PX,
        right: pad_px + pill_w_dip * scale - HUD_CLIP_INSET_PX,
        bottom: pad_px + HUD_PILL_H * scale - HUD_CLIP_INSET_PX,
    };
    let corner_r = (if is_sleeve { SLEEVE_HUD_RADIUS } else { TURNTABLE_HUD_RADIUS }) * scale;
    let path = build_squircle_path_steps(d2d, clip_rect, corner_r, SQUIRCLE_N, HUD_CLIP_CORNER_STEPS)
        .ok_or_else(|| "build_squircle_path_steps failed".to_string())?;
    let geom: ID2D1Geometry = path.cast().map_err(|e| format!("cast ID2D1Geometry: {e}"))?;
    Ok(SquircleGeoSource { geom }.into())
}
