#!/usr/bin/env python3
"""Launch a persistent loopback-only preview from an explicit E: checkpoint. Stop via stop.requested."""
import argparse,contextlib,json,os,pathlib,shutil,subprocess,sys,time,zipfile
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,readurl
from ai_fixture import serve_ai,real_ai_server

def main():
    storage=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('checkpoint',type=pathlib.Path);p.add_argument('binary',type=pathlib.Path);p.add_argument('preview',type=pathlib.Path)
    a=p.parse_args();root=a.preview.resolve()
    if storage.parent not in root.parents or root.name.startswith('preview-') is False:raise SystemExit('Use unique preview-* under Biro-Verification')
    root.mkdir(exist_ok=False)
    status=root/'status.json';web=root/'snapshot';web.mkdir()
    def put(data):
        f=root/'status.next.json';f.write_text(json.dumps(data,ensure_ascii=True),encoding='utf8');os.replace(f,status)
    manifest=json.loads((a.checkpoint/'manifest.json').read_text(encoding='utf8'))
    try:
        head=manifest['head'];archive=root/'web-source.zip'
        subprocess.run(['git','archive','--format=zip','--output',str(archive),head,'apps/cinema_web/'],cwd=ROOT,check=True)
        with zipfile.ZipFile(archive) as z:z.extractall(web)
        # Git archive may apply working-tree line ending attributes; patch contexts need raw blobs.
        for name in manifest['tracked']:
            if name.startswith('apps/cinema_web/'):
                f=web/name;f.parent.mkdir(parents=True,exist_ok=True)
                f.write_bytes(subprocess.check_output(['git','show',head+':'+name],cwd=ROOT))
        subprocess.run(['git','-c','core.autocrlf=false','apply','--include=apps/cinema_web/**','--binary','--whitespace=nowarn',str(a.checkpoint/'tracked-source.patch')],cwd=web,check=True)
        src=a.checkpoint/'new-source/apps/cinema_web'
        if src.is_dir():shutil.copytree(src,web/'apps/cinema_web',dirs_exist_ok=True)
        # Use a copy of the old tested executable; future Cargo builds must not replace the running file.
        binary=root/'cinema-server-preview.exe';shutil.copy2(a.binary,binary)
        mode='Stable previous player checkpoint; synthetic sources; new AI/search implementation not included.'
        with serve_ai(root) as (fixture,origin):
            def ready(url,pid):
                st,_,body=readurl(url+'/');assert st==200 and b'Biro' in body
                put({'ok':True,'state':'running','url':url,'mode':mode,'launcher_pid':os.getpid(),'server_pid':pid,'stop_file':str(root/'stop.requested'),'synthetic_origin':origin,'head':head})
            with real_ai_server(binary,root/'isolated-profile',origin,web_root=web/'apps/cinema_web',on_ready=ready):
                while not (root/'stop.requested').exists():time.sleep(1)
        put({'ok':True,'state':'stopped','mode':mode})
    except Exception as e:put({'ok':False,'state':'failed','error':str(e)[:1024]});raise
if __name__=='__main__':main()
