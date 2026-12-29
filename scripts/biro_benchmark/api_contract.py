#!/usr/bin/env python3
"""Real Biro HTTP contract checks, synthetic episode events + SOAP fixture + denial paths. No media download."""
import argparse, contextlib, http.server, json, pathlib, sqlite3, sys, tempfile, threading, time
from urllib.parse import urlencode
sys.dont_write_bytecode=True
from run import configure_bench_storage, digest, isolated_server, readurl

class Soap(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def do_POST(self):
        n=int(self.headers.get('Content-Length','0'));req=self.rfile.read(n)
        self.server.observed.append((self.path, 'Pause' in self.headers.get('SOAPAction',''), b'Pause' in req))
        if self.path=='/ok':
            status=200;result='<u:PauseResponse xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"/>'
        else:
            status=500 if self.path=='/http-error' else 200
            result='<s:Fault><faultcode>s:Client</faultcode><faultstring>synthetic device fault</faultstring></s:Fault>'
        body=('<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body>'+result+'</s:Body></s:Envelope>').encode()
        self.send_response(status);self.send_header('Content-Type','text/xml');self.send_header('Content-Length',str(len(body)))
        self.end_headers();self.wfile.write(body)
    def do_GET(self):
        self.server.unexpected_media_gets+=1
        self.send_error(404)

@contextlib.contextmanager
def fixture():
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Soap) as httpd:
        httpd.observed=[];httpd.unexpected_media_gets=0
        t=threading.Thread(target=httpd.serve_forever,daemon=True);t.start()
        try:yield httpd,'http://127.0.0.1:'+str(httpd.server_port)
        finally:httpd.shutdown();t.join(3)

def require(ok,msg):
    if not ok:raise AssertionError(msg)

