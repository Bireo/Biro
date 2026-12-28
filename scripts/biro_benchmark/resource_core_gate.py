#!/usr/bin/env python3
"""Actual local multi-source resource integration A/B. Invented catalogue + local generated video only."""
from __future__ import annotations
import argparse,contextlib,http.server,json,pathlib,queue,sqlite3,subprocess,sys,tempfile,threading,time,urllib.parse,urllib.error,urllib.request,os
sys.dont_write_bytecode=True
from run import ROOT,NO_WINDOW,configure_bench_storage,generate,digest,readurl
import ai_fixture as af
from api_contract import require

IDS=[f'vod:custom:resource-fixture-{i}' for i in range(7)]
CLASSES={94:'\u52a8\u4f5c\u7247',92:'\u56fd\u4ea7\u5267',41:'AI\u6f2b\u5267'}
def work(i,n,title,year='2026',kind=94,quality='HD'):
    return {'vod_id':1000*i+n,'type_id':kind,'type_name':CLASSES[kind],'vod_name':title,'vod_year':year,
            'vod_area':'\u4e2d\u56fd\u5927\u9646','vod_remarks':quality,'vod_content':'Invented synthetic resource verification record.',
            'vod_class':CLASSES[kind],'vod_director':'Fixture Director','vod_actor':'Fixture Performer','vod_time':'2026-12-28 14:00:00','vod_hits':100-n,'vod_score':'8.2'}
ROWS={
 0:[work(0,1,'OWNED Shared Film','2025'),work(0,2,'OWNED Alpha Unique'),work(0,3,'OWNED Camera Example',quality='CAM'),work(0,4,'OWNED AI Shared',kind=41)],
 1:[work(1,1,'OWNED Shared Film','2025'),work(1,2,'OWNED Shared Film','2026'),work(1,3,'OWNED Bravo Unique'),work(1,4,'OWNED AI Shared',kind=41)],
 2:[work(2,1,'OWNED Slow Healthy'),work(2,2,'OWNED Slow AI',kind=41)],
 3:[work(3,1,'OWNED Initially Dead Recovered'),work(3,2,'OWNED Recovered AI',kind=41)],
 4:[work(4,1,'OWNED Sparse Page One'),work(4,2,'OWNED Sparse Page Two'),work(4,3,'OWNED Sparse Page Three')],
 5:[work(5,1,'OWNED Malformed Recovered')],
 6:[work(6,1,'OWNED Newly Enabled Sentinel'),work(6,2,'OWNED New AI',kind=41)],
}
class ResourceFixture(af.LocalFixture):
    def do_GET(self):
        u=urllib.parse.urlsplit(self.path)
        if u.scheme or self.headers.get('Host','').split(':')[0] not in ('127.0.0.1','localhost'):return self.denied()
        if u.path.startswith('/clip-'):
            key=u.path.split('/')[-1][5:].split('.')[0]
            with self.server.lock:failed=key in self.server.clip_fail
            if failed:return self._send(503,'text/plain',b'Own unavailable media fixture')
            return super().do_GET()
        if not u.path.startswith('/provider/'):return super().do_GET()
        try:i=int(u.path.rsplit('/',1)[1])
        except ValueError:return self._send(404,'text/plain',b'unknown fixture')
        if i not in ROWS:return self._send(404,'text/plain',b'unknown fixture')
        q=urllib.parse.parse_qs(u.query);get=lambda k,default='':q.get(k,[default])[0]
        ac,ids,t,wd=get('ac'),get('ids'),get('t'),get('wd');page=max(1,int(get('pg','1') or 1))
        with self.server.lock:
            scenario=self.server.modes.get(i,'normal');phase=self.server.phase
            self.server.requests.append({'source':i,'mode':scenario,'phase':phase,'ac':ac,'type':t,'page':page,'search':bool(wd),'exact':bool(ids)})
        if scenario=='dead':return self._send(503,'application/json',b'{"fixture":"intentional offline"}')
        if scenario=='malformed':return self._send(200,'application/json',b'{invalid-json')
        if scenario=='slow':time.sleep(1.25)
        if scenario=='timeout':time.sleep(12)
        rows=[dict(x) for x in ROWS[i]]
        origin='http://127.0.0.1:'+str(self.server.server_port)
        for x in rows:
            key=str(x['vod_id'])
            x['vod_pic']=origin+'/poster-'+key+'.png';x['vod_play_from']='ownedmp4';x['vod_play_url']='01$'+origin+'/clip-'+key+'.mp4'
        typelist=[{'type_id':k,'type_name':v} for k,v in CLASSES.items()]
        if ids:select=[x for x in rows if str(x['vod_id']) in ids.split(',')]
        elif wd:select=[x for x in rows if wd.casefold() in x['vod_name'].casefold()]
        elif t:select=[x for x in rows if str(x['type_id'])==t]
        else:select=rows
        per=1 if i==4 and not wd and not ids else 30;total=len(select)
        # Source's advertised page count must remain distinct from number of returned items.
        select=select[(page-1)*per:page*per] if t or wd or ids or ac=='detail' else select
        payload={'code':1,'msg':'fixture','class':typelist,'page':page,'pagecount':max(1,(total+per-1)//per),'limit':per,'total':total,'list':select}
        self._send(200,'application/json',json.dumps(payload,ensure_ascii=False).encode())

@contextlib.contextmanager
def fixture(folder):
    clip,_=generate(folder)
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),ResourceFixture) as s:
        from PIL import Image
        import io
        b=io.BytesIO();Image.new('RGB',(160,240),(40,90,120)).save(b,format='PNG');s.poster=b.getvalue()
        s.clip=clip;s.lock=threading.Lock();s.requests=[];s.denied=[];s.phase='startup';s.fail_catalog=False;s.scenario='normal'
        s.modes={2:'slow',3:'dead',5:'malformed'};s.clip_fail=set()
        th=threading.Thread(target=s.serve_forever,daemon=True);th.start()
        try:yield s,'http://127.0.0.1:'+str(s.server_port)
        finally:s.shutdown();th.join(3)

