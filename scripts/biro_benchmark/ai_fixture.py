#!/usr/bin/env python3
"""Authorized local-only MacCMS synthetic fixture for the real Biro executable. No remote data."""
from __future__ import annotations
import contextlib,http.server,json,os,pathlib,queue,re,sqlite3,subprocess,sys,tempfile,threading,time
from urllib.parse import urlsplit,parse_qs
sys.dont_write_bytecode=True
from run import ROOT,NO_WINDOW,generate,readurl
A='vod:custom:synthetic-ai-a'
B='vod:custom:synthetic-ai-b'
PREFIX='\u51e1\u4eba\u4fee'
EXACT=PREFIX+'\u4ed9\u4f20' # title text only, no actual show metadata/media
CLASSES={41:'AI\u6f2b\u5267',42:'AI\u77ed\u5267',43:'AI\u771f\u4eba\u77ed\u5267',
         44:'AI\u52a8\u753b\u77ed\u5267',91:'\u666e\u901a\u77ed\u5267',92:'\u56fd\u4ea7\u5267',93:'AI\u6559\u7a0b'}
# Every work is an invented test card, not a licensed film. Equal titles are deliberate,
# across distinct provider IDs, not evidence of a common identity.
A_ROWS=[('101',41,'\u51e1'),('102',41,'\u51e1\u4eba'),('103',41,PREFIX),
        ('104',41,EXACT),('105',42,'AI\u672a\u77e5\u7c7b\u578b\u7532'),('106',43,'AI\u771f\u4eba\u7532'),
        ('107',44,'AI\u52a8\u753b\u7532'),('108',91,PREFIX+'\u666e\u901a\u6761\u76ee'),
        ('109',93,'AI\u6559\u7a0b\u4e0d\u662f\u5267'),('110',41,EXACT+' \u7b2c\u4e8c\u5b63'),('111',41,EXACT),('112',92,PREFIX+'\u771f\u666e\u901a\u6761\u76ee')]
A_ROWS += [(str(200+i),41,f'\u672c\u5730 AI \u5408\u6210\u9875 {i:02}') for i in range(1,29)]
B_ROWS=[('901',41,EXACT),('902',91,'\u666e\u901a\u5267 B'),('903',42,'AI\u672a\u77e5\u7c7b\u578b\u4e59')]
def provider_id(source,original):return 'ai-short:p:'+source.encode().hex()+':'+original.encode().hex()