def episodes(api,profile):
    base={'media_id':'synthetic-series','episode_id':'ep5','episode_index':4,'position_ms':650000,'duration_ms':2100000,
          'session_id':'s1','event_seq':1,'timeline_revision':'fixture-v1','completed':False,'deleted':False}
    def event(expect=True,**kw):
        x=api('episode-progress',dict(base,**kw))
        require(x.get('ok') is expect,'unexpected episode event result: '+str(x)[:220]);return x
    def get(ep='ep5'):
        return api('episode-progress?'+urlencode({'media_id':base['media_id'],'episode_id':ep}))['progress']
    event();event(episode_id='ep6',episode_index=5,position_ms=750)
    require(get()['position_ms']==650000 and get('ep6')['position_ms']==750,'episodes collided')
    event(event_seq=2,position_ms=100000);event(False,position_ms=880000)
    require(get()['position_ms']==100000,'late event undid backward seek')
    event(session_id='s2',position_ms=110000)
    event(False,event_seq=3,position_ms=720000)
    event(session_id='s3',position_ms=0,deleted=True)
    require(get()['deleted'] is True,'episode tombstone not visible')
    event(session_id='s4',position_ms=1999)
    require(get()['position_ms']==1999 and get()['deleted'] is False,'explicit restore failed')
    data=profile/'db'
    dbs=list(data.rglob('cinema.db'))
    require(len(dbs)==1,'Expected one isolated SQLite database')
    with contextlib.closing(sqlite3.connect(dbs[0].resolve().as_uri()+'?mode=ro',uri=True)) as db:
        ops=db.execute("select entity_id,deleted from oplog where entity_type='episode_progress_v2' and field='record'").fetchall()
    ep5=[row for row in ops if json.loads(row[0])==[base['media_id'],'ep5']]
    ep6=[row for row in ops if json.loads(row[0])==[base['media_id'],'ep6']]
    require(len(ep5)==5 and len(ep6)==1 and sum(bool(x[1]) for x in ep5)==1,'unexpected oplog entries')
    return {'recorded_events':6,'rejects':2,'episode5_ops':len(ep5),'episode6_ops':len(ep6),'delete_ops':1,'backward_seek_restored_ms':100000}

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    args=p.parse_args();binary=args.server.resolve(strict=True)
    if args.out and args.out.exists():p.error('Use a new output path')
    r={'server_sha256':digest(binary.read_bytes()),'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'cases':{},'errors':[]}
    with tempfile.TemporaryDirectory(prefix='biro-api-contract-') as temp, fixture() as (fake,origin):
        profile=pathlib.Path(temp)/'profile'
        with isolated_server(binary,profile) as url:
            def api(route,data=None):
                return json.loads(readurl(url+'/api/'+route,body=data)[2])
            # Both SOAP fixture and the synthetic HLS source are explicitly owned/configured in
            # this throwaway profile. No genuine user source/real account is modified.
            configured=api('vod/sources/add',{'name':'Owned API fixture origins','api_url':origin+'/fixture-api','ad_free':True})
            require(configured.get('ok'),'could not configure loopback synthetic test source')
            def casting():
                for path,ok in [('/ok',True),('/fault',False),('/http-error',False)]:
                    x=api('cast/control',{'control_url':origin+path,'action':'pause'})
                    require(x.get('ok') is ok,'DLNA status mismatch '+path)
                require(len(fake.observed)==3 and all(a and b for _,a,b in fake.observed),'missing SOAP Pause')
                require(api('cast/handoff/pending').get('handoff') is None,'nonempty fresh inbox')
                require(api('cast/handoff/ack',{'handoff_id':'unused-test-id'}).get('acknowledged') is False,'unexpected ack')
                return {'synthetic_soap_200_success':True,'soap_fault_200_and_500_rejected':True,'empty_handoff_inbox_and_ack':True}
            def authorization():
                # No downloadable media is exposed: this fixture rejects all media GET requests.
                result={}
                for k,payload in [('missing',{}),('false',{'authorized_media':False})]:
                    x=api('purify/export-clean',{'stream_url':origin+'/absent-media','roi':[.1,.1,.2,.2],**payload})
                    require(x.get('ok') is False,'export unexpectedly launched')
                    result[k]='need-pack:'+x['need_pack'] if x.get('need_pack') else 'explicit-authorization-denied'
                    if not x.get('need_pack'):require('\u6388\u6743' in x.get('error',''),'unexpected export failure')
                # Deliberately empty isolated pack directory. A missing local model must not begin online translation.
                x=api('subtitles/whisper/start',{'stream_url':origin+'/absent-media','mode':'zh','language':'en','allow_online_translation':False})
                require(x.get('ok') is False and x.get('need_pack') in ('whisper-ai-sub','ffmpeg-core'),'expected isolated Whisper dependency refusal')
                result['whisper_empty_profile']='failed closed: '+x['need_pack']
                require(fake.unexpected_media_gets==0,'unexpected synthetic source access')
                result['fixture_media_gets']=fake.unexpected_media_gets
                return result
            def hls_register():
                # Public HLS proxy deliberately forbids loopback. Verify registration only; content preservation
                # (encrypted metadata and discontinuities) belongs to the product Rust parser/rewriter unit tests.
                for raw in (True,False):
                    x=api('play/register',{'url':origin+'/own.m3u8','headers':{},'raw':raw})
                    require(x.get('ok') and x['is_hls'] and x['raw']==raw and x['proxy_url'].startswith('/api/media/'),'trusted HLS registration must use scoped media token')
                return {'raw_and_default_registered_via_scoped_token':True,'manifest_fetch':'not attempted; loopback forbidden in public proxy. See Rust HLS tests.'}
            for k,fn in [('episode_oplog',lambda:episodes(api,profile)),('dlna_handoff_mock',casting),('authorization',authorization),('hls_register',hls_register)]:
                try:r['cases'][k]=fn()
                except Exception as e:r['errors'].append({'case':k,'error':str(e)[:300]})
    r['ok']=not r['errors']
    if args.out:
        with args.out.open('x',encoding='utf8') as f:json.dump(r,f,indent=2)
    print(json.dumps(r,ensure_ascii=True));return 0 if r['ok'] else 1

if __name__=='__main__':raise SystemExit(main())
