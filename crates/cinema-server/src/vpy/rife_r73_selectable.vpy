# Biro exact published RIFE pipeline; model and internal flow scale are selected explicitly
import sys, os
from fractions import Fraction
_PACK_DIR = __PACK_DIR_JSON__
_DLL_DIR_HANDLES = []  # retain directory cookies throughout plugin loading/inference
for _d in (
    _PACK_DIR + "/vapoursynth",
    _PACK_DIR + "/vapoursynth/vs-plugins",
    _PACK_DIR + "/vapoursynth/vs-plugins/vsort",
    _PACK_DIR + "/vapoursynth/vs-plugins/vstrt",
):
    if os.path.isdir(_d) and hasattr(os, "add_dll_directory"):
        _DLL_DIR_HANDLES.append(os.add_dll_directory(_d))
sys.path.insert(0, _PACK_DIR + "/scripts")
sys.path.insert(0, _PACK_DIR + "/vapoursynth")
import vapoursynth as vs
import vsmlrt
core = vs.core
core.num_threads = 4
_DML_ID = int(os.environ.get('BIRO_DML_DEVICE_ID', os.environ.get('BIRO_GPU_DEVICE_ID', '0')) or '0')
_TRT_ID_TEXT = os.environ.get('BIRO_TRT_DEVICE_ID', '').strip()
_TARGET_FPS = max(48, min(240, int(os.environ.get('BIRO_TARGET_FPS', '60') or '60')))
_RIFE_MODEL = vsmlrt.RIFEModel[__RIFE_MODEL_JSON__]
_RIFE_FLOW_SCALE = __RIFE_FLOW_SCALE__
_RIFE_FP16 = os.environ.get('BIRO_RIFE_FP16', '1') == '1'
_ENABLE_IVTC = os.environ.get('BIRO_ENABLE_IVTC', '0').strip() in ('1', 'true', 'yes')

# MPV's VapourSynth video_in is a streaming pull source: requesting a frame
# during script initialization is unsupported (dummy black frame with zero
# duration). Read the actual H.273 properties only from FrameEval's delivered
# frame, and cache the finite conversion graphs; initialize the model once.
import threading
_COLOR_MATRIX_SDR = {1, 4, 5, 6, 7, 9}
_COLOR_PRIMARIES_SDR = {1, 4, 5, 6, 7, 8, 9, 11, 12, 22}
_COLOR_TRANSFER_SDR = {1, 4, 5, 6, 7, 13, 14, 15}
_RGB_TO_YUV_MATRIX = {1:1, 4:4, 5:5, 6:6, 7:7, 9:9}

# mpv only forwards matrix/range per decoded frame, not primaries/transfer.
# The native controller supplies a bounded hint derived from this same
# authorized, already observed SDR source session; no guessed/default value.
import re
_hint=globals().get('user_data','')
if isinstance(_hint,bytes):
    _hint=_hint.decode('ascii','strict')
_hint=str(_hint or '')
_MPV_COLOR_HINT=None
if _hint:
    match=re.fullmatch(r'biro-color-v1-([0-9]{1,2})-([0-9]{1,2})',_hint)
    if not match:
        raise RuntimeError('Missing or invalid same-source native color hint')
    _MPV_COLOR_HINT=(int(match.group(1)),int(match.group(2)))

