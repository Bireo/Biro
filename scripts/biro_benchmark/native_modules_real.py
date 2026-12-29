#!/usr/bin/env python3
"""Owned Windows native Biro module smoke: actual Wry/UIA, own synthetic E: fixtures, no user data."""
import argparse,base64,contextlib,ctypes,json,os,pathlib,re,shutil,sqlite3,subprocess,sys,time,urllib.request
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest,cmd
import ai_fixture as af
from native_desktop_uia_smoke import uia,directed_owned_click,shot_all,wake_owned_hud
from native_desktop_smoke import safe_shutdown
from native_desktop_diagnostic import owned_titles
from PIL import Image,ImageChops,ImageStat
from api_contract import require

DUMMY_TITLE='OWNED MultiTrack'
def media_fixture(folder):
    folder.mkdir()
    a=folder/'owned-a.srt';b=folder/'owned-b.srt'
    a.write_text('1\n00:00:00,000 --> 00:01:59,000\nOWNED SUBTITLE A\n',encoding='utf8')
    b.write_text('1\n00:00:00,000 --> 00:01:59,000\nOWNED SUBTITLE B\n',encoding='utf8')
    media=folder/'OWNED_MultiTrack_2026.mp4'
    # Pure synthetic video and two quiet isolated tones; no song/music or other media.
    cmd(['ffmpeg','-v','error','-nostdin','-f','lavfi','-i','testsrc2=size=320x180:rate=24:duration=120',
         '-f','lavfi','-i','sine=frequency=440:sample_rate=48000:duration=120,volume=0.10',
         '-f','lavfi','-i','sine=frequency=880:sample_rate=48000:duration=120,volume=0.10',
         '-i',str(a),'-i',str(b),'-map','0:v','-map','1:a','-map','2:a','-map','3:s','-map','4:s',
         '-c:v','libx264','-threads','1','-pix_fmt','yuv420p','-profile:v','baseline','-bf','0','-g','24',
         '-c:a','aac','-b:a','64k','-c:s','mov_text',
         '-metadata:s:a:0','language=eng','-metadata:s:a:0','title=OWNED Tone 440','-metadata:s:a:1','language=jpn','-metadata:s:a:1','title=OWNED Tone 880',
         '-metadata:s:s:0','language=eng','-metadata:s:s:0','title=OWNED Subtitle A','-metadata:s:s:1','language=chi','-metadata:s:s:1','title=OWNED Subtitle B',
         '-t','120','-movflags','+faststart',str(media)])
    # Also place an external sidecar only for the same fixture movie.
    (folder/'OWNED_MultiTrack_2026.en.srt').write_text(a.read_text(encoding='utf8'),encoding='utf8')
    return media

def children(pid,container):
    payload=json.dumps({'pid':int(pid),'id':container})
    ps=r"""
[Console]::OutputEncoding=[System.Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$a=ConvertFrom-Json 'PAYLOAD'
$root=[System.Windows.Automation.AutomationElement]::RootElement
$pc=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty,[int]$a.pid)
$ic=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::AutomationIdProperty,[string]$a.id)
$rows=@()
foreach($w in $root.FindAll([System.Windows.Automation.TreeScope]::Children,$pc)){
 $g=$w.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$ic)
 if(-not $g){continue}
 foreach($n in $g.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)){
  try{
   $c=$n.Current;$b=$c.BoundingRectangle
   if(-not $c.Name -or $c.IsOffscreen){continue}
   $x=[ordered]@{name=$c.Name;id=$c.AutomationId;type=$c.ControlType.ProgrammaticName;enabled=$c.IsEnabled;rect=@($b.X,$b.Y,$b.Width,$b.Height)}
   $pat=$null;try{if($n.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern,[ref]$pat)){$x.toggle=$pat.Current.ToggleState.ToString()}}catch{}
   $rows+=,$x
   if($rows.Count -ge 120){break}
  }catch{}
 }
}
ConvertTo-Json -InputObject $rows -Depth 4 -Compress
""".replace('PAYLOAD',payload)
    enc=base64.b64encode(ps.encode('utf-16le')).decode()
    p=subprocess.run(['powershell.exe','-NoProfile','-NonInteractive','-EncodedCommand',enc],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=15,creationflags=subprocess.CREATE_NO_WINDOW)
    try:return json.loads(p.stdout.decode('utf8'))
    except Exception:return []

