# Biro DML ArtCNN x2 candidate. Never select the quarantined GLSL path.
# __PACK_DIR_JSON__, __MODEL_NAME_JSON__ are generated from a sealed runtime.
from pathlib import Path
import sys,os,re,hashlib,threading
_pack=Path(__PACK_DIR_JSON__); _vs=_pack/'vapoursynth'
_dll_handles=[os.add_dll_directory(str(_vs/x)) for x in ('','vs-plugins','vs-plugins/vsort')]
sys.path.insert(0,str(_vs))
import vapoursynth as vs
core=vs.core
_model_name=__MODEL_NAME_JSON__
_pins={'ArtCNN_C4F16.onnx':'7a6436299b8c757dbb7084ac39a25c310db1941133e73d1ee3e74c8b3bddc1ca','ArtCNN_C4F32.onnx':'b1a1130469a0538d4484fc3d6ca39854ef3906a3a01df8799997b6ed0408f6ea'}
_model=_pack/'models'/_model_name
if _model_name not in _pins or _model.stat().st_size not in (51559,193085) or hashlib.sha256(_model.read_bytes()).hexdigest()!=_pins[_model_name]:
    raise RuntimeError('Official ArtCNN model not verified; use original playback')
src=video_in
if src.format is None or src.format.id not in (vs.YUV420P8,vs.YUV420P10) or min(src.width,src.height)>360 or max(src.width,src.height)>640:
    raise RuntimeError('ArtCNN x2 requires tested 8/10-bit 4:2:0 SDR and <=640x360 input; preserve original')
# mpv may not assign an FPS to streaming video_in. Enforce the observed FPS
# in the controller if unknown at this point; initialization must not pull frames.
if src.fps_num and src.fps_den and src.fps_num>30*src.fps_den:
    raise RuntimeError('ArtCNN x2 exceeds measured frame budget; preserve original')
hint=globals().get('user_data','')
if isinstance(hint,bytes):hint=hint.decode('ascii','strict')
if hint:
    match=re.fullmatch(r'biro-color-v1-([0-9]{1,2})-([0-9]{1,2})',hint)
    if not match:raise RuntimeError('Invalid same-session SDR color hint')
    hint=tuple(map(int,match.groups()))
dm=os.environ.get('BIRO_DML_DEVICE_ID','0')
if dm!='0':raise RuntimeError('ArtCNN DML device has not been qualified')
w,h=src.width,src.height
# Bounded choice: any non-709 color family, unknown chroma siting or interlaced
# signal remains untouched by this research candidate. The per-frame validation
# is necessary because an adaptive stream can change while the session is alive.
def metadata(frame):
    if isinstance(frame,(tuple,list)):frame=frame[0]
    p=frame.props
    matrix=p.get('_Matrix',p.get('_ColorSpace',-1))
    if '_ColorSpace' in p and p['_ColorSpace']!=matrix:raise RuntimeError('Contradictory source matrix')
    pri=p.get('_Primaries',hint[0] if hint else -1);tr=p.get('_Transfer',hint[1] if hint else -1)
    if (hint and (pri,tr)!=hint) or (matrix,pri,tr)!=(1,1,1):raise RuntimeError('ArtCNN candidate requires explicitly observed BT.709 SDR; preserve source/HDR')
    rgba=p.get('_ColorRange',-1);loc=p.get('_ChromaLocation',-1)
    if rgba not in (0,1) or loc not in (0,1,2,3,4,5) or p.get('_FieldBased',-1)!=0:
        raise RuntimeError('Unknown/changing source range, chroma siting or interlace; preserve original')
    return int(rgba),int(loc)
lock=threading.Lock();pre={};post={}
yl=core.std.ShufflePlanes(src,0,vs.GRAY)
def normalize(n,f):
    rng,loc=metadata(f)
    with lock:
        if rng not in pre:
            pre[rng]=yl.resize.Point(format=vs.GRAYS,range_in_s='limited' if rng else 'full',range_s='full')
        return pre[rng]
yb=core.std.BlankClip(src,format=vs.GRAYS,keep=True)
normalized=core.std.FrameEval(yb,normalize,prop_src=src,clip_src=[yl,src])
sr=core.ort.Model([normalized],str(_model),provider='DML',device_id=0,num_streams=1,fp16=False,builtin=False,output_format=0)
if (sr.width,sr.height,sr.format.id)!=(2*w,2*h,vs.GRAYS):raise RuntimeError('ArtCNN produced unexpected output')
def assemble(n,f):
    key=metadata(f);rng,loc=key
    with lock:
        if key not in post:
            y=sr.resize.Point(format=yl.format.id,range_in_s='full',range_s='limited' if rng else 'full',dither_type='none')
            # Only U and V are retained. Resize using the original 4:2:0 siting
            # on both grids: no RGB roundtrip and never AI-generate chroma.
            uv=src.resize.Bicubic(width=w*2,height=h*2,chromaloc_in=loc,chromaloc=loc,range_in_s='limited' if rng else 'full',range_s='limited' if rng else 'full',dither_type='none')
            ov=core.std.ShufflePlanes([y,uv,uv],[0,1,2],vs.YUV)
            # Includes timing/SAR/field/chromaloc and any opaque mpv properties.
            # They are copied as properties and never parsed.
            ov=core.std.CopyFrameProps(ov,src)
            post[key]=core.std.SetFrameProps(ov,_Matrix=1,_Primaries=1,_Transfer=1,_ColorRange=rng,_ChromaLocation=loc)
        return post[key]
output=core.std.FrameEval(core.std.BlankClip(src,width=w*2,height=h*2,keep=True),assemble,prop_src=src,clip_src=[sr,src])
output.set_output()
