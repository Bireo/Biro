# Biro native spatial shader derived source notices

These two GLSL files are Biro-owned, modified source from its existing asset tree. They are not byte-identical AMD release objects, not an AMD official rendering product, and must NEVER be attributed to an AMD release asset digest. Original source paths and old/new SHA256s are in manifest.json.

- Biro native FSR profile name: Biro FSR EASU (12-tap) + contrast-bounded detail, local derived revision 20261228-r1; original AMD reference FSR 1.0 (MIT): https://github.com/GPUOpen-Effects/FidelityFX-FSR. The candidate preserves the existing twelve-tap EASU implementation and replaces invalid combined PARAM sections/sizing plus adds bounded contrast-detail. This is not stock RCAS. Preserve AMD 2021 MIT notice alongside distribution.

- Biro native CAS profile name: Biro CAS (bounded noise-gated contrast sharpening), local derived revision 20261228-r1; AMD CAS reference MIT: https://github.com/GPUOpen-Effects/FidelityFX-CAS. Candidate moves PARAM blocks before HOOK, uses SCALED and limits residual/overshoot. Preserve AMD 2020 MIT notice alongside distribution.

The existing Biro Cargo workspace identifies MIT license. Upstream AMD exact MIT license text files are included alongside this notice; retain any preexisting attributions. These are local Biro-derived shader artifacts; source SHA and exact derived bytes should be recorded independently in Biro build/RuntimeSeal. Official Anime4K and ArtCNN downloaded shader pins remain separate and must not be modified or relabelled.

Actual runtime compile/pass and quality in Biro must be validated with the exact newly compiled candidate before this revision is presented as effective.
