#!/usr/bin/env python3
"""Authorized local Biro normal catalogue preview. Empty isolated profile; no imported accounts or DB."""
from __future__ import annotations
import argparse,contextlib,hashlib,json,os,pathlib,queue,re,shutil,subprocess,sys,threading,time
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,NO_WINDOW,readurl,digest
def main():
    store=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=pathlib.Path);p.add_argument('preview',type=pathlib.Path);p.add_argument('--catalog-only',action='store_true')
    a=p.parse_args();root=a.preview.resolve()
    if store.parent not in root.parents or not root.name.startswith('preview-normal-'):p.error('unique E: preview-normal-* under Biro-Verification required')
    root.mkdir(exist_ok=False)
    status=root/'status.json'
    def put(data):
        nxt=root/'status.next.json';nxt.write_text(json.dumps(data,ensure_ascii=True),encoding='utf8');os.replace(nxt,status)
    snapshot=root/'web';snapshot.mkdir()
    try:
        # Snapshot only project Web app files listed by Git, never user video/data/imports.
        names=subprocess.check_output(['git','ls-files','-z','--cached','--others','--exclude-standard','--','apps/cinema_web/'],cwd=ROOT).decode().split('\0')
        items=sorted(set(n for n in names if n.startswith('apps/cinema_web/') and n))
        accepted={'.js','.mjs','.css','.html','.htm','.json','.svg','.png','.jpeg','.jpg','.webp','.ico','.woff','.woff2','.ttf','.txt','.map'}
        filehash={}
        for name in items:
            s=ROOT/name;rel=pathlib.PurePosixPath(name).relative_to('apps/cinema_web')
            if not s.is_file() or s.is_symlink() or s.suffix.lower() not in accepted or '..' in rel.parts:continue
            dst=snapshot/rel;dst.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(s,dst);filehash[str(rel)]=digest(dst.read_bytes())
        binary=root/'cinema-server-normal.exe';shutil.copy2(a.binary,binary)
        (root/'snapshot-manifest.json').write_text(json.dumps({'source_head':subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT).decode().strip(),
            'server_sha256':digest(binary.read_bytes()),'web_files':filehash},ensure_ascii=True,indent=2),encoding='utf8')
        profile=root/'private-empty-profile';profile.mkdir()
        env=dict(os.environ,CINEMA_PORT='0',CINEMA_DATA_DIR=str(profile/'db'),CINEMA_WEB_ROOT=str(snapshot),
                 HOME=str(profile),USERPROFILE=str(profile),LOCALAPPDATA=str(profile),APPDATA=str(profile),
                 XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(profile))
        # Respect user's authorized normal public catalog mode, without borrowing saved credentials.
        # Running this program does not explicitly initiate media downloads or playback.
        process=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,creationflags=NO_WINDOW)
        try:
            lines=queue.Queue()
            def drain():
                ready=False;written=0;play_written=0
                with (root/'image-diagnostics.log').open('wb') as diag, (root/'playback-diagnostics.log').open('w',encoding='utf8') as playdiag:
                    for row in process.stdout:
                        if b'CINEMA_WEB_READY' in row and not ready:
                            lines.put(row.decode(errors='replace').split()[-1]);ready=True
                        # Explicitly capture only host-level image diagnostics (not general media
                        # URLs, tokens, headers, or user-specific logs); keep size bounded.
                        if (b'catalog image TLS DoH verification' in row or b'catalog image upstream' in row) and written+len(row)<1_000_000:
                            diag.write(row);diag.flush();written+=len(row)
                        if b'playback transport result' in row and play_written<500_000:
                            # Parse only enumerated safe fields; never copy the original message, URL,
                            # token, headers, title, or host. This is opt-in local preview diagnostics.
                            tail=row.split(b'playback transport result',1)[1].decode(errors='ignore')
                            fields={k:v for k,v in re.findall(r'\b(route|status|reason)=["\']?([A-Za-z0-9_-]{1,48})',tail)}
                            if fields:
                                safe=json.dumps({'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),**fields})+'\n'
                                playdiag.write(safe);playdiag.flush();play_written+=len(safe)
            threading.Thread(target=drain,daemon=True).start()
            url=lines.get(timeout=45).rstrip('/')
            if urlsplit(url).hostname!='127.0.0.1':raise RuntimeError('Expected localhost-only server')
            st,_,body=readurl(url+'/')
            if st!=200 or b'Biro' not in body:raise RuntimeError('Invalid root')
            from catalog_preview_gate import serve_catalog_gate
            front=serve_catalog_gate(url) if a.catalog_only else contextlib.nullcontext(url)
            with front as public_url:
                mode=('read-only directory candidate, public metadata/posters, no play/mutations, safety final testing pending' if a.catalog_only else
                      'normal catalog, installed product defaults, isolated empty DB, no imported credentials/media')
                put({'ok':True,'state':'running','mode':mode,'launcher_pid':os.getpid(),'server_pid':process.pid,
                     'url':public_url,'stop_file':str(root/'stop.requested'),'server_sha256':digest(binary.read_bytes()),'web_files':len(filehash)})
                while not (root/'stop.requested').exists():time.sleep(1)
        finally:
            process.terminate()
            try:process.wait(5)
            except subprocess.TimeoutExpired:process.kill();process.wait(3)
        put({'ok':True,'state':'stopped'})
    except Exception as e:
        put({'ok':False,'state':'failed','error':str(e)[:600]});raise
if __name__=='__main__':main()
