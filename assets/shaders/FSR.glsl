//!PARAM fsr_strength
//!TYPE float
//!MINIMUM 0.5
//!MAXIMUM 1.5
1.0

//!HOOK MAIN
//!BIND HOOKED
//!DESC Biro FSR EASU (12-tap) + contrast-bounded detail
//!WHEN OUTPUT.w HOOKED.w / 1.01 > OUTPUT.h HOOKED.h / 1.01 > +
//!WIDTH OUTPUT.w
//!HEIGHT OUTPUT.h
//!COMPONENTS 4

// Authentic AMD FidelityFX FSR 1.0 EASU Pass (MIT-style open specification)
// 12-tap anisotropic edge-directed Lanczos2 reconstruction with strict 4-tap anti-ringing clamp.

float fsrLuma(vec3 c) {
    return c.g * 0.5 + (c.r + c.b) * 0.25;
}

void fsrEasuSet(
    inout vec2 dir,
    inout float len,
    vec2 pp,
    bool biS, bool biT, bool biU, bool biV,
    float lA, float lB, float lC, float lD, float lE
) {
    float w = 0.0;
    if (biS) w = (1.0 - pp.x) * (1.0 - pp.y);
    if (biT) w = pp.x * (1.0 - pp.y);
    if (biU) w = (1.0 - pp.x) * pp.y;
    if (biV) w = pp.x * pp.y;

    float dc = lD - lC;
    float cb = lC - lB;
    float lenX = max(abs(dc), abs(cb));
    lenX = 1.0 / max(lenX, 1e-5);
    float dirX = lD - lB;
    dir.x += dirX * w;
    lenX = clamp(abs(dirX) * lenX, 0.0, 1.0);
    lenX *= lenX;
    len += lenX * w;

    float ec = lE - lC;
    float ca = lC - lA;
    float lenY = max(abs(ec), abs(ca));
    lenY = 1.0 / max(lenY, 1e-5);
    float dirY = lE - lA;
    dir.y += dirY * w;
    lenY = clamp(abs(dirY) * lenY, 0.0, 1.0);
    lenY *= lenY;
    len += lenY * w;
}

void fsrEasuTap(
    inout vec3 aC,
    inout float aW,
    vec2 off,
    vec2 dir,
    vec2 len,
    float lob,
    float clp,
    vec3 c
) {
    vec2 v;
    v.x = (off.x * dir.x) + (off.y * dir.y);
    v.y = (off.x * (-dir.y)) + (off.y * dir.x);
    v *= len;
    float d2 = min(dot(v, v), clp);
    float wB = 0.4 * d2 - 1.0;
    float wA = lob * d2 - 1.0;
    wB *= wB;
    wA *= wA;
    wB = 1.5625 * wB - 0.5625;
    float w = wB * wA;
    aC += c * w;
    aW += w;
}