def owned_key(pid,rect,vk):
    # No global SendInput, no cursor movement, validate native root PID for both mouse/keyboard target.
    from ctypes import wintypes
    import win32gui
    pt=(int(rect[0]+rect[2]/2),int(rect[1]+rect[3]/2))
    hwnd=win32gui.WindowFromPoint(pt)
    if not hwnd:return False
    owner=wintypes.DWORD();u=ctypes.windll.user32;u.GetWindowThreadProcessId(win32gui.GetAncestor(hwnd,2),ctypes.byref(owner))
    if owner.value!=pid:return False
    u.PostMessageW(hwnd,0x0100,int(vk),1);u.PostMessageW(hwnd,0x0101,int(vk),0xC0000001)
    return True

class Native:
    def __init__(self,proc,base,out,report):self.proc=proc;self.pid=proc.pid;self.base=base;self.out=out;self.report=report
    def get(self,path):
        op=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with op.open(self.base+path,timeout=15) as f:return json.load(f)
    def post(self,path,body):
        op=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        req=urllib.request.Request(self.base+path,data=json.dumps(body).encode(),headers={'Content-Type':'application/json'})
        with op.open(req,timeout=20) as f:return json.load(f)
    def pointer(self,selector,wait=6):
        z=uia(self.pid,selector,False,wait);require(z.get('found') and z.get('rect'),'actual native element unavailable '+str(selector))
        require(directed_owned_click(self.pid,z['rect']),'element coordinate is not inside owned foreground root')
        return z
    def invoke(self,selector,wait=6):
        z=uia(self.pid,selector,True,wait)
        if not z.get('invoked'):
            return self.pointer(selector,wait)
        return z
    def by(self,id,wait=6):return self.invoke({'id':id},wait)
    def named(self,name,wait=6):return self.invoke({'name':name},wait)
    def label(self,s,wait=6):return self.invoke({'contains':s},wait)
    def found(self,id,wait=2):return uia(self.pid,{'id':id},False,wait)
    def player_menu(self,id):
        wake_owned_hud(self.pid);return self.by(id,6)
    def shots(self,label):return shot_all(self.pid,self.out,label)
    def frame(self,label):
        captures=self.shots(label);r=next((x for x in captures if '\u64ad\u653e\u5668' in x.get('title','') and x.get('file')),None)
        require(r,'actual owned player window unavailable')
        im=Image.open(self.out/r['file']).convert('RGB');w,h=im.size
        q=im.crop((int(w*.25),int(h*.25),int(w*.75),int(h*.75)))
        colors=q.resize((32,32)).getcolors(1024)
        require(colors and len(colors)>5,'actual player central synthetic pixels not rendered')
        return {'file':r['file'],'window':[w,h],'center_distinct_colors':len(colors)}
    def play_local(self,title=DUMMY_TITLE):
        self.named('\u7247\u5e93',8);self.pointer({'contains':title},12);self.by('detailPlayPrimary',10);time.sleep(2)
        return self.frame('local-first-frame')
    def close_player(self):
        wake_owned_hud(self.pid)
        if self.found('closePlayerBtn',3).get('found'):self.by('closePlayerBtn');time.sleep(.35)
    def step(self,label,fn):
        x={'name':label}
        try:
            y=fn();x.update(y if isinstance(y,dict) else {'result':y});x.setdefault('ok',True)
        except Exception as e:x.update(ok=False,error=str(e)[:300]);x['diagnostic_windows']=self.shots('failure-'+re.sub(r'[^A-Za-z0-9]+','-',label)[:55])
        self.report['steps'].append(x);print(json.dumps(x,ensure_ascii=True),flush=True);return x.get('ok',False)
    def library(self):
        o=self.get('/api/library')
        return o.get('items') or o.get('library') or []

