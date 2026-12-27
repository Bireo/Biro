//!DESC Biro Zero-Copy Physical Inverse Alpha Deblend Watermark Purification
//!HOOK MAIN
//!BIND HOOKED

// Zero-restart live-updatable uniforms via mpv `glsl-shader-opts` (`--vo=gpu-next` / libplacebo).
// When calibrated by `alpha_deblend.rs`, feed solved `roi`, `mean_alpha`, and `mean_w_rgb`
// directly into these `//!PARAM` uniforms for zero-copy, zero-flicker GPU-resident deblending.
//
// Future Texture-Matte Extension Note:
//   To upgrade from scalar (wm_alpha, W) to per-pixel RGBA matte LUT without modifying mpv,
//   materialize a runtime hook appending a `//!TEXTURE wm_matte` block from `<stem>_matte.png`
//   (RGB = W(x,y), A = alpha(x,y)) and swap `effAlpha` / `W` to sample `wm_matte_tex(roi_uv)`.

//!PARAM wm_enabled
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM wm_x0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM wm_y0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM wm_x1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM wm_y1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM wm_alpha
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 0.78
0.0

//!PARAM wm_wr
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
1.0

//!PARAM wm_wg
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
1.0

//!PARAM wm_wb
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
1.0

//!PARAM wm_feather
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 16.0
2.0

//!PARAM protect_bottom_subs
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
1.0

vec4 hook() {
    vec2 uv = HOOKED_pos;
    vec4 src = HOOKED_tex(uv);

    // Fast bit-exact bypass when disabled, invalid ROI, or inside protected bottom subtitle zone.
    if (wm_enabled < 0.5 || wm_alpha <= 0.005) {
        return src;
    }
    if (wm_x1 <= wm_x0 + 0.002 || wm_y1 <= wm_y0 + 0.002) {
        return src;
    }
    if (protect_bottom_subs > 0.5 && uv.y >= 0.76) {
        return src;
    }
    // Bit-exact passthrough outside ROI (zero damage to non-watermark picture area).
    if (uv.x < wm_x0 || uv.x > wm_x1 || uv.y < wm_y0 || uv.y > wm_y1) {
        return src;
    }

    float a = clamp(wm_alpha, 0.0, 0.78);
    vec3 W = clamp(vec3(wm_wr, wm_wg, wm_wb), 0.0, 1.0);

    // Smooth ROI edge feathering in pixel units (clamped to ROI half-size for tiny boxes).
    vec2 roiSize = vec2(wm_x1 - wm_x0, wm_y1 - wm_y0);
    vec2 feather = min(max(vec2(wm_feather) * HOOKED_pt, HOOKED_pt * 0.5), roiSize * 0.45);
    float maskX = smoothstep(wm_x0, wm_x0 + feather.x, uv.x)
                * (1.0 - smoothstep(wm_x1 - feather.x, wm_x1, uv.x));
    float maskY = smoothstep(wm_y0, wm_y0 + feather.y, uv.y)
                * (1.0 - smoothstep(wm_y1 - feather.y, wm_y1, uv.y));
    float roiMask = clamp(maskX * maskY, 0.0, 1.0);
    if (roiMask <= 1e-4) {
        return src;
    }

    // Physical compositing feasibility gate:
    // For I = (1 - a) * B + a * W with B in [0, 1], every channel satisfies
    // a * W <= I <= (1 - a) + a * W. Clean pixels outside this band taper smoothly to 0.
    vec3 minFeasible = a * W;
    vec3 maxFeasible = vec3(1.0 - a) + a * W;
    vec3 violation = max(minFeasible - src.rgb, vec3(0.0)) + max(src.rgb - maxFeasible, vec3(0.0));
    float maxViolation = max(violation.r, max(violation.g, violation.b));
    float feasGate = 1.0 - smoothstep(0.015, 0.14, maxViolation);

    // High-confidence stroke & luma-affinity gate so strokes get full inverse recovery
    // without amplifying flat background noise.
    vec2 step2 = HOOKED_pt * 2.0;
    vec3 nb = 0.25 * (
        HOOKED_tex(uv - vec2(step2.x, 0.0)).rgb +
        HOOKED_tex(uv + vec2(step2.x, 0.0)).rgb +
        HOOKED_tex(uv - vec2(0.0, step2.y)).rgb +
        HOOKED_tex(uv + vec2(0.0, step2.y)).rgb
    );
    float lumaC = dot(src.rgb, vec3(0.2126, 0.7152, 0.0722));
    float lumaN = dot(nb, vec3(0.2126, 0.7152, 0.0722));
    float strokeSignal = abs(lumaC - lumaN) + length(src.rgb - nb) * 0.35;
    float strokeGate = smoothstep(0.03, 0.16, strokeSignal);
    float colorAffinity = 1.0 - smoothstep(0.32, 0.92, length(src.rgb - W));
    float confGate = feasGate * mix(0.72, 1.0, max(strokeGate, colorAffinity));

    float effAlpha = clamp(a * roiMask * confGate, 0.0, 0.78);
    if (effAlpha <= 1e-4) {
        return src;
    }

    // Exact inverse physical alpha compositing: B = clamp((I - alpha * W) / max(1 - alpha, 0.22), 0, 1)
    vec3 restored = clamp((src.rgb - effAlpha * W) / max(1.0 - effAlpha, 0.22), 0.0, 1.0);
    return vec4(restored, src.a);
}
