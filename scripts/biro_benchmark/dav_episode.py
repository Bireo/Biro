#!/usr/bin/env python3
"""Two isolated Biro devices + an additional stale device against a local versioned WebDAV fixture."""
import argparse, contextlib, http.server, json, pathlib, sys, tempfile, threading, time
from urllib.parse import urlencode
sys.dont_write_bytecode=True
from run import configure_bench_storage, digest, isolated_server, readurl
from api_contract import require

MAIN='/dav/biro-user-state.json'
EP='/dav/biro-episode-progress-v2.json'

class Dav(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def handle_http(self):
        s=self.server; path=self.path;method=self.command;recv=b''
        if method=='PUT':recv=self.rfile.read(int(self.headers.get('Content-Length',0)))
        with s.lock:
            status=200;etag=None;extra_etag=None;body=b''
            if method=='GET':
                if path not in s.files:status=404
                else:
                    body=s.files[path]
                    if path in (MAIN,EP) and not(path==EP and s.validator=='none'):
                        etag=('W/' if path==EP and s.validator=='weak' else '')+s.tag(path)
                        if path==EP and s.validator=='list':etag='"a", "b"'
                        if path==EP and s.validator=='space':etag='"bad space"'
                        if path==EP and s.validator=='multi':extra_etag='"other"'
            elif method=='PUT':
                if path in (MAIN,EP):
                    valid=(self.headers.get('If-None-Match')=='*' if path not in s.files else self.headers.get('If-Match')==s.tag(path))
                    if not valid:s.bad_conditions.append(path);status=412
                    if path==EP and s.conflict:
                        s.conflict=False;s.injected+=1;s.rev[path]=s.rev.get(path,0)+1;status=412
                if status==200:s.files[path]=recv;s.rev[path]=s.rev.get(path,0)+1
            self.send_response(status);self.send_header('Content-Length',str(len(body)))
            if etag:self.send_header('ETag',etag)
            if extra_etag:self.send_header('ETag',extra_etag)
            self.end_headers()
            if body:self.wfile.write(body)
    do_GET=do_PUT=do_MKCOL=do_OPTIONS=handle_http

@contextlib.contextmanager
def mock_dav():
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Dav) as srv:
        srv.files={};srv.rev={};srv.lock=threading.Lock();srv.bad_conditions=[];srv.injected=0;srv.conflict=False;srv.validator='strong'
        srv.tag=lambda path:'"'+str(srv.rev.get(path,0))+'"'
        t=threading.Thread(target=srv.serve_forever,daemon=True);t.start()
        try:yield srv,'http://127.0.0.1:'+str(srv.server_port)+'/dav'
        finally:srv.shutdown();t.join(3)

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    a=p.parse_args();exe=a.server.resolve(strict=True)
    if a.out and a.out.exists():p.error('Use a new output file')
    r={'server_sha256':digest(exe.read_bytes()),'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'passed':[],'ok':False}
    with tempfile.TemporaryDirectory(prefix='biro-dav-episodes-') as d,mock_dav() as (srv,origin),contextlib.ExitStack() as stack:
        sessions={}
        def device(name,restart=False):
            if restart:sessions[name].close()
            else:sessions[name]=stack.enter_context(contextlib.ExitStack())
            url=sessions[name].enter_context(isolated_server(exe,pathlib.Path(d)/name,reuse_test_profile=restart))
            return lambda route,data=None:json.loads(readurl(url+'/api/'+route,body=data)[2])
        try:
            A,B,C=(device(n) for n in ('A','B','stale-C'))
            cfg={'webdav_url':origin}
            def sync(dev,ok=True):
                j=dev('sync/run',cfg);require(j.get('ok') is ok,'unexpected sync result: '+str(j.get('error',''))[:160]);return j
            def event(dev,ep,sess,seq,pos,deleted=False):
                j=dev('episode-progress',{'media_id':'test-series','episode_id':ep,'position_ms':pos,'duration_ms':2100000,'event_seq':seq,
                        'session_id':sess,'deleted':deleted,'timeline_revision':'own-fixture-v1'})
                require(j.get('ok'),'episode write rejected: '+str(j));return j
            def get(dev,ep):
                x=dev('episode-progress?'+urlencode({'media_id':'test-series','episode_id':ep}))
                return x.get('progress')
            first=event(A,'ep5','a5',1,650000)['progress'];event(A,'ep2','a2',1,24000);sync(A);sync(B);sync(C)
            require(EP in srv.files and MAIN in srv.files,'missing sidecar/main DAV snapshot')
            require(get(B,'ep5')['position_ms']==650000 and get(B,'ep2')['position_ms']==24000,'first device transfer lost progress')
            r['passed'].append('two independent episodes transfer to two other fresh DBs')
            backup=B('user-state/export')['backup'];require('episodeProgress' in backup,'backup omits episodeProgress')
            second=event(B,'ep5','b5',1,100000)['progress']
            distinct=(first['revision']['device_id']!=second['revision']['device_id']);r['distinct_installation_revision_ids']=distinct
            sync(B);sync(A)
            require(get(A,'ep5')['position_ms']==100000,'later backward seek did not converge')
            r['passed'].append('backward seek converged')
            event(A,'ep5','a5-delete',1,0,True);sync(A);sync(C);sync(B)
            require(get(C,'ep5')['deleted'] and get(B,'ep5')['deleted'],'old device resurrected deletion')
            stale=B('episode-progress',{'media_id':'test-series','episode_id':'ep5','position_ms':299999,'duration_ms':2100000,'event_seq':2,'session_id':'b5'})
            require(stale.get('ok') is False and get(B,'ep5')['deleted'],'stale pre-delete local heartbeat resurrected episode')
            restore=B('user-state/import',{'backup':backup});require(restore.get('ok'),'old backup import failed')
            require(get(B,'ep5')['deleted'],'old backup resurrected tombstone')
            r['passed'].append('deletion beats stale device and older backup')
            # An untouched old-style main snapshot lacks episodeProgress. Biro sidecar stays authoritative.
            with srv.lock:
                main=json.loads(srv.files[MAIN]);main.pop('episodeProgress',None);srv.files[MAIN]=json.dumps(main).encode()
                srv.rev[MAIN]+=1
            sync(B);require(get(B,'ep5')['deleted'] and get(B,'ep2')['position_ms']==24000,'old main snapshot erased new episode data')
            r['passed'].append('legacy main snapshot preserves independent episode sidecar')
            event(A,'ep2','a2',2,32000);srv.conflict=True;sync(A);sync(B)
            require(srv.injected==1 and get(B,'ep2')['position_ms']==32000,'conditional retry failed')
            r['passed'].append('synthetic 412 retried with current ETag')
            for validator in ('none','weak','list','space','multi'):
                before=srv.files[EP];srv.validator=validator
                event(A,'ep2','test-'+validator,1,44000)
                sync(A,False);require(srv.files[EP]==before,'weak/missing ETag caused overwrite')
            require(not srv.bad_conditions,'non-conditional snapshot writes: '+str(srv.bad_conditions))
            r['passed'].append('weak/missing/list/space/multiple ETag refuses overwrite; all snapshot PUTs conditional')
            A=device('A',restart=True)
            new=event(A,'restart-proof','after-real-restart',1,37)['progress']
            require(first['revision']['device_id']==new['revision']['device_id'],'installation ID changed across real process restart')
            r['passed'].append('real process restart preserves installation HLC identity')
            require(distinct,'fresh same-platform installations share a revision device_id; same-millisecond conflicts are ambiguous')
            r['ok']=True
        except Exception as exc:r['failure']=str(exc)[:500]
    if a.out:
        with a.out.open('x',encoding='utf8') as f:json.dump(r,f,indent=2)
    print(json.dumps(r,ensure_ascii=True))
    return 0 if r['ok'] else 1

if __name__=='__main__':raise SystemExit(main())