def core(n,lib):
    def scan_ui():
        n.by('openProfileBtn');n.label('\u5a92\u4f53\u670d\u52a1\u5668\u4e0e\u672c\u5730\u5e93')
        z=uia(n.pid,{'id':'srcLocalPath'},False,8,value=str(lib));require(z.get('value_set'),'Native UIA local-path field not editable')
        r=n.by('hubScanLocalBtn')
        time.sleep(.8);items=n.library();require(any(DUMMY_TITLE.casefold() in str(i.get('title','')).casefold() for i in items),'native UI initiated scan did not yield fixture')
        return {'set_path_by_actual_UIA':True,'scan_button_invoked':bool(r.get('invoked',True)),'indexed_items':len(items),'windows':n.shots('core-ui-scan')}
    if not n.step('core-ui-local-scan',scan_ui):
        n.step('fallback-embedded-scan-separate-from-UI',lambda:n.post('/api/sources/scan-local',{'path':str(lib),'is_smb':False}))
    def search():
        n.by('openSearchBtn');z=uia(n.pid,{'id':'searchInput'},False,8,value='OWNED Multi')
        require(z.get('value_set'),'native search input not editable')
        time.sleep(.8)
        suggest=uia(n.pid,{'id':'searchSuggestOption0'},False,2)
        n.by('submitSearchBtn');time.sleep(.5)
        exact=uia(n.pid,{'contains':DUMMY_TITLE},False,10)
        require(exact.get('found'),'exact owned search result not rendered in native app')
        return {'suggest_option_available':bool(suggest.get('found')),'exact_result':exact.get('name'),'windows':n.shots('core-search')}
    found=n.step('core-native-search-and-explicit-result',search)
    def favorite():
        n.pointer({'contains':DUMMY_TITLE},8);n.by('detailFavBtn');time.sleep(.45)
        r=n.get('/api/user-state');items=r.get('state',{}).get('favorites') or []
        # UI button actual accessible state is also captured; API schemas vary.
        f=uia(n.pid,{'id':'detailFavBtn'},False,5)
        picked=bool(items) or '\u5df2\u6536\u85cf' in f.get('name','')
        require(picked,'native favorite did not appear in UI/backend')
        return {'favorite_count':len(items),'button':f.get('name'),'windows':n.shots('core-favorite')}
    if found:n.step('core-native-favorite',favorite)
    def appearance():
        if n.found('detailBackBtn').get('found'):n.by('detailBackBtn')
        n.by('openProfileBtn');n.by('profOpenSettingsBtn')
        n.pointer({'name':'\u6d45\u8272'},8);time.sleep(.55)
        r=n.get('/api/settings');d=r.get('settings',r)
        require(d.get('theme')=='light','native theme choice not persisted')
        shot=n.shots('core-light-theme')
        n.pointer({'name':'\u6df1\u8272'},8);time.sleep(.3)
        q=n.get('/api/settings');require(q.get('settings',q).get('theme')=='dark','dark restore failed')
        return {'theme_light_then_dark_persisted':True,'windows':shot}
    n.step('core-appearance-settings',appearance)
    def packs():
        if n.found('settingsBackProfileBtn').get('found'):n.by('settingsBackProfileBtn')
        else:n.by('openProfileBtn')
        n.label('AI \u753b\u8d28\u6269\u5c55\u5305',8)
        a=n.found('resourcePacksHost',12);require(a.get('found'),'actual native pack host not present')
        return {'read_only_pack_list':True,'visible_controls':children(n.pid,'resourcePacksHost')[:50],'windows':n.shots('core-extension-manager'),'downloads':'not initiated by this test'}
    n.step('core-native-extension-manager',packs)

def pixel_difference(out,a,b):
    # Actual native window screenshots, central moving region not HUD.
    im1=Image.open(out/a).convert('RGB');im2=Image.open(out/b).convert('RGB')
    w,h=im1.size
    if im1.size!=im2.size:return None
    box=(int(w*.27),int(h*.27),int(w*.73),int(h*.73))
    return sum(ImageStat.Stat(ImageChops.difference(im1.crop(box),im2.crop(box))).mean)/3