def _actual_color_props(frame, family):
    if isinstance(frame, (tuple, list)):
        frame = frame[0]
    p = frame.props
    try:
        # mpv's bridge exposes libavcodec/H.273 matrix as legacy _ColorSpace,
        # unlike ordinary VapourSynth nodes' _Matrix. Never parse _MP_IMAGE.
        if '_Matrix' in p:
            matrix=int(p['_Matrix'])
            if '_ColorSpace' in p and int(p['_ColorSpace'])!=matrix:
                raise ValueError('Conflicting actual matrix metadata')
        else:
            matrix=int(p['_ColorSpace'])
        color_range=int(p['_ColorRange'])
        primaries=int(p['_Primaries']) if '_Primaries' in p else (_MPV_COLOR_HINT[0] if _MPV_COLOR_HINT else -1)
        transfer=int(p['_Transfer']) if '_Transfer' in p else (_MPV_COLOR_HINT[1] if _MPV_COLOR_HINT else -1)
        if _MPV_COLOR_HINT and (primaries,transfer)!=_MPV_COLOR_HINT:
            raise ValueError('Actual color signal differs from same-session observation')
    except (KeyError, TypeError, ValueError) as e:
        raise RuntimeError('Source color metadata is unknown or changed; use original playback') from e
    if transfer in (16,18):
        raise RuntimeError('HDR input requires a validated HDR model; preserve original HDR')
    if transfer not in _COLOR_TRANSFER_SDR or primaries not in _COLOR_PRIMARIES_SDR or color_range not in (0,1):
        raise RuntimeError('Source color signal is not a validated SDR variant; use original playback')
    if family == vs.RGB:
        if matrix != 0 or primaries not in _RGB_TO_YUV_MATRIX:
            raise RuntimeError('Unknown RGB matrix conversion; use original playback')
        matrix = _RGB_TO_YUV_MATRIX[primaries]
    elif family == vs.YUV:
        if matrix not in _COLOR_MATRIX_SDR:
            raise RuntimeError('Unknown YUV matrix; use original playback')
    else:
        raise RuntimeError('Only validated constant RGB/YUV SDR input is supported')
    return matrix, primaries, transfer, color_range

def _lazy_rgb(source, rgb_fmt):
    family=source.format.color_family
    blank=core.std.BlankClip(source, format=rgb_fmt, keep=True)
    branches={}
    lock=threading.Lock()
    def select(n,f):
        matrix,pri,tr,rng=_actual_color_props(f,family)
        key=(matrix,pri,tr,rng)
        with lock:
            node=branches.get(key)
            if node is None:
                if len(branches)>=8:
                    raise RuntimeError('Too many color metadata changes; preserve original playback')
                kwargs=dict(format=rgb_fmt,range_in_s='limited' if rng==1 else 'full',range_s='full',
                    primaries_in=pri,primaries=pri,transfer_in=tr,transfer=tr)
                if family==vs.YUV:
                    kwargs['matrix_in']=matrix
                node=source.resize.Bicubic(**kwargs)
                node=core.std.SetFrameProps(node,_Matrix=0,_Primaries=pri,_Transfer=tr,_ColorRange=0)
                branches[key]=node
        return node
    return core.std.FrameEval(blank,select,prop_src=source,clip_src=[source])

def _lazy_yuv(rgb, color_reference, out_fmt, source_family):
    # Source timestamps are preserved by the caller. The reference is at the
    # same output cadence, so each frame uses its real source-domain metadata.
    blank=core.std.BlankClip(rgb,format=out_fmt,keep=True)
    branches={}
    lock=threading.Lock()
    def select(n,f):
        matrix,pri,tr,rng=_actual_color_props(f,source_family)
        key=(matrix,pri,tr,rng)
        with lock:
            node=branches.get(key)
            if node is None:
                if len(branches)>=8:
                    raise RuntimeError('Too many color metadata changes; preserve original playback')
                tagged=core.std.SetFrameProps(rgb,_Matrix=0,_Primaries=pri,_Transfer=tr,_ColorRange=0)
                node=tagged.resize.Bicubic(format=out_fmt,matrix=matrix,primaries=pri,transfer=tr,
                    primaries_in=pri,transfer_in=tr,range_in_s='full',range_s='limited' if rng==1 else 'full')
                node=core.std.SetFrameProps(node,_Matrix=matrix,_Primaries=pri,_Transfer=tr,_ColorRange=rng)
                if _MPV_COLOR_HINT:
                    # The streaming bridge needs original opaque frame attributes
                    # and actual timing; use standard property copy, never decode _MP_IMAGE.
                    node=core.std.CopyFrameProps(node,color_reference,props=['_MP_IMAGE','_DurationNum','_DurationDen','_SARNum','_SARDen','_ChromaLocation','_FieldBased'])
                branches[key]=node
        return node
    return core.std.FrameEval(blank,select,prop_src=color_reference,clip_src=[rgb,color_reference])

