#!/usr/bin/env python3
"""Targeted owned native Biro diagnostics. Never interact with another process/window."""
import argparse,contextlib,ctypes,json,os,pathlib,subprocess,sys,tempfile,time
from ctypes import wintypes
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest
import ai_fixture as af
from ai_shared_catalog_real import long_clip
from native_desktop_smoke import windows_owned,safe_shutdown,reserve_hint

def owned_titles(pid):
    items=windows_owned(pid);u=ctypes.windll.user32
    for x in items:
        n=u.GetWindowTextLengthW(x['hwnd']);b=ctypes.create_unicode_buffer(max(1,n+1));u.GetWindowTextW(x['hwnd'],b,len(b))
        # PID uniquely identifies this synthetic app; no other process window title is read.
        x['title']=b.value[:100]
    return items
def ui_tree(pid):
    # UI Automation is scoped to roots whose ProcessId equals this test-owned launcher.
    # Descendants may belong to its WebView2 renderer but cannot belong to other top-level windows.
    ps=r"""
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$pidOwned=PIDMARK
$root=[System.Windows.Automation.AutomationElement]::RootElement
$cond=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty,$pidOwned)
$tops=$root.FindAll([System.Windows.Automation.TreeScope]::Children,$cond)
$result=@()
foreach($w in $tops){
 $row=[ordered]@{title=$w.Current.Name;children=@()}
 $nodes=$w.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
 $j=0
 foreach($n in $nodes){
  if($j -ge 180){break}
  try{
   $c=$n.Current
   if($c.Name -or $c.AutomationId){
    $row.children+= [ordered]@{name=$c.Name;id=$c.AutomationId;type=$c.ControlType.ProgrammaticName;enabled=$c.IsEnabled;}
    $j++
   }
  }catch{}
 }
 $result+=,$row
}
ConvertTo-Json -InputObject $result -Depth 5 -Compress
""".replace('PIDMARK',str(int(pid)))
    try:
        t=subprocess.run(['powershell.exe','-NoProfile','-NonInteractive','-Command',ps],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=12,creationflags=subprocess.CREATE_NO_WINDOW)
        return json.loads(t.stdout.decode('utf8',errors='replace')) if t.returncode==0 and t.stdout else {'error':'UIA command failed','code':t.returncode}
    except Exception as e:return {'error':type(e).__name__}
def main():
    storage=configure_bench_storage();p=argparse.ArgumentParser();p.add_argument('binary',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--web-root',type=pathlib.Path,required=True);a=p.parse_args()
    exe=a.binary.resolve(strict=True);out=a.out.resolve();web=a.web_root.resolve(strict=True)
    if storage.parent not in out.parents or not out.name.startswith('native-desktop-diagnostic-') or storage.parent not in exe.parents or storage.parent not in web.parents:raise RuntimeError('isolated test paths required')
    out.mkdir(exist_ok=False);root=out/'fixture';root.mkdir();report={'server_sha256':digest(exe.read_bytes()),'scope':'actual owned native window test using synthetic loopback only'}
    sys.path.insert(0,str(ROOT/'scripts'));from test_ai_catalog_layout import prepare_layout_fixture
    prepare_layout_fixture(af)
    with af.serve_ai(root,clip=long_clip(root)) as (_,origin):
        profile=out/'profile';af.seed_only_fixture(profile,origin);wv=profile/'wv';wv.mkdir();port=reserve_hint()
        env=dict(os.environ,CINEMA_DATA_DIR=str(profile/'db'),CINEMA_WEB_ROOT=str(web),WEBVIEW2_USER_DATA_FOLDER=str(wv),
                 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--remote-debugging-port={port} --remote-debugging-address=127.0.0.1 --disable-background-networking --proxy-server={origin} --proxy-bypass-list=127.0.0.1;localhost',
                 HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',HOME=str(profile),USERPROFILE=str(profile),LOCALAPPDATA=str(profile),APPDATA=str(profile),
                 XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(profile),TEMP=str(profile),TMP=str(profile),TMPDIR=str(profile))
        with (out/'owned-process.log').open('wb') as log:
            proc=subprocess.Popen([str(exe)],cwd=exe.parent,env=env,stdout=log,stderr=subprocess.STDOUT)
            try:
                time.sleep(8);report['pid']=proc.pid;report['owned_windows']=owned_titles(proc.pid)
                import psutil
                children=[]
                for child in psutil.Process(proc.pid).children(recursive=True):
                    try:
                        args=child.cmdline()
                        children.append({'pid':child.pid,'exe':child.name(),'has_debug_argument':any('remote-debugging-port' in x for x in args),'owner_profile_in_args':any(str(profile).lower() in x.lower() for x in args)})
                    except psutil.Error:pass
                report['owned_children']=children;report['ui_automation']=ui_tree(proc.pid)
                # Only grab application-owned HWND, not screen contents or unrelated desktop.
                try:
                    from PIL import Image
                    import win32gui,win32ui
                    candidates=sorted(report['owned_windows'],key=lambda x:x['width']*x['height'],reverse=True)
                    if candidates:
                        x=candidates[0];hw=x['hwnd'];w,h=x['width'],x['height']
                        if w>100 and h>100:
                            dc=win32gui.GetWindowDC(hw);m=win32ui.CreateDCFromHandle(dc);mem=m.CreateCompatibleDC();bm=win32ui.CreateBitmap();bm.CreateCompatibleBitmap(m,w,h);mem.SelectObject(bm)
                            ok=ctypes.windll.user32.PrintWindow(hw,mem.GetSafeHdc(),2)
                            bits=bm.GetBitmapBits(True);im=Image.frombuffer('RGB',(w,h),bits,'raw','BGRX',0,1);im.save(out/'owned-window.png');report['printwindow_status']=bool(ok)
                            win32gui.DeleteObject(bm.GetHandle());mem.DeleteDC();m.DeleteDC();win32gui.ReleaseDC(hw,dc)
                except Exception as e:report['printwindow_error']=type(e).__name__
            finally:report['shutdown']=safe_shutdown(proc)
    (out/'report.json').write_text(json.dumps(report,ensure_ascii=True,indent=2),encoding='utf8')
    print(json.dumps({'pid':report['pid'],'owned_windows':report.get('owned_windows'),'owned_children':report.get('owned_children'),'ui_roots_count':len(report['ui_automation']) if isinstance(report['ui_automation'],list) else report['ui_automation'],'shutdown':report['shutdown']},ensure_ascii=True))
if __name__=='__main__':main()

