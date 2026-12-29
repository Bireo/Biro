//!HOOK MAIN
//!BIND HOOKED
//!SAVE BIRO_SPLIT_ORIG
//!WIDTH HOOKED.w
//!HEIGHT HOOKED.h
//!COMPONENTS 4
//!DESC Personal Cinema Split-Screen Original Frame Capture

vec4 hook() {
    return HOOKED_texOff(0);
}

//!HOOK OUTPUT
//!BIND HOOKED
//!BIND BIRO_SPLIT_ORIG
//!DESC Personal Cinema Real-Time Split-Screen Compare (Left Original / Right Enhanced)

//!PARAM split_pos
//!TYPE float
//!MINIMUM 0.05
//!MAXIMUM 0.95
0.5

vec4 hook() {
    vec4 enhanced = HOOKED_texOff(0);
    float px = 1.0 / max(HOOKED_size.x, 1.0);
    float dist = abs(HOOKED_pos.x - split_pos);
    if (dist < px * 1.25) {
        return mix(enhanced, vec4(1.0, 1.0, 1.0, 1.0), 0.78);
    }
    if (HOOKED_pos.x < split_pos) {
        return BIRO_SPLIT_ORIG_tex(HOOKED_pos);
    }
    return enhanced;
}