def player(n,lib):
    n.step('embedded-own-fixture-scan',lambda:n.post('/api/sources/scan-local',{'path':str(lib),'is_smb':False}))
    if not n.step('native-player-actual-rendered-frame',lambda:n.play_local()):return
    def pause_resume():
        wake_owned_hud(n.pid);n.by('playPauseBtn');time.sleep(.35);a=n.frame('pause-a')
        time.sleep(.7);b=n.frame('pause-b')
        wake_owned_hud(n.pid);n.by('playPauseBtn');time.sleep(.35);c=n.frame('resume-a')
        time.sleep(.8);d=n.frame('resume-b')
        p=pixel_difference(n.out,a['file'],b['file']);r=pixel_difference(n.out,c['file'],d['file'])
        require(p is not None and r is not None and p<r and r>1,'actual paused vs resumed image did not distinguish')
        return {'paused_pixel_delta':p,'resumed_pixel_delta':r,'files':[x['file'] for x in (a,b,c,d)]}
    n.step('native-play-pause-resume',pause_resume)
    def seek():
        wake_owned_hud(n.pid);z=n.found('seekTrack',5);rect=z.get('rect');require(rect,'native seek rail unavailable')
        r=list(rect);r[0]+=r[2]*.24;r[2]=4
        require(directed_owned_click(n.pid,r),'native seek physical target not owned')
        time.sleep(.6);return n.frame('native-seek-half')
    n.step('native-seek-actual-pointer-quarter',seek)
    def tracks():
        n.player_menu('btnPopoverTracks');time.sleep(.7)
        subs=children(n.pid,'subTrackList');audio=children(n.pid,'audioTrackList')
        out={'subtitle_controls':subs,'audio_controls':audio,'before_windows':n.shots('tracks-before')}
        def candidate(rows):
            valid=[x for x in rows if x.get('enabled') and x.get('type')=='ControlType.Button' and '\u5173\u95ed' not in x.get('name','')]
            return valid
        sub=candidate(subs);aud=candidate(audio)
        if sub:
            chosen=next((x for x in sub if ('OWNED' in x['name'] or '\u82f1' in x['name'] or '\u5b57\u5e55 1' in x['name'])),sub[0])
            out['subtitle_selected']=chosen['name'];require(directed_owned_click(n.pid,chosen['rect']),'subtitle control pointer not owned')
            time.sleep(1.2);out['subtitle_after']=children(n.pid,'subTrackList');out['subtitle_frame']=n.frame('subtitle-real-frame')
        else:out['subtitle_note']='no surfaced track; FFmpeg/embedded subtitle capability unverified'
        if len(aud)>1:
            current_audio=children(n.pid,'audioTrackList')
            if not current_audio:
                n.player_menu('btnPopoverTracks');current_audio=children(n.pid,'audioTrackList')
            aud=candidate(current_audio) or aud
            chosen=next((x for x in aud if ('880' in x['name'] or '\u65e5' in x['name'])),aud[-1])
            out['audio_selected']=chosen['name'];require(directed_owned_click(n.pid,chosen['rect']),'audio control pointer not owned')
            time.sleep(2.0);out['audio_after']=children(n.pid,'audioTrackList');out['audio_frame']=n.frame('audio-selected-frame')
        else:out['audio_note']='no alternative audio surfaced; actual audible track switch not verified'
        out['after_windows']=n.shots('tracks-after-menu')
        # Do not claim audible switch from a UI click; isolated DB selection and UI states are distinct.
        out['ok']=bool(sub and len(aud)>1);return out
    n.step('native-embedded-subtitle-audio-controls',tracks)
    def danmaku():
        wake_owned_hud(n.pid);n.by('btnPopoverDanmaku');before=n.found('toggleDanmakuChk',5)
        x=uia(n.pid,{'id':'toggleDanmakuChk'},False,5,toggle=True)
        after=n.found('toggleDanmakuChk',3)
        if not x.get('toggled'):
            n.pointer({'id':'toggleDanmakuChk'});after=n.found('toggleDanmakuChk',3)
        require(before.get('toggle')!=after.get('toggle') or x.get('toggled'),'toggle change not evidenced')
        shot=n.shots('danmaku-off-or-on')
        uia(n.pid,{'id':'toggleDanmakuChk'},False,3,toggle=True)
        return {'before':before.get('toggle'),'after':after.get('toggle'),'source_badge':n.found('danmakuSourceBadge',2).get('name'),'windows':shot}
    n.step('native-danmaku-toggle-capability',danmaku)
    def speed_volume():
        wake_owned_hud(n.pid);n.by('btnPopoverSpeed');buttons=children(n.pid,'speedMenuList')
        target=n.pointer({'contains':'1.25'},5)
        time.sleep(.35);wake_owned_hud(n.pid)
        v0=n.found('volumeSlider',3);v=uia(n.pid,{'id':'volumeSlider'},False,4,range_value=.32);v1=n.found('volumeSlider',3)
        return {'speed_button':target.get('name'),'speed_menu':buttons,'volume_before':v0.get('range_value'),'volume_set':v.get('range_set'),'volume_after':v1.get('range_value'),'windows':n.shots('native-speed-volume')}
    n.step('native-speed-volume-controls',speed_volume)
    def quality():
        wake_owned_hud(n.pid);n.by('btnPopoverAi');snap=n.shots('native-quality-capability-before')
        fit=n.pointer({'name':'\u94fa\u6ee1\uff1a\u62c9\u4f38\u753b\u9762'});time.sleep(.3)
        fit_after=uia(n.pid,{'name':'\u94fa\u6ee1\uff1a\u62c9\u4f38\u753b\u9762'},False,3)
        # Requested/effective via read-only visible runtime diagnostics; player agent measures actual enhancement effects.
        request={}
        for name in ('\u8f7b\u91cf\u901a\u7528','\u5e73\u6ed1'):
            try:z=n.pointer({'name':name},5);request[name]=z.get('name')
            except Exception as e:request[name]='unavailable:'+str(e)[:100]
        return {'fit_toggle':fit_after.get('toggle'),'requested_controls':request,'before_windows':snap,'after_windows':n.shots('native-quality-capability-after'),'scope':'actual native control activation only; no effective GPU FPS claim'}
    n.step('native-quality-capability-requests',quality)
    def keyboard():
        wake_owned_hud(n.pid);b=n.found('playPauseBtn',4);require(b.get('rect'),'owned player key target missing')
        require(owned_key(n.pid,b['rect'],0x20),'space key target unsafe')
        time.sleep(.4);a=n.frame('keyboard-space-a');time.sleep(.6);c=n.frame('keyboard-space-b')
        require(owned_key(n.pid,b['rect'],0x20),'resume key target unsafe')
        time.sleep(.4);d=n.frame('keyboard-resume-a');time.sleep(.7);e=n.frame('keyboard-resume-b')
        p=pixel_difference(n.out,a['file'],c['file']);q=pixel_difference(n.out,d['file'],e['file'])
        require(p is not None and q is not None and p<q and q>1,'native directed-key actual playback state not verified')
        return {'pause_delta':p,'resume_delta':q}
    n.step('native-directed-keyboard-space',keyboard)
    def presentation():
        wake_owned_hud(n.pid);n.by('fullscreenBtn');time.sleep(.45);full=n.shots('module-native-fullscreen')
        n.by('fullscreenBtn');time.sleep(.35);restore=n.shots('module-native-restore')
        wake_owned_hud(n.pid);n.by('playerPipBtn');time.sleep(.45);pip=n.shots('module-native-pip')
        n.by('miniPipExpandBtn');time.sleep(.35)
        return {'fullscreen_windows':full,'restored_windows':restore,'pip_windows':pip}
    n.step('native-fullscreen-and-pip',presentation)
    n.close_player()

