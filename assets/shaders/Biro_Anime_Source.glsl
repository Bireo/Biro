// SPDX-License-Identifier: MIT
// Biro source-reference anti-halo v20261228-r1.
// Original project shader. No third-party model weights or official shader modifications.
// Capture source RGB before the official Anime4K CNN passes, at the same MAIN
// stage used by the later envelope. Preserve the encoded source transfer.
//!HOOK MAIN
//!BIND HOOKED
//!SAVE BIRO_ANIME_SOURCE
//!WIDTH HOOKED.w
//!HEIGHT HOOKED.h
//!COMPONENTS 4
//!DESC Biro Anime source-reference

vec4 hook() {
    return HOOKED_tex(HOOKED_pos);
}
