#!/usr/bin/env python3
"""Only owner-created local video: real Biro media transport, status/failover evidence, no external playback."""
import argparse,contextlib,http.server,json,pathlib,socket,sys,tempfile,threading,time,urllib.error,urllib.parse,urllib.request
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,generate,cmd,Fixture,isolated_server,readurl,digest
from api_contract import require

class PlaybackFixture(Fixture):
    def serve_body(self,head):
        path=urllib.parse.urlsplit(self.path).path
        with self.server.lock:self.server.calls.append((self.command,path))
        if path=='/redirect.mp4':
            self.send_response(302);self.send_header('Location','/clip.mp4');self.send_header('Content-Length','0');self.end_headers();return
        if path=='/denied.mp4':
            self.send_error(403);return
        if path=='/unavailable.m3u8':
            self.send_error(503);return
        if path=='/disconnected.mp4':
            try:self.connection.shutdown(socket.SHUT_RDWR)
            except OSError:pass
            self.connection.close();return
        if path=='/slow.mp4':time.sleep(1.25)
        if path=='/silent.mp4':time.sleep(60)
        return super().serve_body(head)

@contextlib.contextmanager
def media_fixture(data):
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),PlaybackFixture) as server:
        server.data=data;server.version=0;server.calls=[];server.lock=threading.Lock()
        t=threading.Thread(target=server.serve_forever,daemon=True);t.start()
        try:yield server,f'http://127.0.0.1:{server.server_port}'
        finally:server.shutdown();t.join(3)

