#!/usr/bin/env python3
"""Real Biro WebGL2 smoke in an isolated headless browser against only synthetic color bars."""
import argparse,json,pathlib,sys,tempfile,time
sys.dont_write_bytecode=True
from run import configure_bench_storage, ROOT,HERE,generate,digest,serve,cmd
from playwright.sync_api import sync_playwright

def main():
    storage=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--browser',choices=['msedge','chrome','chromium'],default='msedge')
    p.add_argument('--out',type=pathlib.Path)
    p.add_argument('--purify',action='store_true',help='check own opaque patch on uniform background, including subtitle preservation')
    p.add_argument('--neural',action='store_true',help='also require actual Anime4K-S CNN on a supporting GPU')
    a=p.parse_args()
    if a.out and a.out.exists():p.error('New output file required')
    w=ROOT/'apps/cinema_web'
    modules={n:(w/n).read_bytes() for n in ['player-webgl.js','player-neural-sr.js','gpu-frame-scheduler.js','player-aspect.js']}
    r={'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'module_sha256':{k:digest(v) for k,v in modules.items()},'trials':[],
       'measurement':'Real headless WebGL2 product framebuffer smoke. Not screen scanout, true hardware VSR, Film IQ score or throughput.'}
    with tempfile.TemporaryDirectory(prefix='biro-gpu-') as d:
        clip,pts=generate(pathlib.Path(d));r['fixture']={'sha256':digest(clip),'frames':len(pts)}
        data={'/':('text/html',b'<!doctype html><title>Offline Biro GPU smoke</title>'),'/clip.mp4':('video/mp4',clip),
              '/probe.mjs':('text/javascript',(HERE/'gpu_probe.js').read_bytes())}
        if a.purify:
            overlay=pathlib.Path(d)/'own-overlay.mp4'
            cmd(['ffmpeg','-v','error','-nostdin','-f','lavfi','-i','color=c=blue:size=320x180:rate=24:duration=1.5',
                 '-vf','drawbox=x=120:y=70:w=80:h=40:color=red:t=fill,drawbox=x=80:y=144:w=160:h=12:color=white:t=fill',
                 '-an','-c:v','libx264','-threads','1','-pix_fmt','yuv420p',str(overlay)])
            alpha=pathlib.Path(d)/'own-alpha.mp4'
            # Construct the compositing truth in RGB (FFmpeg drawbox on YUV420 can blend subsampled
            # chroma repeatedly, so red@0.35 there is not the encoded RGB truth for inverse compositing).
            rgb=bytearray([0,0,255])*(320*180)
            for y in range(70,110):
                rgb[3*(y*320+120):3*(y*320+200)]=bytes([89,0,166])*80
            for y in range(144,156):
                rgb[3*(y*320+80):3*(y*320+240)]=bytes([255,255,255])*160
            cmd(['ffmpeg','-v','error','-nostdin','-f','rawvideo','-pixel_format','rgb24','-video_size','320x180',
                 '-framerate','24','-i','pipe:0','-an','-c:v','libx264','-threads','1','-pix_fmt','yuv420p',str(alpha)],
                 input=bytes(rgb)*36)
            data['/own-alpha.mp4']=('video/mp4',alpha.read_bytes())
            r['fixture']['own_alpha_sha256']=digest(data['/own-alpha.mp4'][1])
            data['/own-overlay.mp4']=('video/mp4',overlay.read_bytes())
            data['/purify.mjs']=('text/javascript',(HERE/'purify_probe.js').read_bytes())
            r['fixture']['own_overlay_sha256']=digest(data['/own-overlay.mp4'][1])
        data.update({'/'+k:('text/javascript',v) for k,v in modules.items()})
        with serve(data) as (_,url), sync_playwright() as pw:
            browser=pw.chromium.launch(headless=True,args=['--autoplay-policy=no-user-gesture-required','--disable-background-networking'],
                                       **({} if a.browser=='chromium' else {'channel':a.browser}))
            try:
                r['browser']={'channel':a.browser,'version':browser.version}
                variants=[('fsr_easu','off'),('fsr_easu','temporal_smooth')]
                if a.neural:variants.append(('anime4k_small','off'))
                if a.purify:variants.extend([('synthetic_roi','off'),('known_alpha','off')])
                for sr,interp in variants:
                    ctx=browser.new_context(service_workers='block',viewport={'width':700,'height':450})
                    ctx.route('**/*',lambda route:route.continue_() if route.request.url.startswith(url+'/') else route.abort())
                    page=ctx.new_page();errs=[];notes=[]
                    page.on('pageerror',lambda e:errs.append(str(e)[:500]))
                    page.on('console',lambda msg:notes.append(msg.text[:400]) if msg.type in ('error','warning') and len(notes)<12 else None)
                    try:
                        page.goto(url,timeout=5000)
                        if sr in ('synthetic_roi','known_alpha'):
                            z=page.evaluate("""async mode=>Promise.race([(await import('/purify.mjs')).runPurify(mode),
                                new Promise((_,fail)=>setTimeout(()=>fail(Error('ROI trial timeout')),22000))])""",sr)
                            z['sr']=sr;z['interp']=interp
                        else:z=page.evaluate("""async mode=>Promise.race([(await import('/probe.mjs')).runGpuTrial(mode),
                            new Promise((_,fail)=>setTimeout(()=>fail(Error('GPU trial timeout')),18000))])""",{"interp":interp,"sr":sr})
                    except Exception as e:z={'ok':False,'interp':interp,'error':str(e)[:600]}
                    finally:ctx.close()
                    z['page_errors']=errs;z['gpu_messages']=notes;r['trials'].append(z)
            finally:browser.close()
    r['ok']=all(x.get('ok') and not x['page_errors'] for x in r['trials'])
    if a.out:
        with a.out.open('x',encoding='utf8') as fp:json.dump(r,fp,indent=2,ensure_ascii=False)
    print(json.dumps(r,ensure_ascii=True));return 0 if r['ok'] else 1

if __name__=='__main__':raise SystemExit(main())
