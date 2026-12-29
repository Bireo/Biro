// Biro CAS derived v20261228-r2; preserves AMD CAS MIT attribution.
// Uses libplacebo's actual LINEAR stage and downstream SCALED linear output.
// No manual gamma conversion; source and final image share a linear domain.
// See bundled CAS-AMD-MIT-LICENSE.txt and Biro revision provenance.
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

//!HOOK LINEAR
//!BIND HOOKED
//!SAVE BIRO_CAS_LINEAR_REF
//!COMPONENTS 4
//!DESC Biro CAS linear source-reference

vec4 hook() {
    return HOOKED_tex(HOOKED_pos);
}

//!HOOK SCALED
//!BIND HOOKED
//!BIND BIRO_CAS_LINEAR_REF
//!DESC Biro CAS linear contrast-adaptive bounded sharpening

float biro_cas_y(vec3 c) { return dot(c, vec3(0.2126,0.7152,0.0722)); }

vec4 hook() {
    vec3 a=HOOKED_texOff(vec2(-1.0,-1.0)).rgb;
    vec3 b=HOOKED_texOff(vec2( 0.0,-1.0)).rgb;
    vec3 c=HOOKED_texOff(vec2( 1.0,-1.0)).rgb;
    vec3 d=HOOKED_texOff(vec2(-1.0, 0.0)).rgb;
    vec4 center=HOOKED_tex(HOOKED_pos);
    vec3 e=center.rgb;
    vec3 f=HOOKED_texOff(vec2( 1.0, 0.0)).rgb;
    vec3 g=HOOKED_texOff(vec2(-1.0, 1.0)).rgb;
    vec3 h=HOOKED_texOff(vec2( 0.0, 1.0)).rgb;
    vec3 i=HOOKED_texOff(vec2( 1.0, 1.0)).rgb;

    // CAS adaptive weights in the existing linear color domain. No pow(2.2)
    // and no universal clipping of HDR/extended-range values to [0,1].
    float bY=biro_cas_y(b), dY=biro_cas_y(d), eY=biro_cas_y(e);
    float fY=biro_cas_y(f), hY=biro_cas_y(h);
    float localLo=min(eY,min(min(bY,dY),min(fY,hY)));
    float localHi=max(eY,max(max(bY,dY),max(fY,hY)));
    float localSpan=max(localHi-localLo,1e-6);
    float localNoise=abs((bY+dY+fY+hY)*0.25-eY)/localSpan;
    float noiseGate=1.0-clamp(noise_suppression,0.0,1.0)*clamp(localNoise,0.0,1.0);

    vec3 mn=min(min(min(d,e),min(f,b)),h);
    mn+=min(mn,min(min(a,c),min(g,i)));
    vec3 mx=max(max(max(d,e),max(f,b)),h);
    mx+=max(mx,max(max(a,c),max(g,i)));
    vec3 amp=sqrt(clamp(min(mn,2.0-mx)/max(mx,vec3(1e-6)),0.0,1.0));
    vec3 weight=amp*(-1.0/mix(8.0,5.0,clamp(sharpness,0.0,1.0)))*noiseGate;
    vec3 proposed=((b+d+f+h)*weight+e)/(vec3(1.0)+4.0*weight);
    float relativeContrast=localSpan/max(0.06,max(abs(localLo),abs(localHi)));
    float moderate=smoothstep(0.012,0.075,relativeContrast)*(1.0-smoothstep(0.35,0.72,relativeContrast));
    float cap=max(0.0008,0.018*max(abs(eY),0.06));
    float sharpened=eY+clamp((biro_cas_y(proposed)-eY)*moderate,-cap,cap);

    // Symmetric bound based on four *linear* source centers at the equivalent
    // texture position, not on already-ringing SCALED pixels. Exact source
    // envelope has no invented margin; source artifacts may still remain.
    vec2 pt=BIRO_CAS_LINEAR_REF_pt;
    vec2 q=BIRO_CAS_LINEAR_REF_pos/pt-vec2(0.5);
    vec2 base=(floor(q)+vec2(0.5))*pt;
    vec2 uvMin=pt*0.5, uvMax=vec2(1.0)-uvMin;
    float ra=biro_cas_y(BIRO_CAS_LINEAR_REF_tex(clamp(base,uvMin,uvMax)).rgb);
    float rb=biro_cas_y(BIRO_CAS_LINEAR_REF_tex(clamp(base+vec2(pt.x,0.0),uvMin,uvMax)).rgb);
    float rc=biro_cas_y(BIRO_CAS_LINEAR_REF_tex(clamp(base+vec2(0.0,pt.y),uvMin,uvMax)).rgb);
    float rd=biro_cas_y(BIRO_CAS_LINEAR_REF_tex(clamp(base+pt,uvMin,uvMax)).rgb);
    float sourceLo=min(min(ra,rb),min(rc,rd));
    float sourceHi=max(max(ra,rb),max(rc,rd));
    float bounded=clamp(clamp(sharpened,localLo,localHi),sourceLo,sourceHi);
    return vec4(e+vec3(bounded-eY),center.a);
}