def _detect_scene_cuts(c, threshold=0.12):
    # Use official plugin if present; otherwise deterministic built-in
    # PlaneStats normalized luma difference. Never skip scene detection.
    if hasattr(core, 'misc') and hasattr(core.misc, 'SCDetect'):
        return core.misc.SCDetect(c, threshold=threshold)
    if c.format.color_family == vs.YUV:
        gray = core.std.ShufflePlanes(c, planes=0, colorfamily=vs.GRAY)
    elif c.format.color_family == vs.RGB:
        gray = core.resize.Bilinear(c, format=vs.GRAY8, matrix_s='709')
    else:
        gray = c
    gray = core.resize.Bilinear(gray, width=64, height=36, format=vs.GRAY8)
    if c.num_frames < 2:
        return core.std.SetFrameProps(c, _SceneChangePrev=0, _SceneChangeNext=0)
    prev = core.std.Splice([gray[:1], gray[:-1]])
    nxt = core.std.Splice([gray[1:], gray[-1:]])
    pd = core.std.PlaneStats(gray, prev, prop='BiroPrev')
    nd = core.std.PlaneStats(gray, nxt, prop='BiroNext')
    def _props(n, f):
        frames=f
        dst = frames[0].copy()
        dst.props['_SceneChangePrev'] = int(n > 0 and frames[1].props['BiroPrevDiff'] >= threshold)
        dst.props['_SceneChangeNext'] = int(n + 1 < c.num_frames and frames[2].props['BiroNextDiff'] >= threshold)
        return dst
    return core.std.ModifyFrame(c, [c, pd, nd], selector=_props)

def _pick_backend():
    pref = os.environ.get('BIRO_VS_BACKEND', 'directml').strip().lower()
    if pref not in ('auto', 'directml', 'dml'):
        raise RuntimeError('This verified R73 candidate has only DirectML; select DML explicitly')
    return vsmlrt.Backend.ORT_DML(fp16=_RIFE_FP16, device_id=_DML_ID, num_streams=1)

