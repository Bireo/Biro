//!HOOK OUTPUT
//!BIND HOOKED
//!DESC Personal Cinema Real-Time Split-Screen Compare Overlay Divider (0.05..0.95)

//!PARAM split_pos
//!TYPE float
//!MINIMUM 0.05
//!MAXIMUM 0.95
0.5

// Note: Actual before/after split compares MAIN (original decoded frame captured via SAVE)
// against OUTPUT (post-shader/post-LUT frame). This lightweight divider draws a subtle
// 1px Cinema hairline at split_pos so the UI drag handle stays pixel-aligned.
vec4 hook() {
    vec4 color = HOOKED_texOff(0);
    float px = 1.0 / HOOKED_size.x;
    float dist = abs(HOOKED_pos.x - split_pos);
    if (dist < px * 1.25) {
        return mix(color, vec4(1.0, 1.0, 1.0, 1.0), 0.72);
    }
    return color;
}