def seed(folder,origin):
    old=af.seed_only_fixture(folder,origin)
    sources=[s for s in old if s['id'] not in (af.A,af.B)]
    sources += [dict(id=src,name=f'OWNED source {i}',api_url=origin+f'/provider/{i}',enabled=i!=6,ad_free=True,priority=i+1,last_latency_ms=None,status='synthetic') for i,src in enumerate(IDS)]
    with contextlib.closing(sqlite3.connect(folder/'db/cinema.db')) as db:
        db.execute('UPDATE kv_settings SET value_json=? WHERE key=?',(json.dumps(sources),'vod_sources_v2'));db.commit()

@contextlib.contextmanager
def app(exe,folder,origin):
    seed(folder,origin)
    env=dict(os.environ,CINEMA_PORT='0',CINEMA_DATA_DIR=str(folder/'db'),CINEMA_WEB_ROOT=str(ROOT/'apps/cinema_web'),HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',
             HOME=str(folder),LOCALAPPDATA=str(folder),APPDATA=str(folder),USERPROFILE=str(folder),XDG_DATA_HOME=str(folder),XDG_CONFIG_HOME=str(folder))
    p=subprocess.Popen([str(exe)],cwd=ROOT,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,creationflags=NO_WINDOW)
    q=queue.Queue()
    def drain():
        for line in p.stdout:
            if b'CINEMA_WEB_READY' in line:q.put(line.decode(errors='replace').split()[-1]);break
        for _ in p.stdout:pass
    threading.Thread(target=drain,daemon=True).start()
    try:
        base=q.get(timeout=25).rstrip('/');require(urllib.parse.urlsplit(base).hostname=='127.0.0.1','nonloopback fixture server')
        cfg=json.loads(readurl(base+'/api/vod/sources')[2]);require({x['id'] for x in cfg['sources'] if x.get('enabled')}==set(IDS[:6]),'unexpected enabled provider')
        yield base
    finally:
        p.terminate()
        try:p.wait(5)
        except subprocess.TimeoutExpired:p.kill();p.wait(3)

