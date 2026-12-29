#!/usr/bin/env python3
"""Actual owned Windows Tao/Wry UI Automation smoke, scoped by PID and fresh E: data."""
import argparse,base64,ctypes,json,os,pathlib,re,subprocess,sys,time,urllib.request
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest
import ai_fixture as af
from ai_shared_catalog_real import long_clip
from native_desktop_smoke import windows_owned,safe_shutdown,reserve_hint
from native_desktop_diagnostic import owned_titles
def uia(pid,selector,action=False,wait=8):
    # Entire UIA lookup is scoped to this explicitly created PID's roots. No global input.
    args_json=json.dumps({'pid':int(pid),'selector':selector,'action':bool(action),'wait':int(wait)},ensure_ascii=True)
    ps=r"""
[Console]::OutputEncoding=[System.Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$a=ConvertFrom-Json 'ARGSDATA'
$root=[System.Windows.Automation.AutomationElement]::RootElement
$cond=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty,[int]$a.pid)
$clock=[Diagnostics.Stopwatch]::StartNew()
do {
 $tops=$root.FindAll([System.Windows.Automation.TreeScope]::Children,$cond)
 foreach($w in $tops){
  $nodes=$w.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
  $matches=@()
  foreach($n in $nodes){
   try {
    $c=$n.Current
    if(($a.selector.id -and $c.AutomationId -eq $a.selector.id) -or ($a.selector.name -and $c.Name -eq $a.selector.name) -or ($a.selector.contains -and $c.Name.Contains([string]$a.selector.contains))){
      if($c.IsEnabled) { $matches+=,$n }
    }
   } catch{}
  }
  # Prefer invokable accessible elements over label/image child duplicates.
  $ordered=@($matches|Sort-Object -Property @{Expression={if($_.Current.ControlType.ProgrammaticName -eq 'ControlType.Button'){0}else{1}}})
  foreach($n in $ordered){
   try{
    $c=$n.Current;$b=$c.BoundingRectangle;$result=[ordered]@{found=$true;name=$c.Name;id=$c.AutomationId;type=$c.ControlType.ProgrammaticName;invoked=$false;rect=@($b.X,$b.Y,$b.Width,$b.Height)}
    if($a.action){
     try {$pat=$null;if($n.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern,[ref]$pat)){$pat.Invoke();$result.invoked=$true}}catch{}
     if(-not $result.invoked){
      try { $pat=$null;if($n.TryGetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern,[ref]$pat)){$pat.DoDefaultAction();$result.invoked=$true} }catch{}
     }
     if(-not $result.invoked){
      $parent=$n
      for($depth=0;$depth -lt 3;$depth++){
       try{
        $parent=[System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($parent)
        if(-not $parent -or $parent.Current.AutomationId -eq 'RootWebArea'){break}
        $pat=$null;if($parent.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern,[ref]$pat)){$pat.Invoke();$result.invoked=$true;break}
       }catch{break}
      }
     }
    }
    ConvertTo-Json $result -Compress;exit 0
   }catch{}
  }
 }
 Start-Sleep -Milliseconds 250
}while($clock.Elapsed.TotalSeconds -lt $a.wait)
ConvertTo-Json @{found=$false;invoked=$false} -Compress
""".replace('ARGSDATA',args_json.replace("'","''"))
    enc=base64.b64encode(ps.encode('utf-16le')).decode('ascii')
    z=subprocess.run(['powershell.exe','-NoProfile','-NonInteractive','-EncodedCommand',enc],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=wait+15,creationflags=subprocess.CREATE_NO_WINDOW)
    try:return json.loads(z.stdout.decode('utf8'))
    except Exception:return {'found':False,'invoked':False,'error':'UIA result unparseable','code':z.returncode}

def directed_owned_click(pid,rect):
    # Use only a window-targeted message, with root PID verified; no global
    # pointer movement, no unrelated window focus or synthetic global click.
    if not rect or len(rect)!=4 or rect[2]<=0 or rect[3]<=0:return False
    from ctypes import wintypes
    import win32gui
    u=ctypes.windll.user32
    pt=(int(rect[0]+rect[2]/2),int(rect[1]+rect[3]/2))
    hwnd=win32gui.WindowFromPoint(pt)
    if not hwnd:return False
    root=win32gui.GetAncestor(hwnd,2)
    owner=wintypes.DWORD();u.GetWindowThreadProcessId(root,ctypes.byref(owner))
    if owner.value!=pid:return False
    x,y=win32gui.ScreenToClient(hwnd,pt)
    if x<0 or y<0:return False
    packed=(y<<16)|(x&0xffff)
    u.PostMessageW(hwnd,0x0201,1,packed);u.PostMessageW(hwnd,0x0202,0,packed)
    return True