def hls_fixture(folder):
    cmd(['ffmpeg','-v','error','-nostdin','-f','lavfi','-i','testsrc2=size=320x180:rate=24:duration=4',
         '-an','-c:v','libx264','-threads','1','-pix_fmt','yuv420p','-g','24','-sc_threshold','0',
         '-hls_time','1','-hls_list_size','0','-hls_segment_filename',str(folder/'s%02d.ts'),
         str(folder/'local.m3u8')])
    clear=(folder/'local.m3u8').read_bytes()
    segments={f'/{f.name}':('video/mp2t',f.read_bytes()) for f in folder.glob('s*.ts')}
    require(len(segments)>=2 and all(v[1][0]==0x47 for v in segments.values()),'invalid generated TS fixture')
    return clear,segments

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--require-hls-classification',action='store_true');p.add_argument('--require-source-authorization',action='store_true');p.add_argument('--check-timeout',action='store_true');p.add_argument('--require-timeout',action='store_true');p.add_argument('--timeout-budget',type=float,default=20.0)
    a=p.parse_args();exe=a.server.resolve(strict=True)
    r={'server_sha256':digest(exe.read_bytes()),'scope':'synthetic local H264 MP4/HLS video; no user data or external media. Network public DNS not exercised by these loopback fixtures.',
       'tests':[],'ok':False}
    with tempfile.TemporaryDirectory(prefix='biro-playback-transport-') as d:
        root=pathlib.Path(d);clip,_=generate(root);manifest,segments=hls_fixture(root)
        master=b'#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x180\nlocal.m3u8\n'
        data={'/clip.mp4':('video/mp4',clip),'/slow.mp4':('video/mp4',clip),'/silent.mp4':('video/mp4',clip),'/master.m3u8':('application/vnd.apple.mpegurl',master),
           '/local.m3u8':('application/vnd.apple.mpegurl',manifest),'/signed-playlist':('application/vnd.apple.mpegurl',manifest),
           '/octet-playlist':('application/octet-stream',manifest),'/bad.m3u8':('text/plain',b'NOT A PLAYLIST'),'/not-media':('text/html',b'<html>OWNED fixture not video</html>'),**segments}
        with media_fixture(data) as (source,origin),isolated_server(exe,root/'profile') as base:
            def j(path,body=None):return json.loads(readurl(base+path,body=body)[2])
            def reg(path):return j('/api/play/register',{'url':origin+path,'headers':{},'raw':True})
            def call(path,headers=None):
                t=time.monotonic()
                try:
                    st,h,b=readurl(base+path,headers);return st,{k.lower():v for k,v in h.items()},b,round(time.monotonic()-t,3)
                except urllib.error.HTTPError as e:return e.code,{},b'',round(time.monotonic()-t,3)
                except (TimeoutError,socket.timeout) as e:return 'runner_timeout',{},b'',round(time.monotonic()-t,3)
            def row(name,fn,required=True):
                item={'name':name,'required':required}
                try:item.update(fn());item.setdefault('ok',True)
                except Exception as e:item.update(ok=False,error=str(e)[:260])
                r['tests'].append(item)
            source_ids=[]
            def configured():
                require(not reg('/clip.mp4').get('ok'),'unconfigured origin permitted')
                s=j('/api/vod/sources/add',{'name':'OWNED transport fixture','api_url':origin+'/fixture-api','ad_free':True})
                require(s.get('ok'),'fixture source not configurable')
                source_ids.extend(x.get('id') for x in s.get('sources',[]) if x.get('api_url')==origin+'/fixture-api' and x.get('id'))
                require(len(source_ids)==1,'unexpected source identity')
                return {}
            row('configured owner origin required',configured)
            def unadmitted_public():
                # IANA-reserved .example, syntactically HTTPS, no real external media host.
                q=j('/api/play/register',{'url':'https://not-authorized.example/never.m3u8','headers':{},'raw':True})
                require(not q.get('ok'),'unadmitted public URL obtained a playback token')
                return {'error_code':q.get('code')}
            if a.require_source_authorization:
                row('unadmitted syntactically public URL rejected at registration',unadmitted_public)
                def wrong_mime():
                    q=reg('/not-media');require(not q.get('ok'),'HTML body was registered as a playable media target')
                    return {'error_code':q.get('code')}
                row('unknown extension HTML probe refused',wrong_mime)
            def mp4():
                z=reg('/clip.mp4');require(z.get('ok') and not z.get('is_hls'),'MP4 registered incorrectly')
                st,h,b,elapsed=call(z['proxy_url'],{'Range':'bytes=7-63'})
                require(st==206 and b==clip[7:64] and h.get('content-range','').startswith('bytes 7-63/'),'MP4 Range mismatch')
                return {'status':st,'bytes':len(b),'seconds':elapsed}
            row('real MP4 bytes/Range',mp4)
            def children(path):
                st,h,b,elapsed=call(path);require(st==200 and 'mpegurl' in h.get('content-type','').lower(),'manifest status or MIME mismatch')
                s=b.decode();require(s.strip().startswith('#EXTM3U'),'invalid manifest served')
                urls=[x.strip() for x in s.splitlines() if x.strip() and not x.strip().startswith('#')]
                require(bool(urls) and all(x.startswith('/api/media/') and '?sub=' in x for x in urls),'manifest did not scope its children')
                return urls,elapsed
            def hls():
                z=reg('/master.m3u8');require(z.get('ok') and z.get('is_hls'),'HLS registered incorrectly')
                levels,elapsed=children(z['proxy_url']);require(len(levels)==1,'unexpected level count')
                urls,level_sec=children(levels[0]);require(len(urls)==len(segments),'HLS segment count mismatch')
                for u in urls:
                    child=urllib.parse.parse_qs(urllib.parse.urlsplit(u).query)['sub'][0]
                    key=urllib.parse.urlsplit(child).path
                    st,h,b,sec=call(u)
                    require(st==200 and b==segments[key][1],f'child segment mismatch status={st}')
                blocked=z['proxy_url']+'?'+urllib.parse.urlencode({'sub':origin+'/clip.mp4'})
                require(call(blocked)[0]==403,'unlisted unrelated media accessible')
                return {'manifest_seconds':elapsed,'level_seconds':level_sec,'segments':len(urls)}
            row('real HLS master/variant/segments original bytes, unlisted child denied',hls)
            def classify(path):
                z=reg(path);require(z.get('ok'),'extensionless manifest registration failed')
                urls,elapsed=children(z['proxy_url']);require(len(urls)==len(segments),'extensionless manifest was not rewritten')
                return {'is_hls_announced':bool(z.get('is_hls')),'rewritten_children':len(urls),'seconds':elapsed}
            for path in ('/signed-playlist','/octet-playlist'):
                row('extensionless transport '+path,lambda path=path:classify(path))
                def hint(path=path):
                    out=classify(path);require(out['is_hls_announced'],'backend serves rewritten HLS but register reports is_hls=false')
                    return out
                row('extensionless correct is_hls hint '+path,hint,a.require_hls_classification)
            def same_redirect():
                z=reg('/redirect.mp4');require(z.get('ok'),'same-origin redirect registration failed')
                st,_,b,elapsed=call(z['proxy_url'],{'Range':'bytes=0-63'})
                require(st==206 and b==clip[:64],'same-origin redirect lost Range bytes')
                return {'status':st,'seconds':elapsed}
            row('same-origin redirect preserves MP4 Range',same_redirect)
            def slow():
                z=reg('/slow.mp4');require(z.get('ok'),'slow own MP4 register failed')
                st,_,b,elapsed=call(z['proxy_url'],{'Range':'bytes=0-63'})
                require(st==206 and b==clip[:64] and elapsed>=1.0,'delayed own MP4 incorrect')
                return {'status':st,'seconds':elapsed}
            row('finite delayed first-byte recovered',slow)
            def status_case(path,status):
                z=reg(path);require(z.get('ok'),'own error fixture register failed')
                st,h,b,elapsed=call(z['proxy_url'])
                require(st==status,f'expected status {status}; got {st}')
                return {'status':st,'seconds':elapsed}
            for path,code in (('/denied.mp4',403),('/unavailable.m3u8',503),('/bad.m3u8',502),('/disconnected.mp4',502)):
                row('controlled upstream '+path,lambda path=path,code=code:status_case(path,code))
            if a.check_timeout or a.require_timeout:
                def silent():
                    z=reg('/silent.mp4');require(z.get('ok'),'silent own MP4 register failed')
                    start=time.monotonic();status=None
                    client_budget=max(a.timeout_budget+12,35)
                    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
                    try:
                        with opener.open(base+z['proxy_url'],timeout=client_budget) as u:status=u.status
                    except urllib.error.HTTPError as e:status=e.code
                    except (TimeoutError,socket.timeout):status='runner_timeout'
                    elapsed=round(time.monotonic()-start,3)
                    return {'status':status,'seconds':elapsed,'application_budget_seconds':a.timeout_budget,
                            'ok':status in (408,502,504) and elapsed<=a.timeout_budget+0.25,
                            'note':'Own upstream intentionally emits no HTTP header before 60 seconds; test observer limit is not application cutoff.'}
                row('bounded total time to first response for silent upstream',silent,a.require_timeout)
            def revoke_source_registration():
                require(len(source_ids)==1,'fixture source identity unavailable')
                prior=reg('/clip.mp4');require(prior.get('ok'),'could not establish pre-revocation fixture token')
                off=j('/api/vod/sources/toggle',{'id':source_ids[0],'enabled':False})
                require(off.get('ok'),'could not disable only the disposable fixture source')
                q=reg('/clip.mp4');require(not q.get('ok'),'source-off allowed newly registered playback')
                result={'error_code':q.get('code')}
                if a.require_source_authorization:
                    st=call(prior['proxy_url'],{'Range':'bytes=0-31'})[0];require(st==403,'source-off left old token readable');result['old_token_status']=st
                return result
            row('source-off refuses new registration and revokes previous token',revoke_source_registration)
            with source.lock:
                calls={}
                for method,path in source.calls:calls[method+' '+path]=calls.get(method+' '+path,0)+1
            r['fixture_request_counts']=calls
    r['ok']=all(x['ok'] for x in r['tests'] if x['required'])
    with a.out.open('x',encoding='utf8') as f:json.dump(r,f,ensure_ascii=True,indent=2)
    print(json.dumps(r,ensure_ascii=True));return 0 if r['ok'] else 1

if __name__=='__main__':raise SystemExit(main())

