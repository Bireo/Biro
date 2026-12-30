//!HOOK OUTPUT
//!BIND HOOKED
//!DESC Biro Linear-Light Filmic HDR Cinema Boost (Artifact-Free SDR/HDR Safe)

float biro_luma(vec3 c) {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

vec3 biro_soft_shoulder(vec3 x, float knee) {
    vec3 over = max(x - vec3(knee), vec3(0.0));
    float span = max(1.0 - knee, 0.001);
    return min(x, vec3(knee)) + (over / (vec3(1.0) + over / span)) * span;
}

vec3 biro_skin_safe_vibrance(vec3 c, float amount) {
    float y = biro_luma(c);
    float mx = max(c.r, max(c.g, c.b));
    float mn = min(c.r, min(c.g, c.b));
    float sat = (mx - mn) / max(mx, 0.001);
    // Protect skin tones (warm red-orange hue) and already highly saturated reds from clipping
    float skin_mask = smoothstep(0.04, 0.22, c.r - c.g) * smoothstep(0.02, 0.20, c.g - c.b) * (1.0 - smoothstep(0.45, 0.75, sat));
    float boost = amount * (1.0 - sat * 0.72) * (1.0 - skin_mask * 0.65);
    return clamp(mix(vec3(y), c, 1.0 + boost), 0.0, 1.0);
}

vec4 hook() {
    vec4 px = HOOKED_texOff(0);
    // Strict [0, 1] clamp BEFORE pow() eliminates any negative-ringing NaN black holes
    vec3 c = clamp(px.rgb, 0.0, 1.0);
    float y = biro_luma(c);
    vec3 lin = pow(c, vec3(2.2));
    // Smooth specular highlight headroom expansion with soft shoulder roll-off
    float spec_gain = 1.0 + smoothstep(0.20, 0.86, y) * 0.34;
    vec3 hdr_lin = lin * spec_gain;
    // Gentle OLED shadow depth without crushing dark textures
    hdr_lin = max(vec3(0.0), hdr_lin - vec3(0.0022 * (1.0 - smoothstep(0.0, 0.16, y))));
    vec3 mapped = pow(clamp(biro_soft_shoulder(hdr_lin, 0.78), 0.0, 1.0), vec3(1.0 / 2.2));
    vec3 out_rgb = biro_skin_safe_vibrance(mapped, 0.24);
    return vec4(out_rgb, px.a);
}