def main():
    configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--strict',action='store_true')
    a=p.parse_args();exe=a.server.resolve(strict=True);r={'binary_sha256':digest(exe.read_bytes()),'scope':'actual local HTTP with seven synthetic providers, generated silent MP4, local deny proxy; no external media','tests':[]}
    with tempfile.TemporaryDirectory(prefix='biro-resource-core-') as d:
        root=pathlib.Path(d)
        with fixture(root) as (f,origin),app(exe,root/'profile',origin) as base:
            def phase(name):
                with f.lock:f.phase=name
            def call(path,q=None,body=None):
                u=base+path+('?' + urllib.parse.urlencode(q) if q else '')
                t=time.monotonic()
                try:
                    req=urllib.request.Request(u,data=None if body is None else json.dumps(body).encode(),headers={} if body is None else {'Content-Type':'application/json'})
                    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req,timeout=35) as resp:
                        st=resp.status;data=resp.read(8*1024*1024+1)
                    return st,json.loads(data),round(time.monotonic()-t,3)
                except urllib.error.HTTPError as e:
                    try:j=json.loads(e.read())
                    except Exception:j={}
                    return e.code,j,round(time.monotonic()-t,3)
            def row(name,fn,optional=False):
                phase(name);x={'test':name,'required':not optional or a.strict}
                try:x.update(fn());x.setdefault('ok',True)
                except Exception as e:x.update(ok=False,error=str(e)[:250])
                r['tests'].append(x)
            def search(title,lq=True):
                st,o,elapsed=call('/api/search',{'q':title,'filter_low_quality':str(lq).lower()})
                require(st==200 and o.get('ok'),'explicit search failed');return o.get('results',[]),elapsed
            def catalog(page=1,sort='hot'):
                st,o,elapsed=call('/api/catalog',{'kind':'movie','page':page,'sort':sort})
                require(st==200 and o.get('ok'),'ordinary catalogue failure')
                return o['catalog'],elapsed
            def ai(q=None):
                st,o,elapsed=call('/api/ai-short-dramas',q or {'page':1,'page_size':60})
                require(st==200 and o.get('ok'),'AI catalogue failure');return o,elapsed
            def toggle(i,enabled):
                st,o,_=call('/api/vod/sources/toggle',body={'id':IDS[i],'enabled':enabled});require(st==200 and o.get('ok'),'fixture toggle failed')
            saved={}
            def ordinary():
                x,t=catalog();titles=[c.get('title') for c in x.get('items',[])]
                saved['ordinary']=x
                require('OWNED Alpha Unique' in titles or 'OWNED Bravo Unique' in titles,'healthy ordinary sources absent under failures')
                return {'seconds':t,'items':len(titles),'sources_queried':x.get('sources_queried'),'sources_succeeded':x.get('sources_succeeded'),'status':x.get('source_status'),'has_more':x.get('has_more')}
            row('ordinary cold: slow, dead, malformed source isolation',ordinary)
            def warm():
                x,t=catalog();require(x.get('items'),'ordinary warm lost all items')
                return {'seconds':t,'items':len(x['items']),'status':x.get('source_status'),'has_more':x.get('has_more')}
            row('ordinary same-key warm',warm)
            def timed_out_provider():
                with f.lock:f.modes[2]='timeout'
                try:
                    x,t=search('OWNED Bravo Unique')
                    require(any(v.get('title')=='OWNED Bravo Unique' for v in x),'healthy peer missing when another provider does not respond')
                    require(t<=8.0,'slow provider delayed all healthy exact search beyond 8 seconds')
                    return {'seconds':t,'healthy_results':len(x)}
                finally:
                    with f.lock:f.modes[2]='slow'
            row('real 12-second silent source isolated from healthy exact search',timed_out_provider,True)
            def paged():
                x,t=catalog(1);y,t2=catalog(2)
                ids1={v['id'] for v in x.get('items',[])};ids2={v['id'] for v in y.get('items',[])}
                require(len(ids1)==len(x.get('items',[])) and len(ids2)==len(y.get('items',[])),'duplicates within a page')
                require(x.get('has_more') and any('Sparse Page Two' in (i.get('title') or '') for i in y.get('items',[])),'provider sparse page two lost/has_more false')
                return {'page1':len(ids1),'page2':len(ids2),'intersection':len(ids1&ids2),'page1_seconds':t,'page2_seconds':t2}
            row('ordinary sparse upstream pagination',paged,True)
            def identity():
                x,t=search('OWNED Shared Film');rows=[v for v in x if v.get('title')=='OWNED Shared Film']
                years=sorted({str(v.get('year')) for v in rows});ids={v['id'] for v in rows}
                saved['identity']=rows
                require(len(ids)>=2 and len(years)>=2,'same title different year collapsed')
                return {'distinct_ids':len(ids),'years':years,'seconds':t}
            row('ordinary same title different years distinct',identity,True)
            def quality():
                on,_=search('OWNED Camera Example',True);off,_=search('OWNED Camera Example',False)
                require(not any('Camera Example' in v.get('title','') for v in on),'CAM release bypassed filter')
                require(any('Camera Example' in v.get('title','') for v in off),'explicit quality opt-out failed')
                return {'on_count':len(on),'off_count':len(off)}
            row('low-quality explicit toggle',quality)
            def ai_identity():
                x,t=ai();saved['ai']=x
                same=[v for v in x.get('items',[]) if v.get('title')=='OWNED AI Shared']
                require(len({v['id'] for v in same})==2,'cross-source unverified AI identity collapsed')
                return {'same_title_distinct_ids':2,'total':x.get('total'),'sources_succeeded':x.get('sources_succeeded'),'seconds':t,'status':x.get('source_status')}
            row('AI exact cross-source identities',ai_identity)
            def legitimate_failover():
                x,_=search('OWNED Shared Film',False)
                card=next((v for v in x if str(v.get('year'))=='2025' and v.get('title')=='OWNED Shared Film'),None)
                require(card is not None,'known year exact card missing')
                st,o,_=call('/api/detail/'+card['kind']+'/'+urllib.parse.quote(card['id'],safe=''))
                require(st==200 and o.get('ok'),'exact ordinary detail failed')
                d=o.get('detail',o);lines=d.get('streams') or []
                if not lines:
                    for ep in d.get('episodes',[]):lines.extend(ep.get('streams') or [])
                own=[v for v in lines if isinstance(v.get('url'),str) and v['url'].startswith(origin+'/clip-')]
                keys={v['url'].split('/')[-1] for v in own}
                require(len(keys)>=2 and all('1002' not in k for k in keys),'no equivalent same-year fallback or wrong-year stream admitted')
                # Same-work A line unavailable then try actual id of B's admitted local line.
                bad=next((v for v in own if '/clip-1.mp4' in v['url']),own[0])
                key=bad['url'].split('/')[-1][5:].split('.')[0]
                with f.lock:f.clip_fail.add(key)
                def fetch(line):
                    st,z,_=call('/api/play/register',body={'url':line['url'],'stream_id':line.get('id'),'format':line.get('format'),'raw':True})
                    if not z.get('ok'):return 'register_refused'
                    try:return readurl(base+z['proxy_url'],{'Range':'bytes=0-31'})[0]
                    except urllib.error.HTTPError as e:return e.code
                bad_status=fetch(bad);good=next(v for v in own if v['url']!=bad['url']);good_status=fetch(good)
                with f.lock:f.clip_fail.discard(key)
                require(bad_status==503 and good_status==206,'authorized fallback did not recover exact owned work')
                return {'distinct_same_work_lines':len(keys),'failed_status':bad_status,'fallback_status':good_status}
            row('same-work primary fails then legal exact alternate',legitimate_failover,True)
            def revoke():
                first=saved.get('ai') or ai()[0];snap=first.get('snapshot_id')
                toggle(0,False)
                status,_,_=call('/api/ai-short-dramas',{'page':2,'page_size':60,'snapshot_id':snap}) if snap else (None,{},0)
                now,_=ai();ids={x['id'] for x in now.get('items',[])}
                require(af.provider_id(IDS[0],'4') not in ids,'disabled source AI item survived')
                require(status==409 if snap else True,'stale source snapshot did not invalidate')
                ordinary_now,_=catalog()
                titles=[x.get('title') for x in ordinary_now.get('items',[])]
                require('OWNED Alpha Unique' not in titles,'disabled source ordinary unique card survived')
                before_revision=saved.get('ordinary',{}).get('source_revision')
                after_revision=ordinary_now.get('source_revision')
                if a.strict and before_revision and after_revision:require(before_revision!=after_revision,'source change kept ordinary old generation')
                return {'snapshot_status':status,'remaining_ai':len(ids),'ordinary_alpha_removed':True,'source_revision_changed':bool(before_revision and after_revision and before_revision!=after_revision)}
            row('source revoke invalidates old AI snapshot',revoke)
            def recover():
                with f.lock:f.modes[3]='normal';f.modes[5]='normal'
                toggle(6,True)
                newly,t=search('OWNED Newly Enabled Sentinel');attempts=[];rescued=[]
                for _ in range(3):
                    rescued,rt=search('OWNED Initially Dead Recovered')
                    got=any('Initially Dead Recovered' in v.get('title','') for v in rescued)
                    attempts.append({'seconds':rt,'returned_exact':got,'count':len(rescued)})
                    if got:break
                    time.sleep(.5)
                # Distinguish scheduler omission from a legitimate provider failure.
                with f.lock:
                    queried=sum(1 for z in f.requests if z['phase']=='newly enabled and formerly offline source recover' and z['source']==3 and z['search'])
                return {'new_source_seconds':t,'new_count':len(newly),'recovery_attempts':attempts,'recovered_source_actual_queries':queried,
                        'ok':any('Newly Enabled Sentinel' in v.get('title','') for v in newly) and bool(attempts[-1]['returned_exact']) and queried>0}
            row('newly enabled and formerly offline source recover',recover,True)
            def stale():
                toggle(0,True);a1,_=catalog(1,'newest')
                with f.lock:f.modes[0]='dead'
                a2,t=catalog(1,'rating');titles2=[x.get('title') for x in a2.get('items',[])]
                require(a2.get('items'),'last good or healthy unaffected sources lost all content')
                before_titles=[z.get('title') for z in a1.get('items',[])]
                lkg='OWNED Alpha Unique' in titles2
                if a.strict and 'OWNED Alpha Unique' in before_titles:require(lkg,'previous known-good unique source metadata lost on transient failure')
                return {'before':len(a1.get('items',[])),'after':len(titles2),'source0_lkg_present':lkg,'status':a2.get('source_status'),'stale':a2.get('stale'),'seconds':t}
            row('source becomes unavailable; healthy/LKG content retained',stale)
            with f.lock:r['fixture_requests']=list(f.requests);r['denied_external_requests']=len(f.denied)
    r['ok']=all(x['ok'] for x in r['tests'] if x['required'])
    a.out.write_text(json.dumps(r,indent=2,ensure_ascii=True),encoding='utf8')
    print(json.dumps({'ok':r['ok'],'tests':r['tests'],'fixture_request_count':len(r.get('fixture_requests',[])),'blocked_external':r.get('denied_external_requests')},ensure_ascii=True))
    return 0 if r['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

