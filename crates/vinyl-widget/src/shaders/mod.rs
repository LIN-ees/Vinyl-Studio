//! Pure shader loader for standalone WGSL modules (zero functional change from Stage 2A).
//! Note on Y-axis: NDC is Y-up (+1 top). Top-down RGBA images & baked MRT textures have v=0 at top,
//! so world/local Y-up maps to texture UV via `vec2(x * 0.5 + 0.5, 0.5 - y * 0.5)`.

const COMMON_WGSL: &str = include_str!("common.wgsl");
const BAKE_BODY: &str = include_str!("bake.wgsl");
const SHADOW_BODY: &str = include_str!("shadow.wgsl");
const DISC_BODY: &str = include_str!("disc.wgsl");
const DISC_HOLO_BLOCK: &str = include_str!("disc_holo.wgsl");
const TONEARM_BODY: &str = include_str!("tonearm.wgsl");

pub fn bake_wgsl() -> String {
    format!("{COMMON_WGSL}\n{BAKE_BODY}")
}

pub fn shadow_wgsl() -> String {
    format!("{COMMON_WGSL}\n{SHADOW_BODY}")
}

pub fn disc_wgsl(is_holo: bool) -> String {
    let holo_block = if is_holo { DISC_HOLO_BLOCK } else { "" };
    let rim_mix = if is_holo { "0.32" } else { "0.16" };
    let bow_mul = if is_holo { "0.58" } else { "0.70" };
    let sat_mul = if is_holo { "0.36" } else { "0.52" };
    let body = DISC_BODY
        .replace("/*__HOLO_BLOCK__*/", holo_block)
        .replace("__RIM_MIX__", rim_mix)
        .replace("__BOW_MUL__", bow_mul)
        .replace("__SAT_MUL__", sat_mul);
    format!("{COMMON_WGSL}\n{body}")
}

pub fn tonearm_wgsl() -> String {
    format!("{COMMON_WGSL}\n{TONEARM_BODY}")
}
