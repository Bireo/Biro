//!DESC Biro Zero-Copy Multi-Box Harmonic Watermark & OCR Ad Eraser
//!HOOK MAIN
//!BIND HOOKED

// Zero-restart live-updatable uniforms via mpv `glsl-shader-opts` (`--vo=gpu-next` / libplacebo).
// Driven by WinRT OCR semantic watermark detection (`ocr_purify.rs`) and manual drag-to-select ROIs.
// Outside active boxes: bit-exact passthrough (0 quality loss, 0 distortion).
// Inside an active box [x0, y0, x1, y1]: exterior 3-tap median border anchors + aspect-aware
// inverse-distance harmonic background reconstruction with smooth 2.5px border feathering.

//!PARAM erase_enabled
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM e0_x0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e0_y0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e0_x1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e0_y1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM e1_x0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e1_y0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e1_x1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e1_y1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM e2_x0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e2_y0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e2_x1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e2_y1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

//!PARAM e3_x0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e3_y0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e3_x1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0
//!PARAM e3_y1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.0

vec3 median3(vec3 a, vec3 b, vec3 c) {
    return max(min(a, b), min(max(a, b), c));
}

bool in_box(vec2 uv, vec4 b) {
    return (b.z > b.x + 0.002) && (b.w > b.y + 0.002)
        && uv.x >= b.x && uv.x <= b.z
        && uv.y >= b.y && uv.y <= b.w;
}

vec3 harmonic_erase_box(vec2 uv, vec3 src, vec4 b) {
    vec2 pad = max(HOOKED_pt * 3.0, vec2(0.003, 0.005));
    float topY = clamp(b.y - pad.y, 0.002, 0.998);
    float botY = clamp(b.w + pad.y, 0.002, 0.998);
    float lftX = clamp(b.x - pad.x, 0.002, 0.998);
    float rgtX = clamp(b.z + pad.x, 0.002, 0.998);

    float dx = max(HOOKED_pt.x * 4.0, (b.z - b.x) * 0.06);
    float dy = max(HOOKED_pt.y * 4.0, (b.w - b.y) * 0.14);

    // 3-tap median along each clean exterior border suppresses stray watermark halos/glow
    vec3 cTop = median3(
        HOOKED_tex(vec2(clamp(uv.x - dx, 0.002, 0.998), topY)).rgb,
        HOOKED_tex(vec2(uv.x, topY)).rgb,
        HOOKED_tex(vec2(clamp(uv.x + dx, 0.002, 0.998), topY)).rgb
    );
    vec3 cBot = median3(
        HOOKED_tex(vec2(clamp(uv.x - dx, 0.002, 0.998), botY)).rgb,
        HOOKED_tex(vec2(uv.x, botY)).rgb,
        HOOKED_tex(vec2(clamp(uv.x + dx, 0.002, 0.998), botY)).rgb
    );
    vec3 cLft = median3(
        HOOKED_tex(vec2(lftX, clamp(uv.y - dy, 0.002, 0.998))).rgb,
        HOOKED_tex(vec2(lftX, uv.y)).rgb,
        HOOKED_tex(vec2(lftX, clamp(uv.y + dy, 0.002, 0.998))).rgb
    );
    vec3 cRgt = median3(
        HOOKED_tex(vec2(rgtX, clamp(uv.y - dy, 0.002, 0.998))).rgb,
        HOOKED_tex(vec2(rgtX, uv.y)).rgb,
        HOOKED_tex(vec2(rgtX, clamp(uv.y + dy, 0.002, 0.998))).rgb
    );

    float bw = max(0.004, b.z - b.x);
    float bh = max(0.004, b.w - b.y);
    float dT = max(0.001, (uv.y - b.y) / bh);
    float dB = max(0.001, (b.w - uv.y) / bh);
    float dL = max(0.001, (uv.x - b.x) / bw);
    float dR = max(0.001, (b.z - uv.x) / bw);

    // For wide horizontal text banners (bw > bh), weight top/bottom anchors strongly
    float aspectH = clamp(bw / max(bh, 0.004), 0.5, 4.0);
    float wT = (b.y > 0.004 ? aspectH : 0.05) / (dT * dT + 0.015);
    float wB = (b.w < 0.996 ? aspectH : 0.05) / (dB * dB + 0.015);
    float wL = (b.x > 0.004 ? 1.0 : 0.05) / (dL * dL + 0.025);
    float wR = (b.z < 0.996 ? 1.0 : 0.05) / (dR * dR + 0.025);

    vec3 fill = (cTop * wT + cBot * wB + cLft * wL + cRgt * wR) / max(wT + wB + wL + wR, 1e-4);

    // Smooth 2.5px border feathering so reconstructed patch blends invisibly into background
    vec2 feather = min(HOOKED_pt * 2.5, vec2(bw, bh) * 0.25);
    float mx = smoothstep(b.x, b.x + feather.x, uv.x) * (1.0 - smoothstep(b.z - feather.x, b.z, uv.x));
    float my = smoothstep(b.y, b.y + feather.y, uv.y) * (1.0 - smoothstep(b.w - feather.y, b.w, uv.y));
    float mask = clamp(mx * my, 0.0, 1.0);
    return mix(src, fill, mask);
}

vec4 hook() {
    vec2 uv = HOOKED_pos;
    vec4 src = HOOKED_tex(uv);
    if (erase_enabled < 0.5) {
        return src;
    }

    vec4 b0 = vec4(e0_x0, e0_y0, e0_x1, e0_y1);
    if (in_box(uv, b0)) {
        return vec4(harmonic_erase_box(uv, src.rgb, b0), src.a);
    }
    vec4 b1 = vec4(e1_x0, e1_y0, e1_x1, e1_y1);
    if (in_box(uv, b1)) {
        return vec4(harmonic_erase_box(uv, src.rgb, b1), src.a);
    }
    vec4 b2 = vec4(e2_x0, e2_y0, e2_x1, e2_y1);
    if (in_box(uv, b2)) {
        return vec4(harmonic_erase_box(uv, src.rgb, b2), src.a);
    }
    vec4 b3 = vec4(e3_x0, e3_y0, e3_x1, e3_y1);
    if (in_box(uv, b3)) {
        return vec4(harmonic_erase_box(uv, src.rgb, b3), src.a);
    }
    return src;
}
