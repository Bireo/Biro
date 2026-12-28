#!/usr/bin/env python3
"""Read-only directory preview gate. Candidate-only, not a general security proxy."""
import contextlib,http.server,ipaddress,io,json,socket,threading,urllib.request,urllib.error
from urllib.parse import urlsplit,parse_qs
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs):return None
LOCAL=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
PUBLIC=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
API={'/api/discover','/api/browse','/api/catalog','/api/search','/api/search/suggest','/api/ai-short-dramas','/api/vod/sources',
    '/api/ai-short-dramas/sources','/api/settings','/api/user-state','/api/library','/api/hardware','/api/ai/status',
    '/api/hub/state','/api/episode-progress','/api/progress','/api/packs','/api/cast/handoff/pending'}
IMAGE_KEYS={'poster_url','backdrop_url','thumbnail','clear_logo_url','cover_url','image_url'}
def hosts_from_metadata(value):
    if isinstance(value,dict):
        for k,v in value.items():
            if k in IMAGE_KEYS and isinstance(v,str):
                u=urlsplit(v)
                if u.scheme in ('http','https') and u.hostname and not u.username and not u.password:yield u.hostname.lower()
            elif isinstance(v,(list,dict)):yield from hosts_from_metadata(v)
    elif isinstance(value,list):
        for v in value:yield from hosts_from_metadata(v)

def public_url(url):
    u=urlsplit(url)
    if u.scheme not in ('http','https') or not u.hostname or u.username or u.password or u.port not in (None,80,443):return False
    try:
        ips=socket.getaddrinfo(u.hostname,u.port or (443 if u.scheme=='https' else 80),type=socket.SOCK_STREAM)
        return bool(ips) and all(ipaddress.ip_address(a[4][0]).is_global for a in ips)
    except (OSError,ValueError):return False

class Gate(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def send(self,st,ct,b):
        self.send_response(st);self.send_header('Content-Type',ct);self.send_header('Content-Length',str(len(b)));self.send_header('Cache-Control','no-store')
        self.end_headers()
        if self.command!='HEAD':
            try:self.wfile.write(b)
            except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):pass
    def denied(self):self.send(403,'application/json',b'{"ok":false,"error":"Read-only catalog preview; no media or mutations."}')
    do_POST=do_PUT=do_DELETE=do_PATCH=do_CONNECT=denied
    def do_HEAD(self):self.do_GET()
    def do_GET(self):
        u=urlsplit(self.path)
        if u.scheme or u.netloc:return self.denied()
        p=u.path
        if p=='/api/img':
            target=parse_qs(u.query).get('url',[''])[0]
            try:host=urlsplit(target).hostname
            except ValueError:return self.denied()
            with self.server.lock:allowed=host and host.lower() in self.server.poster_hosts
            if not allowed or not public_url(target):return self.denied()
            # Only actual publicly-addressed poster hosts observed in the requested catalogue.
            # Never follow redirects or load SVG/video/audio. Validate raster data and limit sizes.
            try:
                req=urllib.request.Request(target,headers={'User-Agent':'Mozilla/5.0','Accept':'image/jpeg,image/png,image/webp'})
                with PUBLIC.open(req,timeout=6) as r:
                    ct=r.headers.get_content_type();data=r.read(5*1024*1024+1)
                if len(data)>5*1024*1024 or ct not in ('image/jpeg','image/png','image/webp'):return self.denied()
                from PIL import Image
                with Image.open(io.BytesIO(data)) as im:
                    if im.format not in ('JPEG','PNG','WEBP') or im.width*im.height>20_000_000:return self.denied()
                    im.verify()
                return self.send(200,ct,data)
            except Exception:return self.send(502,'text/plain',b'Poster unavailable')
        if not (p in ('/','/favicon.ico') or p.startswith('/assets/') or p in API or (p.startswith('/api/detail/') and p!='/api/detail/enrich')):
            return self.denied()
        try:
            with LOCAL.open(self.server.upstream+self.path,timeout=60) as r:
                ct=r.headers.get('Content-Type','application/octet-stream')
                data=r.read(16*1024*1024+1);st=r.status
            if len(data)>16*1024*1024:return self.denied()
            if p.startswith('/api/') and 'json' in ct:
                try:
                    seen=set(hosts_from_metadata(json.loads(data)))
                    with self.server.lock:self.server.poster_hosts.update(seen)
                except (ValueError,TypeError):pass
            self.send(st,ct,data)
        except urllib.error.HTTPError as e:self.send(e.code,'application/json',b'{"ok":false,"error":"Catalog endpoint unavailable."}')
        except Exception:self.send(502,'application/json',b'{"ok":false,"error":"Catalog endpoint unavailable."}')

@contextlib.contextmanager
def serve_catalog_gate(upstream):
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Gate) as srv:
        srv.upstream=upstream;srv.lock=threading.Lock();srv.poster_hosts=set()
        t=threading.Thread(target=srv.serve_forever,daemon=True);t.start()
        try:yield f'http://127.0.0.1:{srv.server_port}'
        finally:srv.shutdown();t.join(3)