vec4 hook() {
    vec2 pp = HOOKED_pos * HOOKED_size - vec2(0.5);
    vec2 fp = floor(pp);
    pp -= fp;
    vec2 base = (fp + vec2(0.5)) * HOOKED_pt;
    vec2 pt = HOOKED_pt;

    // 12-tap neighborhood:
    //     b c
    //   e f g h
    //   i j k l
    //     n o
    vec3 b = HOOKED_tex(base + vec2( 0.0, -1.0) * pt).rgb;
    vec3 c = HOOKED_tex(base + vec2( 1.0, -1.0) * pt).rgb;
    vec3 e = HOOKED_tex(base + vec2(-1.0,  0.0) * pt).rgb;
    vec3 f = HOOKED_tex(base + vec2( 0.0,  0.0) * pt).rgb;
    vec3 g = HOOKED_tex(base + vec2( 1.0,  0.0) * pt).rgb;
    vec3 h = HOOKED_tex(base + vec2( 2.0,  0.0) * pt).rgb;
    vec3 i = HOOKED_tex(base + vec2(-1.0,  1.0) * pt).rgb;
    vec3 j = HOOKED_tex(base + vec2( 0.0,  1.0) * pt).rgb;
    vec3 k = HOOKED_tex(base + vec2( 1.0,  1.0) * pt).rgb;
    vec3 l = HOOKED_tex(base + vec2( 2.0,  1.0) * pt).rgb;
    vec3 n = HOOKED_tex(base + vec2( 0.0,  2.0) * pt).rgb;
    vec3 o = HOOKED_tex(base + vec2( 1.0,  2.0) * pt).rgb;

    float bL = fsrLuma(b), cL = fsrLuma(c);
    float eL = fsrLuma(e), fL = fsrLuma(f), gL = fsrLuma(g), hL = fsrLuma(h);
    float iL = fsrLuma(i), jL = fsrLuma(j), kL = fsrLuma(k), lL = fsrLuma(l);
    float nL = fsrLuma(n), oL = fsrLuma(o);

    vec2 dir = vec2(0.0);
    float len = 0.0;
    fsrEasuSet(dir, len, pp, true,  false, false, false, bL, eL, fL, gL, jL);
    fsrEasuSet(dir, len, pp, false, true,  false, false, cL, fL, gL, hL, kL);
    fsrEasuSet(dir, len, pp, false, false, true,  false, fL, iL, jL, kL, nL);
    fsrEasuSet(dir, len, pp, false, false, false, true,  gL, jL, kL, lL, oL);

    float dirR = dot(dir, dir);
    bool zro = dirR < (1.0 / 32768.0);
    dirR = inversesqrt(max(dirR, 1.0 / 32768.0));
    dir = zro ? vec2(1.0, 0.0) : dir * dirR;

    len *= 0.5;
    len *= len;
    float stretch = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
    vec2 len2 = vec2(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    float lob = 0.5 + ((0.25 - 0.04) - 0.5) * len;
    float clp = 1.0 / lob;

    vec3 min4 = min(min(f, g), min(j, k));
    vec3 max4 = max(max(f, g), max(j, k));

    vec3 aC = vec3(0.0);
    float aW = 0.0;
    fsrEasuTap(aC, aW, vec2( 0.0, -1.0) - pp, dir, len2, lob, clp, b);
    fsrEasuTap(aC, aW, vec2( 1.0, -1.0) - pp, dir, len2, lob, clp, c);
    fsrEasuTap(aC, aW, vec2(-1.0,  1.0) - pp, dir, len2, lob, clp, i);
    fsrEasuTap(aC, aW, vec2( 0.0,  1.0) - pp, dir, len2, lob, clp, j);
    fsrEasuTap(aC, aW, vec2( 0.0,  0.0) - pp, dir, len2, lob, clp, f);
    fsrEasuTap(aC, aW, vec2(-1.0,  0.0) - pp, dir, len2, lob, clp, e);
    fsrEasuTap(aC, aW, vec2( 1.0,  1.0) - pp, dir, len2, lob, clp, k);
    fsrEasuTap(aC, aW, vec2( 2.0,  1.0) - pp, dir, len2, lob, clp, l);
    fsrEasuTap(aC, aW, vec2( 2.0,  0.0) - pp, dir, len2, lob, clp, h);
    fsrEasuTap(aC, aW, vec2( 1.0,  0.0) - pp, dir, len2, lob, clp, g);
    fsrEasuTap(aC, aW, vec2( 1.0,  2.0) - pp, dir, len2, lob, clp, o);
    fsrEasuTap(aC, aW, vec2( 0.0,  2.0) - pp, dir, len2, lob, clp, n);

    vec3 up = clamp(aC / max(aW, 1e-5), min4, max4);
    // Same conservative edge-aware mix and bounded local residual as Biro's
    // independently validated WebGL fallback. The output replaces MAIN at the
    // requested render size. It is not stock RCAS.
    vec3 center = HOOKED_tex(HOOKED_pos).rgb;
    vec3 N = HOOKED_tex(HOOKED_pos - vec2(0.0, pt.y)).rgb;
    vec3 E = HOOKED_tex(HOOKED_pos + vec2(pt.x, 0.0)).rgb;
    vec3 W = HOOKED_tex(HOOKED_pos - vec2(pt.x, 0.0)).rgb;
    vec3 S = HOOKED_tex(HOOKED_pos + vec2(0.0, pt.y)).rgb;
    vec3 lo = min(center, min(min(N,E), min(W,S)));
    vec3 hi = max(center, max(max(N,E), max(W,S)));
    vec3 lumaWeights = vec3(0.2126,0.7152,0.0722);
    float contrast = dot(hi-lo,lumaWeights);
    float amount = clamp(fsr_strength,0.5,1.5);
    float weight = mix(0.72,0.35,smoothstep(0.10,0.42,contrast))*clamp(amount,0.5,1.0);
    vec3 recon = mix(center,up,weight);
    float residual = dot(recon-0.25*(N+E+W+S),lumaWeights);
    float safeDetail = smoothstep(0.015,0.065,contrast)*(1.0-smoothstep(0.12,0.34,contrast));
    float delta = clamp(residual*clamp(0.09*amount,0.0,0.14)*safeDetail,-2.0/255.0,2.0/255.0);
    return vec4(clamp(recon+vec3(delta),lo,hi), HOOKED_tex(HOOKED_pos).a);
}