clip = globals().get('video_in')
if clip is not None:
    if _ENABLE_IVTC and hasattr(core, 'vivtc'):
        try:
            clip = core.vivtc.VFM(clip, order=1)
            clip = core.vivtc.VDecimate(clip)
        except Exception:
            pass
    if clip.fps_num > 0 and clip.fps_den > 0:
        src_fps_exact = Fraction(clip.fps_num, clip.fps_den)
    elif _MPV_COLOR_HINT:
        # MPV streaming VideoNode has 0/0 FPS; container_fps is only a proposed
        # rational cadence, and every real decoded duration is independently
        # checked before the model can consume that frame.
        import math
        nominal=float(globals().get('container_fps',0))
        if not math.isfinite(nominal) or not 1.0<=nominal<=120.0:
            raise RuntimeError('RIFE requires an observed source cadence; use original playback')
        src_fps_exact=Fraction(nominal).limit_denominator(1001)
    else:
        raise RuntimeError('RIFE requires a known constant source frame rate; use display smoothing for VFR')
    src_fps=float(src_fps_exact)
    if src_fps <= 0 or src_fps > 120:
        raise RuntimeError('RIFE source cadence exceeds validated bounds')
    if _MPV_COLOR_HINT:
        raw_source=clip
        assumed=core.std.AssumeFPS(raw_source,fpsnum=src_fps_exact.numerator,fpsden=src_fps_exact.denominator)
        expected_duration=1.0/src_fps
        def check_actual_duration(n,f):
            try:
                d=int(f[1].props['_DurationNum'])/int(f[1].props['_DurationDen'])
            except (KeyError,TypeError,ValueError,ZeroDivisionError) as e:
                raise RuntimeError('RIFE has no actual input frame duration') from e
            if d<=0 or abs(d-expected_duration)>max(.0005,expected_duration*.02):
                raise RuntimeError('RIFE source is not verified constant cadence; preserve original playback')
            return f[0].copy()
        clip=core.std.ModifyFrame(assumed,[assumed,raw_source],selector=check_actual_duration)
    if src_fps < _TARGET_FPS * 0.92:
        src_bits = clip.format.bits_per_sample if clip.format else 8
        out_fmt = vs.YUV420P10 if src_bits >= 10 else vs.YUV420P8
        w, h = clip.width, clip.height
        if clip.format is None or clip.format.color_family not in (vs.RGB,vs.YUV):
            raise RuntimeError('RIFE requires constant validated source format')
        if min(w, h) > 180 or max(w, h) > 320:
            raise RuntimeError('Source exceeds validated live DirectML budget; preserve original resolution and choose ordinary playback')
        source = _detect_scene_cuts(clip, threshold=0.12)
        rgb = _lazy_rgb(source, vs.RGBH if _RIFE_FP16 else vs.RGBS)
        pad_r = (64 - w % 64) % 64
        pad_b = (64 - h % 64) % 64
        if pad_r > 0 or pad_b > 0:
            rgb = core.std.AddBorders(rgb, right=pad_r, bottom=pad_b)
        ratio = Fraction(_TARGET_FPS, 1) / src_fps_exact
        if ratio > 4 or ratio <= 1:
            raise RuntimeError('RIFE requested cadence exceeds the validated interpolation ratio')
        # vs-mlrt v15.16 accepts Fraction through multi, not factor_num/den.
        # video_player=True uses lazy rational mapping without Akarin.
        interp = vsmlrt.RIFE(rgb, multi=ratio, scale=_RIFE_FLOW_SCALE,
                             model=_RIFE_MODEL, backend=_pick_backend(), video_player=True)
        if (interp.fps_num <= 0 or Fraction(interp.fps_num, interp.fps_den) != Fraction(_TARGET_FPS, 1)):
            raise RuntimeError('RIFE produced an unexpected output cadence')
        if pad_r > 0 or pad_b > 0:
            interp = core.std.Crop(interp, right=pad_r, bottom=pad_b)
        # Exact rational source frame reference at the output cadence. This is
        # lazy too: no frame is fetched while MPV initializes the script.
        ref_base=core.std.BlankClip(source,length=interp.num_frames,keep=True)
        def left_frame(n):
            idx=min(int(Fraction(n,1)/ratio),source.num_frames-1)
            return source[idx]
        reference=core.std.FrameEval(ref_base,left_frame,clip_src=[source])
        reference=core.std.AssumeFPS(reference,fpsnum=_TARGET_FPS,fpsden=1)
        output=_lazy_yuv(interp,reference,out_fmt,source.format.color_family)
        if source.format.id==out_fmt:
            # Exact original YUV planes at rational source timestamps and cuts,
            # rather than a needless RGB round-trip. Metadata is still validated.
            def preserve_anchor(n,f):
                timing=Fraction(n,1)/ratio
                _actual_color_props(f,source.format.color_family)
                p=f.props if not isinstance(f,(list,tuple)) else f[0].props
                if timing.denominator==1 or int(timing)+1>=source.num_frames or p.get('_SceneChangeNext',False):
                    return reference
                return output
            clip=core.std.FrameEval(output,preserve_anchor,prop_src=reference,clip_src=[reference,output])
        else:
            clip=output
        # The mpv bridge consumes frame duration props, not only clip FPS.
        clip=core.std.SetFrameProps(clip,_DurationNum=1,_DurationDen=_TARGET_FPS)
    clip.set_output()
