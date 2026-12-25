//! Standalone WGSL shader loader (Stage 2B: 4 finishes, linear-light mip blit, R16Float fluid, plinth).

use crate::config::FinishKind;

const COMMON_WGSL: &str = include_str!("common.wgsl");
const BAKE_BODY: &str = include_str!("bake.wgsl");
const BLIT_MIP_BODY: &str = include_str!("blit_mip.wgsl");
const FLUID_BODY: &str = include_str!("fluid.wgsl");
const SHADOW_BODY: &str = include_str!("shadow.wgsl");
const PLINTH_BODY: &str = include_str!("plinth.wgsl");
const DISC_BODY: &str = include_str!("disc.wgsl");
const DISC_LIQUID_BLOCK: &str = include_str!("disc_liquid.wgsl");
const DISC_HOLO_BLOCK: &str = include_str!("disc_holo.wgsl");
const DISC_PEARL_BLOCK: &str = include_str!("disc_pearl.wgsl");
const TONEARM_BODY: &str = include_str!("tonearm.wgsl");

pub fn bake_wgsl() -> String {
    format!("{COMMON_WGSL}\n{BAKE_BODY}")
}

pub fn blit_mip_wgsl() -> String {
    format!("{COMMON_WGSL}\n{BLIT_MIP_BODY}")
}

pub fn fluid_wgsl() -> String {
    format!("{COMMON_WGSL}\n{FLUID_BODY}")
}

pub fn shadow_wgsl() -> String {
    format!("{COMMON_WGSL}\n{SHADOW_BODY}")
}

pub fn plinth_wgsl() -> String {
    format!("{COMMON_WGSL}\n{PLINTH_BODY}")
}

pub fn disc_wgsl(finish: FinishKind) -> String {
    let liq_sample = if finish == FinishKind::Liquid {
        r#"
  let cavity = smoothstep(LABEL_R + 0.022, LABEL_R + 0.052, r) *
               (1.0 - smoothstep(DISC_R - 0.048, DISC_R - 0.020, r));
  var f0 = 0.0;
  var liq_grad = vec2<f32>(0.0);
  if (cavity > 0.002) {
    let f_uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    let fe = 0.018;
    f0 = textureSampleLevel(tex_fluid, samp, f_uv, 0.0).r;
    let fx = textureSampleLevel(tex_fluid, samp, f_uv + vec2<f32>(fe, 0.0), 0.0).r;
    let fy = textureSampleLevel(tex_fluid, samp, f_uv + vec2<f32>(0.0, -fe), 0.0).r;
    liq_grad = vec2<f32>(fx - f0, fy - f0);
  }
  let sample_uv = clamp(uv_rot + vec2<f32>(liq_grad.x, -liq_grad.y) * 0.026 * cavity, vec2<f32>(0.002), vec2<f32>(0.998));
  var baked = textureSampleLevel(tex_albedo, samp, sample_uv, 0.0);
  let g_info = textureSampleLevel(tex_groove, samp, sample_uv, 0.0);
"#
    } else {
        r#"
  var baked = textureSample(tex_albedo, samp, uv_rot);
  let g_info = textureSample(tex_groove, samp, uv_rot);
"#
    };
    let finish_block = match finish {
        FinishKind::Classic => "",
        FinishKind::Liquid => DISC_LIQUID_BLOCK,
        FinishKind::Holo => DISC_HOLO_BLOCK,
        FinishKind::Pearl => DISC_PEARL_BLOCK,
    };
    let (rim_mix, bow_mul, sat_mul) = match finish {
        FinishKind::Classic => ("0.16", "0.70", "0.52"),
        FinishKind::Liquid => ("0.26", "0.68", "0.40"),
        FinishKind::Holo => ("0.32", "0.58", "0.36"),
        FinishKind::Pearl => ("0.45", "0.38", "0.36"),
    };
    let body = DISC_BODY
        .replace("/*__SAMPLE_BLOCK__*/", liq_sample)
        .replace("/*__FINISH_BLOCK__*/", finish_block)
        .replace("__RIM_MIX__", rim_mix)
        .replace("__BOW_MUL__", bow_mul)
        .replace("__SAT_MUL__", sat_mul);
    format!("{COMMON_WGSL}\n{body}")
}

pub fn tonearm_wgsl() -> String {
    format!("{COMMON_WGSL}\n{TONEARM_BODY}")
}
