#!/usr/bin/env python3
"""Actual Biro remote-adapter scan and manifest smoke on synthetic loopback endpoints; no real accounts."""
import argparse,contextlib,http.server,json,pathlib,re,sys,tempfile,threading,urllib.parse,urllib.error
sys.dont_write_bytecode=True
from run import configure_bench_storage,generate,isolated_server,readurl,digest,Fixture
from api_contract import require

DUMMY='OWNED-FIXTURE-ONLY'
class Adapters(Fixture):
    def reply(self,status,obj,ct='application/json'):
        body=json.dumps(obj,ensure_ascii=False).encode() if not isinstance(obj,bytes) else obj
        self.send_response(status);self.send_header('Content-Type',ct);self.send_header('Content-Length',str(len(body)));self.end_headers()
        if self.command!='HEAD':
            try:self.wfile.write(body)
            except (BrokenPipeError,ConnectionAbortedError,ConnectionResetError):pass
    def note(self,path,authorized=False):
        with self.server.lock:self.server.calls.append({'method':self.command,'route':path,'dummy_auth_present':authorized})
    def do_PROPFIND(self):
        u=urllib.parse.urlsplit(self.path).path
        if u not in ('/dav/','/dav'):return self.reply(404,{})
        auth=bool(self.headers.get('Authorization','').startswith('Basic '));self.note('WebDAV PROPFIND',auth)
        if self.server.fail=='dav':return self.reply(503,{})
        xml=b'''<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
        <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/OWNED_DAV_Movie_2026.mp4</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>1024</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/not_video.txt</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>12</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>'''
        self.reply(207,xml,'application/xml')
    def do_GET(self):
        path=urllib.parse.urlsplit(self.path).path
        if path in ('/jellyfin/Users/owned-user/Items','/emby/Users/owned-user/Items'):
            auth=DUMMY in self.headers.get('X-Emby-Authorization','');self.note(path.split('/')[1]+' items',auth)
            if not auth or self.server.fail==path.split('/')[1]:return self.reply(403,{})
            prefix=path.split('/')[1]
            return self.reply(200,{'Items':[{'Id':'owned-'+prefix+'-movie','Name':'OWNED '+prefix+' movie','Type':'Movie','ProductionYear':2026,'Genres':['Drama'],'RunTimeTicks':15000000},
                {'Id':'owned-'+prefix+'-ep','Name':'OWNED '+prefix+' episode','Type':'Episode','ProductionYear':2026,'ParentIndexNumber':1,'IndexNumber':2,'Genres':['Drama']}]})
        if path=='/addon/manifest.json':
            self.note('Stremio manifest')
            return self.reply(200,{'id':'owned.biro.fixture','name':'OWNED local fixture','version':'1.0.0','resources':['catalog','stream'],'types':['movie'],'catalogs':[{'type':'movie','id':'owned','name':'OWNED'}]})
        return super().do_GET()
    def do_POST(self):
        path=urllib.parse.urlsplit(self.path).path
        if path=='/alist/api/fs/list':
            n=int(self.headers.get('Content-Length','0'));req=json.loads(self.rfile.read(n) or b'{}')
            auth=self.headers.get('Authorization')==DUMMY;self.note('Alist fs/list',auth)
            if not auth or self.server.fail=='alist':return self.reply(403,{})
            if req.get('path')!='/owned':return self.reply(400,{})
            return self.reply(200,{'code':200,'message':'fixture','data':{'content':[{'name':'OWNED_Alist_Movie_2026.mp4','is_dir':False},{'name':'folder','is_dir':True},{'name':'not-media.txt','is_dir':False}]}})
        return self.reply(404,{})

@contextlib.contextmanager
def fixture(clip):
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Adapters) as server:
        server.data={'/dav/OWNED_DAV_Movie_2026.mp4':('video/mp4',clip)};server.version=0;server.calls=[];server.fail=None;server.lock=threading.Lock()
        t=threading.Thread(target=server.serve_forever,daemon=True);t.start()
        try:yield server,f'http://127.0.0.1:{server.server_port}'
        finally:server.shutdown();t.join(3)

def main():
    configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);a=p.parse_args()
    exe=a.server.resolve(strict=True);r={'binary_sha256':digest(exe.read_bytes()),'scope':'actual local synthetic adapter scans; dummy authentication only; not a real NAS/media/cloud account; no external playback','tests':[]}
    with tempfile.TemporaryDirectory(prefix='biro-resource-adapters-') as d:
        root=pathlib.Path(d);clip,_=generate(root)
        with fixture(clip) as (server,origin),isolated_server(exe,root/'profile') as base:
            def j(path,body):return json.loads(readurl(base+path,body=body)[2])
            def row(name,fn,required=True):
                x={'name':name,'required':required}
                try:x.update(fn());x['ok']=True
                except Exception as e:x.update(ok=False,error=str(e)[:200])
                r['tests'].append(x)
            def scan(kind,expected,**kw):
                x=j('/api/sources/scan-remote',{'kind':kind,**kw})
                require(x.get('ok') and x.get('count')==expected,f'{kind} expected {expected} synthetic eligible entries')
                return {'eligible_count':x['count']}
            row('WebDAV PROPFIND excludes directory/nonvideo',lambda:scan('webdav',1,base_url=origin+'/dav/',username='owned-fixture',password=DUMMY))
            def dav_stream():
                # WebDAV scan indexed this exact URL; raw data is our synthetic clip only.
                z=j('/api/play/register',{'url':origin+'/dav/OWNED_DAV_Movie_2026.mp4','headers':{},'raw':True})
                require(z.get('ok'),'indexed WebDAV origin not playable')
                st,h,b=readurl(base+z['proxy_url'],{'Range':'bytes=0-31'})
                require(st==206 and b==clip[:32],'legacy WebDAV physical byte-range playback broken')
                return {'status':st,'bytes':len(b)}
            row('indexed WebDAV own file Range actual bytes',dav_stream)
            row('Alist /fs/list verified dummy auth excludes directory/nonvideo',lambda:scan('alist',1,base_url=origin+'/alist',root_path='/owned',token=DUMMY))
            for kind in ('jellyfin','emby'):
                row('actual '+kind+' /Users/Items with local dummy auth',lambda kind=kind:scan(kind,2,base_url=origin+'/'+kind,user_id='owned-user',token=DUMMY))
            def manifest():
                x=j('/api/sources/stremio',{'input':origin+'/addon/manifest.json'})
                require(x.get('ok') and x.get('manifest',{}).get('id')=='owned.biro.fixture','local addon manifest rejected')
                return {'manifest_id':'owned.biro.fixture','catalog_count':len(x['manifest'].get('catalogs',[]))}
            row('actual local Stremio metadata manifest only',manifest)
            def failure(kind):
                server.fail=kind
                try:
                    kw={'base_url':origin+'/'+kind,'root_path':'/owned','token':DUMMY} if kind=='alist' else {'base_url':origin+'/'+kind,'user_id':'owned-user','token':DUMMY}
                    x=j('/api/sources/scan-remote',{'kind':kind,**kw})
                    require(not x.get('ok'),'upstream refusal falsely reported success')
                    return {'rejected':True}
                finally:server.fail=None
            row('controlled Alist 403 rejects',lambda:failure('alist'))
            row('controlled Emby 403 rejects',lambda:failure('emby'))
            with server.lock:r['fixture_calls']=list(server.calls)
    r['ok']=all(x['ok'] for x in r['tests'] if x['required'])
    with a.out.open('x',encoding='utf8') as f:json.dump(r,f,indent=2,ensure_ascii=True)
    print(json.dumps(r,ensure_ascii=True));return 0 if r['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