def shot(pid,dest):
    from PIL import Image
    import win32gui,win32ui
    wins=sorted(windows_owned(pid),key=lambda x:x['width']*x['height'],reverse=True)
    if not wins:return False
    x=wins[0];hw=x['hwnd'];w,h=x['width'],x['height']
    dc=win32gui.GetWindowDC(hw);m=win32ui.CreateDCFromHandle(dc);mem=m.CreateCompatibleDC();bm=win32ui.CreateBitmap();bm.CreateCompatibleBitmap(m,w,h);mem.SelectObject(bm)
    try:
        ok=ctypes.windll.user32.PrintWindow(hw,mem.GetSafeHdc(),2)
        im=Image.frombuffer('RGB',(w,h),bm.GetBitmapBits(True),'raw','BGRX',0,1);im.save(dest)
        return bool(ok)
    finally:win32gui.DeleteObject(bm.GetHandle());mem.DeleteDC();m.DeleteDC();win32gui.ReleaseDC(hw,dc)

def clock_seconds(pid):
    u=uia(pid,{'id':'timeCurrent'},False,2);s=u.get('name','')
    if re.fullmatch(r'\d+(?::\d+){1,2}',s):
        n=0
        for part in s.split(':'):n=n*60+int(part)
        return n,s
    return None,s

