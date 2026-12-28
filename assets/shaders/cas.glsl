//!PARAM sharpness
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.65

//!PARAM noise_suppression
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
0.55

//!HOOK SCALED
//!BIND HOOKED
//!DESC Biro CAS (bounded noise-gated contrast sharpening)

vec3 toLinear(vec3 c) {
    return pow(max(c, vec3(0.0)), vec3(2.2));
}

vec3 toGamma(vec3 c) {
    return pow(max(c, vec3(0.0)), vec3(1.0 / 2.2));
}

float luma709(vec3 c) {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

vec4 hook() {
    // 3x3 neighborhood around current texel (e) converted to linear light
    vec3 a = toLinear(HOOKED_texOff(vec2(-1.0, -1.0)).rgb);
    vec3 b = toLinear(HOOKED_texOff(vec2( 0.0, -1.0)).rgb);
    vec3 c = toLinear(HOOKED_texOff(vec2( 1.0, -1.0)).rgb);
    vec3 d = toLinear(HOOKED_texOff(vec2(-1.0,  0.0)).rgb);
    vec4 center = HOOKED_texOff(vec2( 0.0,  0.0));
    vec3 e = toLinear(center.rgb);
    vec3 f = toLinear(HOOKED_texOff(vec2( 1.0,  0.0)).rgb);
    vec3 g = toLinear(HOOKED_texOff(vec2(-1.0,  1.0)).rgb);
    vec3 h = toLinear(HOOKED_texOff(vec2( 0.0,  1.0)).rgb);
    vec3 i = toLinear(HOOKED_texOff(vec2( 1.0,  1.0)).rgb);

    // Local high-frequency noise suppression (mirrors FSR RCAS nz gating to avoid amplifying compression artifacts)
    float bL = luma709(b);
    float dL = luma709(d);
    float eL = luma709(e);
    float fL = luma709(f);
    float hL = luma709(h);
    float nz = 0.25 * (bL + dL + fL + hL) - eL;
    float maxL = max(max(bL, dL), max(eL, max(fL, hL)));
    float minL = min(min(bL, dL), min(eL, min(fL, hL)));
    float nzNorm = clamp(abs(nz) / max(maxL - minL, 1e-4), 0.0, 1.0);
    float nzFactor = 1.0 - clamp(noise_suppression, 0.0, 1.0) * nzNorm;

    // Soft min and max (cross + full 3x3 average to suppress ringing on high-contrast edges)
    vec3 mnRGB = min(min(min(d, e), min(f, b)), h);
    vec3 mnRGB2 = min(mnRGB, min(min(a, c), min(g, i)));
    mnRGB += mnRGB2;

    vec3 mxRGB = max(max(max(d, e), max(f, b)), h);
    vec3 mxRGB2 = max(mxRGB, max(max(a, c), max(g, i)));
    mxRGB += mxRGB2;

    // Smooth minimum distance to signal limit divided by smooth max
    vec3 rcpMRGB = 1.0 / max(mxRGB, vec3(1e-5));
    vec3 ampRGB = clamp(min(mnRGB, 2.0 - mxRGB) * rcpMRGB, 0.0, 1.0);
    ampRGB = sqrt(ampRGB);

    // Adaptive sharpening weight controlled by sharpness in [0.0, 1.0] and gated by nzFactor
    float peak = -1.0 / mix(8.0, 5.0, clamp(sharpness, 0.0, 1.0));
    vec3 wRGB = ampRGB * peak * nzFactor;
    vec3 rcpWeightRGB = 1.0 / (1.0 + 4.0 * wRGB);

    // 5-tap edge-adaptive sharpening kernel in linear light, then encode back to gamma space
    vec3 proposed = toGamma(clamp(((b + d + f + h) * wRGB + e) * rcpWeightRGB, 0.0, 1.0));
    vec3 lo = min(center.rgb, min(min(toGamma(b),toGamma(d)),min(toGamma(f),toGamma(h))));
    vec3 hi = max(center.rgb, max(max(toGamma(b),toGamma(d)),max(toGamma(f),toGamma(h))));
    float contrast = luma709(hi-lo);
    float moderate = smoothstep(0.012,0.055,contrast)*(1.0-smoothstep(0.12,0.34,contrast));
    // Do not create overshoot or a high-contrast halo. CAS is sharpening, not an
    // increase in recovered source information or an AI inference.
    vec3 delta = clamp((proposed-center.rgb)*moderate,-vec3(2.0/255.0),vec3(2.0/255.0));
    return vec4(clamp(center.rgb+delta,lo,hi),center.a);
}
