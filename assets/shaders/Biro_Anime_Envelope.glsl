// SPDX-License-Identifier: MIT
// Biro source-reference anti-halo v20261228-r1.
// Original project shader. Symmetric brightness-only local envelope AFTER
// official CNN passes at MAIN, before libplacebo's final display scaler.
// MAIN-to-MAIN is deliberate: SCALED can be linearized by the default
// sigmoid-upscaling; comparing raw MAIN luma against linear SCALED distorts color.
//!HOOK MAIN
//!BIND HOOKED
//!BIND BIRO_ANIME_SOURCE
//!DESC Biro Anime symmetric source-envelope

float biro_env_luma(vec3 c) {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

vec4 hook() {
    vec4 value = HOOKED_tex(HOOKED_pos);
    // Reference coordinates use the saved source macro so libplacebo
    // maps the original plane correctly after a CNN x2 resize.
    vec2 pt = BIRO_ANIME_SOURCE_pt;
    // pt is unrotated texel size, avoiding rotated NAME_size ambiguity.
    vec2 q = BIRO_ANIME_SOURCE_pos / pt - vec2(0.5);
    vec2 base = (floor(q) + vec2(0.5)) * pt;
    vec2 uvMin = pt * 0.5;
    vec2 uvMax = vec2(1.0) - uvMin;
    float a = biro_env_luma(BIRO_ANIME_SOURCE_tex(clamp(base, uvMin, uvMax)).rgb);
    float b = biro_env_luma(BIRO_ANIME_SOURCE_tex(clamp(base + vec2(pt.x, 0.0), uvMin, uvMax)).rgb);
    float c = biro_env_luma(BIRO_ANIME_SOURCE_tex(clamp(base + vec2(0.0, pt.y), uvMin, uvMax)).rgb);
    float d = biro_env_luma(BIRO_ANIME_SOURCE_tex(clamp(base + pt, uvMin, uvMax)).rgb);
    float lo = min(min(a,b),min(c,d));
    float hi = max(max(a,b),max(c,d));
    float y = biro_env_luma(value.rgb);
    // Two 8-bit code values of fixed slack accommodate quantization; do not
    // alter any in-range CNN response, texture or chroma unnecessarily.
    float bounded = clamp(y, lo - 2.0/255.0, hi + 2.0/255.0);
    return vec4(value.rgb + vec3(bounded - y), value.a);
}