def series(n):
    for view,title in (('AI \u77ed\u5267','OWNED Native AI Series'),('\u5267\u96c6','OWNED Native Series')):
        def select():
            if n.found('detailBackBtn').get('found'):n.by('detailBackBtn')
            n.named(view,10);n.pointer({'contains':title},15);n.by('detailPlayPrimary',10);time.sleep(2)
            frame=n.frame('series-first-'+('ai' if view.startswith('AI') else 'normal'))
            wake_owned_hud(n.pid);n.by('btnPopoverEpisodes',8);rows=children(n.pid,'playerEpisodeList')
            choices=[x for x in rows if x.get('type')=='ControlType.Button' and x.get('enabled')]
            require(len(choices)>=2,'native episode controls not available')
            target=choices[1];require(directed_owned_click(n.pid,target['rect']),'episode selection target not owned')
            time.sleep(1.5);selected=n.frame('series-second-'+('ai' if view.startswith('AI') else 'normal'))
            n.close_player()
            return {'episode_buttons':choices,'selected_second':target.get('name'),'first_frame':frame,'second_frame':selected}
        n.step('native-series-episode-'+('ai' if view.startswith('AI') else 'ordinary'),select)

def extensions(n,lib):
    n.step('extensions-owned-HEVC-and-spoken-index',lambda:n.post('/api/sources/scan-local',{'path':str(lib),'is_smb':False}))
    def compatibility():
        n.named('\u7247\u5e93',8);n.pointer({'contains':'OWNED HEVC Compatibility'},12);n.by('detailPlayPrimary',10)
        time.sleep(1.5);initial={}
        try:initial=n.frame('hevc-before-forced-compatibility')
        except Exception as e:initial={'initial_not_rendered':str(e)[:100]}
        wake_owned_hud(n.pid);n.by('btnPopoverMore',8);n.by('btnMoreDecode',8)
        selected=n.pointer({'name':'\u517c\u5bb9\u8f6c\u7801'},6);time.sleep(3)
        frame=n.frame('hevc-actual-compatibility-frame')
        state=n.found('decodeRouteState',2);telemetry=n.found('decodeTelemetryLine',2)
        return {'initial':initial,'actual_requested_route_control':selected.get('name'),'visible_decode_route_state':state.get('name'),
                'visible_decode_telemetry':telemetry.get('name'),'actual_rendered_frame':frame,'note':'route requested through real native UI; effective backend not inferred solely from click'}
    n.step('native-FFmpeg-HEVC-compatibility-route',compatibility)
    n.close_player()
    def whisper():
        if n.found('detailBackBtn',2).get('found'):n.by('detailBackBtn')
        n.named('\u7247\u5e93',8);n.pointer({'contains':'OWNED Spoken Test'},12);n.by('detailPlayPrimary',10)
        time.sleep(1.2);initial=n.frame('whisper-own-spoken-source-frame')
        wake_owned_hud(n.pid);n.by('btnPopoverTracks',8)
        consent=n.found('whisperOnlineConsent',4)
        require(consent.get('toggle')!='On','online translation unexpectedly enabled; refuse to run')
        requested=n.pointer({'name':'\u539f\u6587\u5b57\u5e55'},8);time.sleep(.8)
        status=n.found('whisperSubStatus',5)
        return {'actual_rendered_source':initial,'original_mode_control':requested.get('name'),'online_consent_before':consent.get('toggle'),
                'status':status.get('name'),'windows':n.shots('whisper-native-original-mode'),
                'scope':'fresh unprovisioned profile; do not claim transcription unless verified pack installed and completed'}
    n.step('native-Whisper-original-offline-gate',whisper)
    n.close_player()

