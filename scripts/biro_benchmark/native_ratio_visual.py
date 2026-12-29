#!/usr/bin/env python3
"""Actual native Wry aspect pixels, physically scoped messages to owned window only; synthetic local video."""
import argparse,ctypes,json,os,pathlib,subprocess,sys,time,urllib.request
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest,cmd
import ai_fixture as af
from ai_shared_catalog_real import long_clip
from native_desktop_uia_smoke import uia,directed_owned_click,shot_all,wake_owned_hud
from native_desktop_smoke import safe_shutdown
from PIL import Image,ImageStat
from api_contract import require

def clip(folder,key,w,h):
    path=folder/(key+'.mp4')
    pattern='drawbox=x=0:y=0:w=iw*0.16:h=ih:color=red:t=fill,drawbox=x=iw*0.84:y=0:w=iw*0.16:h=ih:color=lime:t=fill,drawbox=x=0:y=0:w=iw:h=ih*0.16:color=yellow:t=fill,drawbox=x=0:y=ih*0.84:w=iw:h=ih*0.16:color=magenta:t=fill'
    cmd(['ffmpeg','-v','error','-nostdin','-f','lavfi','-i',f'color=c=0x3366AA:s={w}x{h}:r=24:d=60','-vf',pattern,'-an','-c:v','libx264','-threads','1','-pix_fmt','yuv420p','-profile:v','baseline','-bf','0','-g','24','-movflags','+frag_keyframe+empty_moov+default_base_moof',str(path)])
def color(c):
    r,g,b=c
    if max(c)<36:return 'black'
    if r>1.35*g and r>1.35*b:return 'red'
    if g>1.35*r and g>1.35*b:return 'green'
    if r>1.3*b and g>1.3*b and abs(r-g)<80:return 'yellow'
    if r>1.3*g and b>1.3*g:return 'magenta'
    if b>1.15*r and b>1.15*g:return 'blue'
    return 'mixed'
def pixels(path):
    im=Image.open(path).convert('RGB');w,h=im.size
    def c(px,py):
        x=int((w-1)*px);y=int((h-1)*py);r=3
        p=im.crop((max(0,x-r),max(0,y-r),min(w,x+r+1),min(h,y+r+1)))
        q=[round(z) for z in ImageStat.Stat(p).median];return {'rgb':q,'class':color(q)}
    return {'size':[w,h],**{k:c(*v) for k,v in {'left':(.045,.5),'right':(.955,.5),'top':(.5,.065),'bottom':(.5,.925),'center':(.5,.5)}.items()}}