def main():
    try:ctypes.windll.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    except Exception:pass
    storage=configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--web-root',type=pathlib.Path,required=True);p.add_argument('--local-only',action='store_true');a=p.parse_args()
    exe=a.binary.resolve(strict=True);out=a.out.resolve();web=a.web_root.resolve(strict=True)
    if storage.parent not in out.parents or not out.name.startswith('native-desktop-uia-') or storage.parent not in exe.parents or storage.parent not in web.parents:raise RuntimeError('isolated test paths required')
    out.mkdir(exist_ok=False);root=out/'fixture';root.mkdir();report={'binary_sha256':digest(exe.read_bytes()),'scope':'actual native window, UIA scoped to own process, synthetic silent local media, no user data','checks':{},'ok':False}
    sys.path.insert(0,str(ROOT/'scripts'));from test_ai_catalog_layout import prepare_layout_fixture
    prepare_layout_fixture(af);af.A_ROWS[:]=[('7000',94,'OWNED Native Movie'),('7001',41,'OWNED Native AI')];af.B_ROWS[:]=[]
    media=long_clip(root)
    with af.serve_ai(root,clip=media) as (fixture,origin):
        profile=out/'profile';af.seed_only_fixture(profile,origin);wv=profile/'wv';wv.mkdir()
        env=dict(os.environ,CINEMA_DATA_DIR=str(profile/'db'),CINEMA_WEB_ROOT=str(web),WEBVIEW2_USER_DATA_FOLDER=str(wv),
          WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--disable-background-networking --proxy-server={origin} --proxy-bypass-list=127.0.0.1;localhost',
          HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',HOME=str(profile),USERPROFILE=str(profile),LOCALAPPDATA=str(profile),APPDATA=str(profile),
          XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(profile),TEMP=str(profile),TMP=str(profile),TMPDIR=str(profile))
        with (out/'owned-process.log').open('wb') as log:
            proc=subprocess.Popen([str(exe)],cwd=exe.parent,env=env,stdout=log,stderr=subprocess.STDOUT);report['pid']=proc.pid
            try:
                pid=proc.pid
                report['checks']['window_native_bridge_controls']=uia(pid,{'id':'winDock'},False,20)
                if not report['checks']['window_native_bridge_controls']['found']:raise RuntimeError('actual native desktop controls unavailable')
                def act(label,selector,wait=10):
                    if selector.get('contains','').startswith('OWNED'):
                        r=uia(pid,selector,False,wait);report['checks'][label]=r
                        if r.get('found') and directed_owned_click(pid,r.get('rect')):
                            r['directed_owned_window_click']=True
                            return
                        raise RuntimeError('owned card is not safely hittable by its native window')
                    r=uia(pid,selector,True,wait);report['checks'][label]=r
                    if not r.get('invoked'):raise RuntimeError('native UIA cannot invoke '+label)
                def clock(label):
                    deadline=time.monotonic()+25;seen=[]
                    while time.monotonic()<deadline:
                        val,raw=clock_seconds(pid);seen.append({'clock_seconds':val,'accessible_text':raw})
                        if val is not None and val>=2:
                            report['checks'][label]={'advancing_media_clock':True,'samples':seen,'frame_proof':'clock only; no decoded-frame API via UIA'}
                            return
                        time.sleep(.35)
                    report['checks'][label]={'advancing_media_clock':False,'samples':seen};raise RuntimeError('native UI did not expose advancing clock')
                if a.local_only:
                    import psutil
                    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
                    base=None
                    for socketinfo in psutil.Process(pid).net_connections(kind='tcp'):
                        if socketinfo.status!='LISTEN' or not socketinfo.laddr or socketinfo.laddr.ip!='127.0.0.1':continue
                        candidate='http://127.0.0.1:'+str(socketinfo.laddr.port)
                        try:
                            with opener.open(candidate+'/api/vod/sources',timeout=2) as f:cfg=json.load(f)
                            if {x['id'] for x in cfg.get('sources',[]) if x.get('enabled')}=={af.A,af.B}:base=candidate;break
                        except Exception:pass
                    if not base:raise RuntimeError('isolated owned embedded server could not be verified')
                    lib=root/'owned-library';lib.mkdir();(lib/'OWNED_Native_Synthetic_2026.mp4').write_bytes(media)
                    req=urllib.request.Request(base+'/api/sources/scan-local',data=json.dumps({'path':str(lib),'is_smb':False}).encode(),headers={'Content-Type':'application/json'})
                    with opener.open(req,timeout=8) as f:scan=json.load(f)
                    report['checks']['native_local_scan']={'ok':scan.get('ok'),'count':scan.get('count')}
                    if not scan.get('ok') or not scan.get('count'):raise RuntimeError('actual embedded local library scan failed')
                    act('native_library_nav',{'name':'\u7247\u5e93'})
                    report['checks']['native_library_card_accessible']=uia(pid,{'contains':'OWNED'},False,10)
                    act('native_local_exact_card',{'contains':'OWNED'});act('native_local_play',{'id':'detailPlayPrimary'});clock('native_local_clock')
                else:
                    act('movie_nav',{'name':'\u7535\u5f71'});act('movie_exact_card',{'contains':'OWNED Native Movie'});act('movie_play',{'id':'detailPlayPrimary'});clock('movie_clock')
                shot(pid,out/'owned-native-playing-movie.png')
                act('video_fit_menu',{'id':'btnPopoverAi'});act('video_fit_cover',{'contains':'\u586b\u5145\uff1a\u7b49\u6bd4'});shot(pid,out/'owned-native-fit.png')
                act('native_fullscreen',{'id':'fullscreenBtn'});time.sleep(.5);report['checks']['fullscreen_windows']=owned_titles(pid)
                act('native_fullscreen_restore',{'id':'fullscreenBtn'})
                try:
                    act('native_small_window',{'id':'playerPipBtn'});time.sleep(.5);report['checks']['small_windows']=owned_titles(pid)
                    if uia(pid,{'id':'miniPipExpandBtn'},False,2).get('found'):act('small_window_restore',{'id':'miniPipExpandBtn'})
                except Exception as e:report['checks']['small_window_unverified']=str(e)
                act('close_owned_player',{'id':'closePlayerBtn'});time.sleep(.4)
                if not a.local_only:
                    if uia(pid,{'id':'detailBackBtn'},False,2).get('found'):act('back_catalog',{'id':'detailBackBtn'})
                    act('ai_nav',{'name':'AI \u77ed\u5267'});act('ai_exact_card',{'contains':'OWNED Native AI'});act('ai_play',{'id':'detailPlayPrimary'});clock('ai_clock')
                    shot(pid,out/'owned-native-playing-ai.png')
                report['ok']=True
            except Exception as e:report['failure']=str(e)[:400]
            finally:
                try:report['checks']['native_close_bridge']=uia(proc.pid,{'id':'winCloseBtn'},True,2);proc.wait(4)
                except Exception:pass
                report['shutdown']=safe_shutdown(proc)
        with fixture.lock:report['blocked_outbound_proxy_attempts']=len(fixture.denied)
    (out/'report.json').write_text(json.dumps(report,ensure_ascii=True,indent=2))
    print(json.dumps(report,ensure_ascii=True));return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