def main():
    try:ctypes.windll.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    except Exception:pass
    store=configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=pathlib.Path);p.add_argument('--web-root',type=pathlib.Path,required=True);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--phase',choices=('core','player','series','extensions'),required=True);p.add_argument('--fixture',type=pathlib.Path);a=p.parse_args()
    exe=a.binary.resolve(strict=True);web=a.web_root.resolve(strict=True);out=a.out.resolve()
    if store.parent not in out.parents or not out.name.startswith('native-modules-') or store.parent not in exe.parents or store.parent not in web.parents:raise RuntimeError('explicit isolated E copied native + Web required')
    out.mkdir(exist_ok=False);root=out/'fixture';root.mkdir();lib=root/'library'
    if a.fixture:
        src=a.fixture.resolve(strict=True);manifest=json.loads((src/'manifest.json').read_text())
        if store.parent not in src.parents:raise RuntimeError('fixture must be owned E: generated media')
        key='multi/OWNED_MultiTrack_2026.mp4';mf=src/key
        require(digest(mf.read_bytes())==manifest['files'][key]['sha256'],'fixture hash mismatch')
        if a.phase=='extensions':
            lib.mkdir();hevc=src/'OWNED_HEVC_Compatibility_2026.mkv';spoken=src/'OWNED_Spoken_Test_2026.mp4'
            for f in (hevc,spoken):require(digest(f.read_bytes())==manifest['files'][f.name]['sha256'],'fixture hash mismatch')
            # Repeat only the owned 12s synthetic stream by copy to give time for actual UI interaction.
            cmd(['ffmpeg','-v','error','-nostdin','-stream_loop','3','-i',str(hevc),'-map','0','-t','45','-c','copy',str(lib/hevc.name)])
            shutil.copyfile(spoken,lib/spoken.name);media=lib/spoken.name
        else:
            shutil.copytree(src/'multi',lib);media=lib/mf.name
    else:media=media_fixture(lib)
    sys.path.insert(0,str(ROOT/'scripts'));from test_ai_catalog_layout import prepare_layout_fixture
    prepare_layout_fixture(af)
    af.A_ROWS[:]=[('7100',92,'OWNED Native Series'),('7101',41,'OWNED Native AI Series'),('7102',94,'OWNED Native Online Movie')];af.B_ROWS[:]=[]
    rep={'phase':a.phase,'same_source_native_sha256':digest(exe.read_bytes()),'scope':'actual owned Windows native UI, synthetic files and local mock only, no original data or real external music','steps':[]}
    with af.serve_ai(root,clip=media.read_bytes()) as (_,origin):
        profile=out/'profile';af.seed_only_fixture(profile,origin);wv=profile/'wv';wv.mkdir()
        env=dict(os.environ,CINEMA_DATA_DIR=str(profile/'db'),CINEMA_WEB_ROOT=str(web),WEBVIEW2_USER_DATA_FOLDER=str(wv),
          WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--disable-background-networking --proxy-server={origin} --proxy-bypass-list=127.0.0.1;localhost',
          HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',HOME=str(profile),USERPROFILE=str(profile),LOCALAPPDATA=str(profile),APPDATA=str(profile),TEMP=str(profile),TMP=str(profile),TMPDIR=str(profile),XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(profile))
        with (out/'owned-process.log').open('wb') as log:
            proc=subprocess.Popen([str(exe)],cwd=exe.parent,env=env,stdout=log,stderr=subprocess.STDOUT);rep['pid']=proc.pid
            try:
                require(uia(proc.pid,{'id':'winDock'},False,20).get('found'),'not actual native Wry desktop')
                import psutil
                op=urllib.request.build_opener(urllib.request.ProxyHandler({}));base=None
                for c in psutil.Process(proc.pid).net_connections(kind='tcp'):
                    if c.status!='LISTEN' or not c.laddr or c.laddr.ip!='127.0.0.1':continue
                    u='http://127.0.0.1:'+str(c.laddr.port)
                    try:
                        with op.open(u+'/api/vod/sources',timeout=2) as f:cfg=json.load(f)
                        if {s['id'] for s in cfg.get('sources',[]) if s.get('enabled')}=={af.A,af.B}:base=u;break
                    except Exception:pass
                require(base,'embedded own source registry not verified')
                n=Native(proc,base,out,rep)
                try:n.post('/api/settings',{'deviceName':'OWNED Native Test Device','rememberProgress':True})
                except Exception:pass
                {'core':lambda:core(n,lib),'player':lambda:player(n,lib),'series':lambda:series(n),'extensions':lambda:extensions(n,lib)}[a.phase]()
            except Exception as e:rep['fatal']=str(e)[:400]
            finally:
                try:rep['native_close_bridge']=uia(proc.pid,{'id':'winCloseBtn'},True,3);proc.wait(4)
                except Exception:pass
                rep['shutdown']=safe_shutdown(proc)
        with sqlite3.connect((profile/'db/cinema.db').as_uri()+'?mode=ro',uri=True) as c:
            rep['own_synthetic_progress']=[{'position_ms':p,'duration_ms':d,'completed':bool(z),'audio_track':at,'subtitle_track':st} for p,d,z,at,st in c.execute('select position_ms,duration_ms,completed,selected_audio_track,selected_subtitle_track from watch_progress')]
            rep['own_episode_progress']=[{k:json.loads(x[0]).get(k) for k in ('position_ms','duration_ms','completed','episode_index')} for x in c.execute('select payload_json from episode_progress')]
    rep['ok']=not rep.get('fatal') and all(x.get('ok') for x in rep['steps']) and rep['shutdown'].get('exited')
    (out/'report.json').write_text(json.dumps(rep,ensure_ascii=True,indent=2))
    print(json.dumps({'phase':a.phase,'ok':rep['ok'],'steps':[{'name':s['name'],'ok':s.get('ok'),'error':s.get('error')} for s in rep['steps']],'fatal':rep.get('fatal'),'shutdown':rep['shutdown'],'progress':rep['own_synthetic_progress']},ensure_ascii=True))
    return 0 if rep['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

