//!DESC [DEPRECATED] Bit-Exact Passthrough Stub (replaced by alpha_deblend_purify.glsl)
//!HOOK MAIN
//!BIND HOOKED

// DEPRECATED (v2.2): The legacy single-frame +/-5px vertical blur has been retired.
// Kept temporarily as a zero-cost bit-exact passthrough so legacy `core-player/src/mpv_profile.rs`
// references and unit tests remain green until merge-phase cleanup removes it.

vec4 hook() {
    return HOOKED_tex(HOOKED_pos);
}
