#!/usr/bin/env python3
"""Actual app FFmpeg/Whisper backend preflight on owned local synthetic media only."""
import argparse,json,pathlib,shutil,struct,sys,tempfile,time,urllib.request,urllib.error
sys.dont_write_bytecode=True
from run import configure_bench_storage,isolated_server,cmd,digest,readurl
from api_contract import require

def probe(path):
    return json.loads(cmd(['ffprobe','-v','error','-show_entries','stream=index,codec_name,codec_type,width,height,channels:format=duration','-of','json',str(path)]))
def sample_tone(path):
    # Frequency analysis of known artificial test signal, never user music.
    import subprocess
    b=subprocess.check_output(['ffmpeg','-v','error','-ss','1','-i',str(path),'-map','0:a:0','-t','1','-ac','1','-ar','16000','-f','s16le','-'])
    a=struct.unpack('<'+'h'*(len(b)//2),b)
    return sum(1 for x,y in zip(a,a[1:]) if x<=0<y)/(len(a)/16000)
def main():
    configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--fixture',type=pathlib.Path,required=True);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--skip-transcode',action='store_true');a=p.parse_args()
    exe=a.server.resolve(strict=True);fixture=a.fixture.resolve(strict=True)
    report={'binary_sha256':digest(exe.read_bytes()),'scope':'actual isolated Biro HTTP backend with own synthesized video/audio/subtitles. Existing system FFmpeg permitted for test fixture/call-path; not proof of official downloaded pack or native UI.','tests':[]}
    with tempfile.TemporaryDirectory(prefix='biro-extension-preflight-') as d:
        root=pathlib.Path(d);lib=root/'library';lib.mkdir()
        hevc=lib/'OWNED_HEVC_Compatibility_2026.mkv';spoken=lib/'OWNED_Spoken_Test_2026.mp4';multi=lib/'OWNED_MultiTrack_Short_2026.mp4'
        shutil.copyfile(fixture/hevc.name,hevc);shutil.copyfile(fixture/spoken.name,spoken)
        # Take only an owned 8-second window to bound backend work, retaining all tracks.
        cmd(['ffmpeg','-v','error','-nostdin','-i',str(fixture/'multi/OWNED_MultiTrack_2026.mp4'),'-t','8','-map','0','-c','copy',str(multi)])
        with isolated_server(exe,root/'profile') as base:
            op=urllib.request.build_opener(urllib.request.ProxyHandler({}))
            def get(path,timeout=40,max_bytes=16*1024*1024):
                request=urllib.request.Request(base+path)
                try:
                    with op.open(request,timeout=timeout) as res:
                        data=res.read(max_bytes+1);require(len(data)<=max_bytes,'unexpected excessive output')
                        return res.status,dict(res.headers),data
                except urllib.error.HTTPError as e:return e.code,{},e.read(4096)
            def j(path,body=None):
                if body is None:return json.loads(get(path)[2])
                return json.loads(readurl(base+path,body=body)[2])
            def case(name,fn,required=True):
                row={'name':name,'required':required}
                try:row.update(fn());row.setdefault('ok',True)
                except Exception as e:row.update(ok=False,error=str(e)[:180])
                report['tests'].append(row)
            def scan():
                x=j('/api/sources/scan-local',{'path':str(lib),'is_smb':False});require(x.get('ok') and x.get('count')==3,'synthetic library not indexed')
                return {'count':x['count']}
            case('own local authorization and scan',scan)
            def reg(p):
                x=j('/api/play/register',{'url':str(p),'headers':{},'raw':True});require(x.get('ok') and x.get('proxy_url','').startswith('/api/media/'),'own exact media registration failed')
                return x['proxy_url']
            tokens={}
            for name,path in [('multi',multi),('hevc',hevc),('spoken',spoken)]:tokens[name]=reg(path)
            def capabilities():
                x=j('/api/ai/status')
                return {k:v for k,v in x.items() if isinstance(v,(bool,int,float)) and any(s in k.lower() for s in ('ffmpeg','ffprobe','whisper','ready','pack'))}
            case('actual runtime capability flags',capabilities)
            tracks={}
            def track_probe():
                x=j(tokens['multi']+'/tracks');require(x.get('ok') and x.get('ffmpeg_ready'),'actual FFmpeg track probe unavailable')
                tracks.update(x);audio=x.get('audio_tracks') or [];subs=x.get('subtitle_tracks') or []
                require(len(audio)==2 and len(subs)==2,'did not enumerate both own audio and subtitle tracks')
                return {'audio':[{'stream_index':v['stream_index'],'language':v['language'],'codec':v['codec']} for v in audio],
                        'subtitles':[{'stream_index':v['stream_index'],'language':v['language'],'codec':v['codec']} for v in subs]}
            case('actual embedded audio/subtitle track probe',track_probe)
            def subtitle():
                subs=tracks['subtitle_tracks'];idx=subs[1]['stream_index'];st,h,b=get(tokens['multi']+'/subtitle/'+str(idx))
                require(st==200 and b'WEBVTT' in b and b'OWNED SUBTITLE B' in b,'second actual embedded subtitle extraction wrong')
                return {'status':st,'bytes':len(b),'cue':'OWNED SUBTITLE B'}
            case('actual second embedded subtitle extraction',subtitle)
            def remux():
                # audio_idx is source stream index, not UI position.
                ix=tracks['audio_tracks'][1]['stream_index'];t=time.monotonic()
                st,h,b=get(tokens['multi']+'/remux?audio_idx='+str(ix),timeout=35)
                require(st==200 and len(b)>256,'remux failed')
                p=root/'remux-selected.mp4';p.write_bytes(b);z=probe(p)
                au=[v for v in z['streams'] if v['codec_type']=='audio'];vi=[v for v in z['streams'] if v['codec_type']=='video']
                require(len(au)==1 and len(vi)==1 and vi[0]['codec_name']=='h264','remux did not preserve H264 and select one audio')
                hz=sample_tone(p);require(abs(hz-880)<15,'selected audio is not the intended self-generated 880Hz signal')
                return {'status':st,'bytes':len(b),'video_codec':vi[0]['codec_name'],'audio_codec':au[0]['codec_name'],'expected_tone_hz':880,'measured_tone_hz':round(hz,2),'elapsed_seconds':round(time.monotonic()-t,3)}
            case('actual remux and selected audio extraction proof',remux)
            def hevc_remux():
                t=time.monotonic();st,h,b=get(tokens['hevc']+'/remux',timeout=35)
                require(st==200 and len(b)>256,'HEVC remux did not return video')
                p=root/'hevc-remux.mp4';p.write_bytes(b);z=probe(p)
                require(any(v['codec_type']=='video' and v['codec_name']=='hevc' for v in z['streams']),'HEVC stream not preserved by lossless remux')
                return {'status':st,'container_bytes':len(b),'video_codec':'hevc','elapsed_seconds':round(time.monotonic()-t,3)}
            case('actual HEVC MKV lossless remux',hevc_remux)
            if not a.skip_transcode:
                def transcode():
                    t=time.monotonic();st,h,b=get(tokens['hevc']+'/transcode?start=0&max_h=720',timeout=50)
                    require(st==200 and len(b)>256,'HEVC compatibility transcode returned no media')
                    p=root/'hevc-transcoded.mp4';p.write_bytes(b);z=probe(p)
                    require(any(v['codec_type']=='video' and v['codec_name']=='h264' for v in z['streams']),'compatibility output is not H264')
                    # Decode actual frames, rather than counting headers alone.
                    out=cmd(['ffmpeg','-v','error','-i',str(p),'-frames:v','3','-f','framemd5','-'])
                    lines=[v for v in out.decode(errors='replace').splitlines() if v and not v.startswith('#')]
                    require(len(lines)==3,'compatibility output did not decode three actual frames')
                    return {'status':st,'video_codec':'h264','decoded_frames':len(lines),'bytes':len(b),'seconds':round(time.monotonic()-t,3)}
                case('actual HEVC compatibility conversion and decoded pixels',transcode)
            else:report['transcode_not_run']='GPU owner active; avoid contaminating concurrency'
            def whisper():
                # Fresh profile has no third-party Whisper runtime; require honest missing pack result.
                x=j('/api/subtitles/whisper/start',{'stream_url':tokens['spoken'],'start_sec':0,'duration_sec':12,'mode':'original','language':'en','allow_online_translation':False})
                require(not x.get('ok') and x.get('need_pack') in ('whisper-ai-sub','ffmpeg-core'),'fresh unprovisioned profile should not run or falsely claim Whisper')
                return {'need_pack':x['need_pack'],'message_present':bool(x.get('error')),'job_created':bool(x.get('job')),'online_translation_authorized':False}
            case('Whisper offline original-mode request explicit missing-pack gate',whisper)
    report['ok']=all(x['ok'] for x in report['tests'] if x['required'])
    with a.out.open('x',encoding='utf8') as f:json.dump(report,f,ensure_ascii=True,indent=2)
    print(json.dumps(report,ensure_ascii=True));return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

