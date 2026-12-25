//!DESC Personal Cinema Level 2 Lossless Letterbox Bar Purification (0px content crop)
//!HOOK MAIN
//!BIND HOOKED
//!WHEN OUTPUT.w

// Uniforms optionally driven by libmpv glsl-shader-opts (letterbox_top, letterbox_bottom in [0..0.18]).
//!PARAM letterbox_top
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 0.22
0.0

//!PARAM letterbox_bottom
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 0.22
0.0

vec4 hook() {
    vec2 uv = HOOKED_pos;
    vec4 src = HOOKED_tex(uv);
    if (letterbox_top <= 0.001 && letterbox_bottom <= 0.001) {
        return src;
    }
    float feather = HOOKED_pt.y * 1.5;
    float topMask = letterbox_top > 0.001
        ? smoothstep(letterbox_top - feather, letterbox_top + feather, uv.y)
        : 1.0;
    float botEdge = 1.0 - letterbox_bottom;
    float botMask = letterbox_bottom > 0.001
        ? 1.0 - smoothstep(botEdge - feather, botEdge + feather, uv.y)
        : 1.0;
    float keep = min(topMask, botMask);
    return vec4(src.rgb * keep, src.a);
}