class LocalFixture(http.server.BaseHTTPRequestHandler):
    protocol_version='HTTP/1.0'
    def log_message(self,*args):pass
    def _send(self,code,ct,body):
        self.send_response(code);self.send_header('Content-Type',ct);self.send_header('Content-Length',str(len(body)));self.end_headers()
        if self.command!='HEAD':
            try:self.wfile.write(body)
            except (BrokenPipeError,ConnectionAbortedError,ConnectionResetError):pass
    def denied(self):
        # The request is only received by this local deny-all proxy. It NEVER connects outbound.
        # Keep method and phase, not URLs with parameters/user identifying data.
        with self.server.lock:self.server.denied.append({'method':self.command,'phase':self.server.phase})
        self._send(502,'text/plain',b'Offline verification proxy refused upstream')
    def do_CONNECT(self):self.denied()
    def do_POST(self):self.denied()
    def do_HEAD(self):self.do_GET()
    def do_GET(self):
        u=urlsplit(self.path)
        if u.scheme or self.headers.get('Host','').split(':')[0] not in ('127.0.0.1','localhost'):
            return self.denied()
        if u.path.startswith('/poster-') and u.path.endswith('.png'):
            return self._send(200,'image/png',self.server.poster)
        if u.path.startswith('/clip'):
            # Only the short self-generated silent test pattern, if playback is explicitly exercised.
            clip=self.server.clip; raw=self.headers.get('Range','')
            if m:=re.fullmatch(r'bytes=(\d+)-(\d*)',raw):
                start=int(m[1]);end=min(len(clip)-1,int(m[2]) if m[2] else len(clip)-1)
                if start> end:
                    self.send_response(416);self.send_header('Content-Range',f'bytes */{len(clip)}');self.end_headers();return
                self.send_response(206);self.send_header('Content-Type','video/mp4');self.send_header('Content-Range',f'bytes {start}-{end}/{len(clip)}')
                self.send_header('Content-Length',str(end-start+1));self.send_header('Accept-Ranges','bytes');self.end_headers()
                if self.command!='HEAD':
                    try:self.wfile.write(clip[start:end+1])
                    except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):pass
                return
            return self._send(200,'video/mp4',clip)
        if u.path not in ('/mac-a','/mac-b'):return self._send(404,'text/plain',b'Not fixture route')
        q=parse_qs(u.query); get=lambda k,default='':q.get(k,[default])[0]
        ac=get('ac');t=get('t');ids=get('ids');keys=get('wd'); pg=max(1,int(get('pg','1') or '1'))
        with self.server.lock:
            self.server.requests.append({'path':u.path,'ac':ac,'t':t,'pg':pg,'ids':ids,'wd':keys,'phase':self.server.phase})
            fail=self.server.fail_catalog
            scenario=getattr(self.server,'scenario','normal')
        if fail:return self._send(503,'application/json',b'{"fixture":"synthetic unavailable source"}')
        if scenario in ('403','520'):
            return self._send(int(scenario),'application/json',b'{"fixture":"intentional source error"}')
        if scenario=='malformed':return self._send(200,'application/json',b'{invalid-json')
        if scenario=='schema':return self._send(200,'application/json',b'{"class":{"not":"list"},"list":"not-list"}')
        if scenario=='empty':return self._send(200,'application/json',b'{"code":1,"class":[],"list":[],"pagecount":1,"total":0}')
        if scenario=='timeout' and u.path=='/mac-a' and ac=='list':
            # localhost-only controlled delay; no real remote service is touched.
            time.sleep(12)
        if scenario=='partial-page' and u.path=='/mac-a' and t=='41' and pg==2:
            return self._send(520,'application/json',b'{"fixture":"second page failure"}')
        rows=A_ROWS if u.path=='/mac-a' else B_ROWS
        def make(row):
            key,tid,title=row
            video='http://127.0.0.1:'+str(self.server.server_port)+'/clip-'+key
            # MacCMS numeric identities, stable across pagination and detail.
            return {'vod_id':int(key),'type_id':tid,'type_name':CLASSES[tid],'vod_name':title,'vod_year':'2026',
                    'vod_area':'\u4e2d\u56fd\u5927\u9646','vod_remarks':'HD','vod_pic':('http://127.0.0.1:'+str(self.server.server_port)+'/poster-'+key+'.png' if ac=='detail' else ''),'vod_content':'Own generated synthetic fixture.',
                    'vod_class':CLASSES[tid],'vod_play_from':'synthetic','vod_play_url':('02$'+video+'.mp4#03$'+video+'-2.mp4' if key=='104' else
                        '01$'+video+'.mp4#02$'+video+'-2.mp4#03$'+video+'-3.mp4' if key=='901' else '01$'+video+'.mp4#02$'+video+'-2.mp4'),
                    'vod_time':'2026-12-28 14:00:00','vod_hits':5,'vod_score':'8'}
        if ac=='list' and not ids and not t and not keys:
            payload={'code':1,'msg':'ok','page':1,'pagecount':1,'total':len(rows),
                     'class':[{'type_id':k,'type_name':v} for k,v in CLASSES.items()],'list':[make(r) for r in rows]}
        else:
            if ids:sel=[r for r in rows if r[0] in ids.split(',')]
            elif keys:sel=[r for r in rows if keys in r[2]]
            elif t:sel=[r for r in rows if str(r[1])==t]
            else:sel=rows
            # Return two upstream pages where needed. Distinct query/API pagination layers.
            total=len(sel);per=18;sel=sel[(pg-1)*per:pg*per]
            payload={'code':1,'msg':'ok','page':pg,'pagecount':max(1,(total+per-1)//per),'limit':per,'total':total,
                     'list':[make(r) for r in sel]}
        if scenario=='duplicate' and (ac=='detail' or (ac=='list' and t)):payload['list']=payload.get('list',[])+payload.get('list',[])
        self._send(200,'application/json; charset=utf-8',json.dumps(payload,ensure_ascii=False).encode())

@contextlib.contextmanager
def serve_ai(folder,clip=None):
    if clip is None:clip,_=generate(folder)
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),LocalFixture) as server:
        from PIL import Image
        import io
        b=io.BytesIO();Image.new('RGB',(160,240),(29,57,75)).save(b,format='PNG');server.poster=b.getvalue()
        server.lock=threading.Lock();server.requests=[];server.denied=[];server.phase='boot';server.fail_catalog=False;server.scenario='normal';server.clip=clip
        th=threading.Thread(target=server.serve_forever,daemon=True);th.start()
        try:yield server,'http://127.0.0.1:'+str(server.server_port)
        finally:server.shutdown();th.join(3)