def main():
    try:ctypes.windll.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    except Exception:pass
    store=configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=pathlib.Path);p.add_argument('--web-root',type=pathlib.Path,required=True);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--only',choices=('Portrait','FourThree'));a=p.parse_args()
    exe=a.binary.resolve(strict=True);web=a.web_root.resolve(strict=True);out=a.out.resolve()
    if store.parent not in out.parents or not out.name.startswith('native-ratio-visual-') or store.parent not in exe.parents or store.parent not in web.parents:raise RuntimeError('only E isolated native fixture')
    out.mkdir(exist_ok=False);root=out/'fixture';root.mkdir();lib=root/'owned-library';lib.mkdir()
    shapes=[('Portrait',(180,320)),('FourThree',(320,240))]
    if a.only:shapes=[x for x in shapes if x[0]==a.only]
    for key,(w,h) in shapes:clip(lib,'OWNED_'+key+'_2026',w,h)
    report={'native_binary_sha256':digest(exe.read_bytes()),'scope':'actual owned native Wry process & rendered window captures; silent synthetic two aspect ratios; no external media, original DB or user windows','cases':[]}
    labels={'contain':'\u9002\u5e94\uff1a\u7b49\u6bd4\u5b8c\u6574','cover':'\u586b\u5145\uff1a\u7b49\u6bd4\u88c1\u5207','fill':'\u94fa\u6ee1\uff1a\u62c9\u4f38\u753b\u9762'}
    # Empty public source registry except two local dummy candidates; no actual online playback.
    with af.serve_ai(root,clip=long_clip(root)) as (_,origin):
        profile=out/'profile';af.seed_only_fixture(profile,origin);wv=profile/'wv';wv.mkdir()
        env=dict(os.environ,CINEMA_DATA_DIR=str(profile/'db'),CINEMA_WEB_ROOT=str(web),WEBVIEW2_USER_DATA_FOLDER=str(wv),
          WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--disable-background-networking --proxy-server={origin} --proxy-bypass-list=127.0.0.1;localhost',
          HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',HOME=str(profile),USERPROFILE=str(profile),LOCALAPPDATA=str(profile),APPDATA=str(profile),
          TEMP=str(profile),TMP=str(profile),TMPDIR=str(profile),XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(profile))
        with (out/'owned-process.log').open('wb') as log:
            proc=subprocess.Popen([str(exe)],cwd=exe.parent,env=env,stdout=log,stderr=subprocess.STDOUT);pid=proc.pid;report['pid']=pid
            def invoke(sel,wait=6):
                z=uia(pid,sel,True,wait);require(z.get('invoked'),'actual native UIA invoke failed '+str(sel));return z
            def pointer(sel,wait=6):
                z=uia(pid,sel,False,wait);require(z.get('found'),'native control not visible '+str(sel))
                require(directed_owned_click(pid,z.get('rect')),'native control coordinate is not verified under current owned HWND')
                return z
            try:
                require(uia(pid,{'id':'winDock'},False,20).get('found'),'native bridge window unavailable')
                import psutil
                op=urllib.request.build_opener(urllib.request.ProxyHandler({}));base=None
                for s in psutil.Process(pid).net_connections(kind='tcp'):
                    if s.status!='LISTEN' or not s.laddr or s.laddr.ip!='127.0.0.1':continue
                    cand='http://127.0.0.1:'+str(s.laddr.port)
                    try:
                        with op.open(cand+'/api/vod/sources',timeout=2) as f:reg=json.load(f)
                        if {x['id'] for x in reg.get('sources',[]) if x.get('enabled')}=={af.A,af.B}:base=cand;break
                    except Exception:pass
                require(base,'embedded owned localhost server unverified')
                req=urllib.request.Request(base+'/api/sources/scan-local',data=json.dumps({'path':str(lib),'is_smb':False}).encode(),headers={'Content-Type':'application/json'})
                with op.open(req,timeout=10) as f:scan=json.load(f)
                require(scan.get('ok') and scan.get('count')==len(shapes),'expected own aspect clips not scanned')
                report['local_scan_count']=scan['count']
                for key,wh in shapes:
                    case={'source':key,'intrinsic':wh,'modes':[]}
                    try:
                        if uia(pid,{'id':'detailBackBtn'},False,2).get('found'):invoke({'id':'detailBackBtn'})
                        invoke({'name':'\u7247\u5e93'});pointer({'contains':'OWNED '+key},10);invoke({'id':'detailPlayPrimary'},10)
                        time.sleep(2)
                        for mode in ('contain','cover','fill'):
                            wake_owned_hud(pid);invoke({'id':'btnPopoverAi'})
                            selected=pointer({'name':labels[mode]});time.sleep(.45)
                            # Capture menu and requested mode, then dismiss via actual native quality button.
                            menu=shot_all(pid,out,key+'-'+mode+'-menu')
                            states={k:uia(pid,{'name':label},False,1) for k,label in labels.items()}
                            invoke({'id':'btnPopoverAi'});time.sleep(.35)
                            wins=shot_all(pid,out,key+'-'+mode+'-frame')
                            target=next((x for x in wins if '\u64ad\u653e\u5668' in x.get('title','') and x.get('file')),None)
                            require(target,'actual independent native player window capture missing')
                            sample=pixels(out/target['file'])
                            expect={'contain':{'left':'black','right':'black','top':'yellow','bottom':'magenta'},
                                    'cover':{'left':'red','right':'green','top':'blue','bottom':'blue'},
                                    'fill':{'left':'red','right':'green','top':'yellow','bottom':'magenta'}}[mode]
                            # For a 4:3 cover at 16:9 the surviving ~3% top strip can be present;
                            # sample at y6.5/92.5 should still crop it.
                            passed=all(sample[k]['class']==v for k,v in expect.items())
                            case['modes'].append({'mode':mode,'actual_pointer':True,'accessibility_before_click':selected,'states_after':states,
                                                  'actual_window':target,'pixels':sample,'expected':expect,'ok':passed,'menu':menu})
                        case['ok']=all(x['ok'] for x in case['modes'])
                        wake_owned_hud(pid);invoke({'id':'closePlayerBtn'},5);time.sleep(.4)
                    except Exception as e:
                        case.update(ok=False,error=str(e)[:320]);shot_all(pid,out,key+'-failure')
                        try:wake_owned_hud(pid);invoke({'id':'closePlayerBtn'},3)
                        except Exception:pass
                    report['cases'].append(case)
            except Exception as e:report['failure']=str(e)[:400]
            finally:
                try:report['native_close']=uia(pid,{'id':'winCloseBtn'},True,2);proc.wait(4)
                except Exception:pass
                report['shutdown']=safe_shutdown(proc)
    report['ok']=len(report['cases'])==len(shapes) and all(x.get('ok') for x in report['cases']) and report['shutdown'].get('exited')
    (out/'report.json').write_text(json.dumps(report,ensure_ascii=True,indent=2),encoding='utf8')
    print(json.dumps({'ok':report['ok'],'cases':[{'source':c['source'],'ok':c['ok'],'modes':[{'mode':m['mode'],'ok':m['ok'],'pixels':{k:v['class'] for k,v in m['pixels'].items() if k!='size'}} for m in c['modes']],'error':c.get('error')} for c in report['cases']],'failure':report.get('failure'),'shutdown':report['shutdown']},ensure_ascii=True))
    return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

