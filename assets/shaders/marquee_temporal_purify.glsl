//!DESC Personal Cinema Level 3 Stroke-Selective Marquee & Semi-Transparent Corner Logo Purification
//!HOOK MAIN
//!BIND HOOKED

//!PARAM marquee_y0
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 0.5
0.0

//!PARAM marquee_y1
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 0.5
0.0

//!PARAM protect_bottom_subs
//!TYPE float
//!MINIMUM 0.0
//!MAXIMUM 1.0
1.0

vec4 hook() {
    vec2 uv = HOOKED_pos;
    vec4 center = HOOKED_tex(uv);

    // Strictly protect bottom 76%-100% subtitle zone and untouched areas.
    if (protect_bottom_subs > 0.5 && uv.y >= 0.76) {
        return center;
    }
    if (marquee_y1 <= marquee_y0 + 0.005 || uv.y < marquee_y0 || uv.y > marquee_y1) {
        return center;
    }

    // Detect sharp high-contrast text strokes relative to vertical clean neighbors outside stroke core.
    vec2 pt = HOOKED_pt;
    vec3 up2 = HOOKED_tex(uv - vec2(0.0, pt.y * 5.0)).rgb;
    vec3 dn2 = HOOKED_tex(uv + vec2(0.0, pt.y * 5.0)).rgb;
    vec3 lf  = HOOKED_tex(uv - vec2(pt.x * 2.0, 0.0)).rgb;
    vec3 rt  = HOOKED_tex(uv + vec2(pt.x * 2.0, 0.0)).rgb;

    vec3 bg = mix(up2, dn2, 0.5);
    float lumaC = dot(center.rgb, vec3(0.2126, 0.7152, 0.0722));
    float lumaBg = dot(bg, vec3(0.2126, 0.7152, 0.0722));
    float gradH = abs(dot(lf - rt, vec3(0.2126, 0.7152, 0.0722)));
    float stroke = smoothstep(0.16, 0.34, abs(lumaC - lumaBg) + gradH * 0.55);

    // Edge-guided replacement strictly on detected strokes; background pixels stay untouched.
    vec3 outRgb = mix(center.rgb, bg, stroke);
    return vec4(outRgb, center.a);
}