def seed_only_fixture(folder,origin):
    folder.mkdir();dbpath=folder/'db';dbpath.mkdir()
    v=(ROOT/'crates/cinema-server/src/vod.rs').read_text(encoding='utf8')
    defaults=v.split('pub fn default_vod_sources()',1)[1].split('pub fn is_deprecated_dead_vod_source',1)[0]
    ids=re.findall(r'\bid:\s*"([^"]+)"\s*\.into\(\)',defaults)
    if not ids:raise RuntimeError('Cannot determine default VOD IDs; do not launch with uncontrolled source defaults')
    def src(id,name,url,enabled):
        return dict(id=id,name=name,api_url=url,enabled=enabled,ad_free=True,priority=1,last_latency_ms=None,status='fixture')
    sources=[src(i,'Disabled built-in',origin+'/disabled',False) for i in sorted(set(ids))]
    sources += [src(A,'Own synthetic fixture A',origin+'/mac-a',True),src(B,'Own synthetic fixture B',origin+'/mac-b',True)]
    # This never opens a pre-existing database. Only a brand-new under the fixture profile.
    with contextlib.closing(sqlite3.connect(dbpath/'cinema.db')) as db:
        db.execute('CREATE TABLE kv_settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL)')
        db.execute('INSERT INTO kv_settings VALUES (?,?)',('vod_sources_v2',json.dumps(sources)));db.commit()
    return sources

@contextlib.contextmanager
def real_ai_server(binary,folder,origin,web_root=None,on_ready=None):
    # Dedicated profile/SQlite fixture created and seeded *before* startup migration and warmup.
    seed_only_fixture(folder,origin)
    env=dict(os.environ,CINEMA_PORT='0',CINEMA_DATA_DIR=str(folder/'db'),CINEMA_WEB_ROOT=str(web_root or ROOT/'apps/cinema_web'),
             HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',
             HOME=str(folder),USERPROFILE=str(folder),LOCALAPPDATA=str(folder),APPDATA=str(folder),
             XDG_DATA_HOME=str(folder),XDG_CONFIG_HOME=str(folder))
    process=subprocess.Popen([str(binary)],cwd=ROOT,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,creationflags=NO_WINDOW)
    lines=queue.Queue()
    def drain():
        for row in process.stdout:
            if b'CINEMA_WEB_READY' in row:lines.put(row.decode(errors='replace').split()[-1]);break
        for _ in process.stdout:pass
    threading.Thread(target=drain,daemon=True).start()
    try:
        url=lines.get(timeout=25).rstrip('/')
        if urlsplit(url).hostname!='127.0.0.1':raise RuntimeError('Not local Biro')
        # Confirm that startup migration left only these two enabled sources.
        cfg=json.loads(readurl(url+'/api/vod/sources')[2])
        enabled={s['id'] for s in cfg.get('sources',[]) if s.get('enabled')}
        if enabled!={A,B}:raise RuntimeError('Unexpected enabled sources; refuse offline test: '+repr(enabled))
        if on_ready:on_ready(url,process.pid)
        yield url
    finally:
        process.terminate()
        try:process.wait(5)
        except subprocess.TimeoutExpired:process.kill();process.wait(3)

