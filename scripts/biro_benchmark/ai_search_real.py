#!/usr/bin/env python3
"""Real local Biro + synthetic source + installed Edge UI regression. Never access a live provider."""
from __future__ import annotations
import argparse,contextlib,json,os,pathlib,sys,tempfile,time,urllib.error
from urllib.parse import quote,urlencode,urlsplit,parse_qs
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest,readurl
from ai_fixture import serve_ai,real_ai_server,A,B,EXACT,PREFIX,provider_id
from api_contract import require

SUG='/api/search/suggest'
AI='/api/ai-short-dramas'
DETAIL='/api/detail/'
FAV='/api/user-state'
def request(base,path,query=None,body=None):
    try:
        status,_,v=readurl(base+path+('?' + urlencode(query) if query else ''),body=body)
    except urllib.error.HTTPError as e:
        status=e.code;v=e.read(1024*1024)
    try:j=json.loads(v)
    except Exception:j={'non_json':True}
    return status,j
def api(base,path,query=None,body=None):
    st,j=request(base,path,query,body)
    require(st==200 and j.get('ok') is True,f'{path}: expected ok, actual {st}, {str(j)[:250]}')
    return j
def is_ai(card):return (card.get('id','').startswith('ai-short:') and
    card.get('ai_short',{}).get('category') in ('unknown','comic','live_action','animation'))
def cards(payload):return payload.get('items') or []
def all_cards(base,category='all',**kw):
    seen=[];page=1;snapshot=None
    while page<=35:
        query=dict(category=category,status='all',source='all',sort='title',page=page,page_size=8,**kw)
        if snapshot:query['snapshot_id']=snapshot
        r=api(base,AI,query)
        if page==1:snapshot=r.get('snapshot_id')
        else:require(r.get('snapshot_id')==snapshot,'page changed catalog snapshot')
        require(r.get('page')==page,'wrong pagination page')
        batch=cards(r)
        if not batch and r.get('has_more'):raise AssertionError('empty nonterminal page')
        seen+=batch
        if not r.get('has_more'):break
        page+=1
    require(page<=35,'pagination never ended')
    require(len({c['id'] for c in seen})==len(seen),'pagination repeated stable identity')
    return seen
def phase(server,name):
    with server.lock:server.phase=name

def backend(base,server):
    phase(server,'api-ai')
    items=all_cards(base);by_id={c['id']:c for c in items}
    same={provider_id(A,'104'),provider_id(A,'111'),provider_id(B,'901')}
    require(same.issubset(by_id),'same-name separate provider identities missing')
    require(all(is_ai(c) and c['ai_short'].get('evidence') and c['ai_short'].get('status')=='source_declared' for c in items),'card lacks evidence-bearing AI admission')
    require(not {provider_id(A,'108'),provider_id(A,'109'),provider_id(B,'902')} & by_id.keys(),'ordinary/tutorial admitted by name')
    require(provider_id(A,'105') in by_id and by_id[provider_id(A,'105')]['ai_short']['category']=='unknown','generic AI short mislabeled')
    require(len(items)>=32,'synthetic upstream pagination incomplete')
    for category,ids in [('comic',[provider_id(A,'104')]),('unknown',[provider_id(A,'105')]),('animation',[provider_id(A,'107')]),('live_action',[provider_id(A,'106')])]:
        src=all_cards(base,category)
        require(all(i['ai_short']['category']==category for i in src) and all(x in {i['id'] for i in src} for x in ids),'category filter mismatch: '+category)
    old_snapshot_status,bad_snapshot=request(base,AI,dict(page=2,page_size=8,snapshot_id='not-the-fixture-snapshot'))
    require(old_snapshot_status==409 and bad_snapshot.get('ok') is False,'stale snapshot not explicitly rejected')
    st,bad=request(base,DETAIL+'series/'+quote(provider_id(A,'999'),safe=''))
    require(st==404 and bad.get('ok') is False,'missing AI detail fell back to ordinary search')
    grants=api(base,AI+'/sources')
    prior=grants.get('grants',[])
    denied_code,denial=request(base,AI+'/sources',body={'authorized':False,'grants':[{'source_id':A,'enabled':True,'category_id':'41','category_name':'AI comic'}]})
    require(denied_code==400 and denial.get('ok') is False,'grant without explicit authorization accepted')
    require(api(base,AI+'/sources').get('grants',[])==prior,'unauthorized grant mutated configuration')
    source=api(base,AI,dict(category='all',status='all',source=B,sort='title',page=1,page_size=24))
    require(cards(source) and all(c['id'].startswith('ai-short:p:'+B.encode().hex()+':') for c in cards(source)),'source filter leaked')
    title=api(base,AI,dict(category='all',q=EXACT,sort='title',page=1,page_size=24))
    require(same <= {c['id'] for c in cards(title)},'title filter lost same-title exact identities')
    bogus=api(base,AI,dict(category='all',q='unknown-synthetic-879123',page=1,page_size=8))
    require(not cards(bogus),'unknown query fabricated entries')
    # Ensure the separate identities lead directly to exact, nonmerged detail episodes.
    details={}
    for source,key,count in [(A,'104',2),(A,'111',2),(B,'901',3)]:
        sid=provider_id(source,key);before=len(server.requests)
        resp=api(base,DETAIL+'series/'+quote(sid,safe=''))
        d=resp.get('detail',resp)
        require(d.get('item',{}).get('id')==sid,'exact AI detail changed stable ID')
        eps=d.get('episodes') or []
        require(len(eps)==count,'same-name episode fusion occurred')
        eids=[e['id'] for e in eps]
        require(len(set(eids))==len(eids),'duplicate episode identities')
        details[sid]={'title':d['item']['title'],'episode_titles':[e.get('title') for e in eps],'episode_ids':eids,'provider_requests':len(server.requests)-before}
    require(set(details[provider_id(A,'104')]['episode_ids']).isdisjoint(details[provider_id(B,'901')]['episode_ids']),'cross-work episode identity collision')
    phase(server,'explicit-search-seed')
    # One explicit classic search is allowed to populate the ordinary catalogue. The synthetic
    # origin is the only actual upstream; all other endpoints are caught by our deny proxy.
    ordinary=PREFIX+'\u771f\u666e\u901a\u6761\u76ee'
    ordinary_result=api(base,'/api/search',dict(q=ordinary,filter_low_quality='false'))
    require(any(x.get('title')==ordinary for x in ordinary_result.get('results',[])),'ordinary synthetic title not cached')
    prompt_queries=['\u51e1','\u51e1\u4eba',PREFIX,EXACT]
    phase(server,'api-suggest')
    before=len(server.requests);denied=len(server.denied)
    seen=[]
    for q in prompt_queries:
        s=api(base,SUG,dict(q=q,scope='ai_short_drama',limit=8,offset=0,filter_low_quality='true'))
        batch=s.get('items') or []
        require(batch and s['query']==q and s['scope']=='ai_short_drama','empty prefix suggestion: '+q)
        require(all(x.get('scope')=='ai_short_drama' for x in batch),'AI scope suggestions leaked')
        if q==EXACT:require(batch[0]['title']==EXACT and batch[0]['match_reason']=='exact_title','exact title not first')
        seen.append({'query':q,'first':batch[0]['title'],'returned':len(batch),'total':s.get('total')})
    ordinary_suggest=api(base,SUG,dict(q=ordinary,scope='all',limit=8,offset=0,filter_low_quality='false'))
    require(ordinary_suggest.get('items') and ordinary_suggest['items'][0]['title']==ordinary,'classic scope cannot find cached ordinary title')
    require(all(x.get('scope')=='catalog' for x in ordinary_suggest['items']),'classic scope leaked specialist AI rows')
    for q in ['', 'unknown-synthetic-suggestion-2342']:
        z=api(base,SUG,dict(q=q,scope='ai_short_drama',limit=8,offset=0))
        require(not z.get('items'),'blank/unknown query returned fake suggestions')
    check=api(base,SUG,dict(q=EXACT,scope='ai_short_drama',limit=1,offset=1))
    require(len(check['items'])<=1,'suggestions offset/limit violated')
    require(len(server.requests)==before and len(server.denied)==denied,'typed backend suggestions triggered upstream access')
    # Verify app-level persistence with known exact IDs (including same-title distinctions).
    phase(server,'seed-resume')
    item=by_id[provider_id(A,'104')];eid=details[item['id']]['episode_ids'][0]
    api(base,'/api/episode-progress',body=dict(media_id=item['id'],episode_id=eid,position_ms=400,duration_ms=1500,
             session_id='fixture-short-resume',event_seq=1,timeline_revision='fixture-v1'))
    state=api(base,FAV,body={'continueWatching':[dict(item,positionSec=.4,durationSec=1.5,episodeIndex=0,
            episodeId=eid,updatedAt=11111111)]})
    return {'items':len(items),'same_title_distinct':len(same),'all_categories_checked':4,'source_declared_only':True,'snapshot_stale_status':old_snapshot_status,'unauthorized_grant_status':denied_code,'missing_detail_status':st,'details':details,
            'prefix_suggestions':seen,'suggest_upstream_calls':0,'resume_seed':item['id']}

def wait_idle(page):
    try:page.wait_for_load_state('networkidle',timeout=3500)
    except Exception:page.wait_for_timeout(650)

def browser_trial(browser,base,server,viewport,theme):
    phase(server,'browser-boot')
    api(base,'/api/settings',body={'theme':theme,'filterLowQuality':False})
    report={'viewport':viewport,'theme':theme,'checks':[],'requests':[],'denied_browser':0,'page_errors':[]}
    width,height=viewport;ctx=browser.new_context(viewport={'width':width,'height':height},
        color_scheme=theme,service_workers='block',is_mobile=(width<600),has_touch=(width<600),
        **({'user_agent':'Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0 Mobile Safari/537.36'} if width<600 else {}))
    held=[];rpath=set()
    def gate(route):
        req=route.request;u=urlsplit(req.url);p=u.path
        local=(u.scheme+'://'+u.netloc==base)
        allowed=local and (p in ('/','/favicon.ico') or p.startswith('/assets/') or p in
          (AI,SUG,'/api/discover','/api/settings','/api/user-state','/api/hardware','/api/ai/status','/api/vod/sources',
           '/api/hub/state','/api/library','/api/episode-progress','/api/cast/handoff/pending','/api/progress') or p.startswith(DETAIL) or p.startswith('/api/image'))
        if not allowed:report['denied_browser']+=1;route.abort();return
        if p.startswith('/api/'):
            q=parse_qs(u.query);record={'phase':server.phase,'path':p,'method':req.method}
            if p==SUG:record['q']=q.get('q',[''])[0];record['scope']=q.get('scope',[''])[0]
            report['requests'].append(record)
            if p==SUG and server.phase=='browser-race' and record['q']=='\u51e1':
                # Fetch the real backend response, then withhold only its delivery to JS.
                # If the product aborts this request, stale release becomes a harmless no-op.
                z=route.fetch(timeout=6000);held.append((route,z));return
        route.continue_()
    ctx.route('**/*',gate)
    page=ctx.new_page();page.set_default_timeout(7500);page.on('pageerror',lambda e:report['page_errors'].append(str(e)[:320]))
    def done(msg):report['checks'].append(msg)
    try:
        page.goto(base+'/',wait_until='domcontentloaded',timeout=15000)
        tab=page.locator('[data-mtab="ai_short_drama"]' if width<600 else '[data-view="ai_short_drama"]').first
        tab.wait_for(state='visible',timeout=10000);tab.click()
        page.locator('#aiShortDramaPage').wait_for(state='visible',timeout=10000)
        if width<600:require(page.locator('body').evaluate('b=>b.classList.contains(\"biro-mobile\")'),'phone layout is not active')
        card=page.locator('[data-ai-card]').first;card.wait_for(state='visible',timeout=12000)
        wait_idle(page)
        page.wait_for_function('theme=>document.documentElement.classList.contains(\"theme-light\")===(theme===\"light\")',arg=theme,timeout=8000)
        done('actual application navigation + source-backed cards and actual theme')
        require(page.evaluate('document.documentElement.scrollWidth <= innerWidth+2'),'horizontal page overflow')
        first_count=page.locator('[data-ai-card]').count()
        more=page.locator('#aiShortMore')
        if more.is_visible() and more.is_enabled():
            with page.expect_response(lambda r: urlsplit(r.url).path==AI,timeout=8000):more.click()
            page.wait_for_function('n=>document.querySelectorAll("[data-ai-card]").length>n',arg=first_count,timeout=8500)
            done('load more appended without duplicate IDs')
        else:raise AssertionError('no load-more on fixture >24 works')
        ids=page.locator('[data-ai-card]').evaluate_all('(els)=>els.map(e=>e.dataset.aiCard)')
        require(len(ids)==len(set(ids)),'duplicate card stable IDs')
        page.locator('[data-ai-category="unknown"]').click()
        page.wait_for_function("""()=>document.querySelector('[data-ai-category="unknown"]').getAttribute('aria-pressed')==='true'
             && document.querySelector('#aiShortList')?.getAttribute('aria-busy')==='false'""",timeout=10000)
        allids=page.locator('[data-ai-card]').evaluate_all('(els)=>els.map(e=>e.dataset.aiCard)')
        require(provider_id(A,'105') in allids and provider_id(A,'104') not in allids,'unknown UI filter wrong')
        page.locator('[data-ai-category="all"]').click()
        page.locator('#aiShortList[aria-busy="false"]').wait_for(timeout=10000)
        done('AI category filter preserves unknown')
        input=page.locator('#aiShortSearch');scope='ai_short_drama';box=page.locator('#aiShortSearchSuggest')
        require(input.get_attribute('role')=='combobox','missing combobox role')
        lst=box.locator('[role=listbox]');opts=lst.locator('[role=option]')
        require(input.get_attribute('aria-controls')==lst.get_attribute('id'),'invalid combobox relation')
        # Commit only final composition text. Synthetic input events approximate IME control flow;
        # actual OS IME composition UI is explicitly outside this headless browser automation.
        phase(server,'browser-ime');wait_idle(page)
        b0=len(server.requests);d0=len(server.denied);m0=len(report['requests'])
        input.focus()
        input.evaluate("""e=>{e.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true,data:'fan'}));e.value='f';e.dispatchEvent(new InputEvent('input',{bubbles:true,isComposing:true,data:'f'}))}""")
        page.wait_for_timeout(450);require(not any(r['path']==SUG for r in report['requests'][m0:]),'suggestions queried while composing')
        input.evaluate("""(e,q)=>{e.value=q;e.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true,data:q}));e.dispatchEvent(new InputEvent('input',{bubbles:true,data:q,isComposing:false}))}""","\u51e1")
        opts.first.wait_for(state='visible',timeout=8000);done('composition suppresses intermediate requests; first character returns')
        for q in ['\u51e1\u4eba',PREFIX,EXACT]:
            with page.expect_response(lambda r,q=q:urlsplit(r.url).path==SUG and parse_qs(urlsplit(r.url).query).get('q')==[q],timeout=6500):
                input.fill(q)
            page.wait_for_function("""sel=>{const n=document.querySelector(sel);return n?.getAttribute('aria-expanded')==='true' && !!document.querySelector('#aiShortSearchSuggest [role=option]')}""",arg='#aiShortSearch',timeout=6000)
        require(EXACT in opts.first.inner_text(),'exact title not first in visible suggestions')
        require(not any(r['path']=='/api/search' for r in report['requests'][m0:]),'typing fired full search')
        done('prefix→exact visible ordering with ARIA listbox')
        phase(server,'browser-race')
        input.fill('\u51e1');page.wait_for_timeout(350);require(held,'could not hold actual old server response')
        input.fill(EXACT);page.wait_for_timeout(600);opts.first.wait_for(timeout=6500)
        for rt,z in held:
            try:rt.fulfill(response=z)
            except Exception:pass # aborted obsolete route is desired
        page.wait_for_timeout(350)
        require(EXACT in opts.first.inner_text() and input.input_value()==EXACT,'late old response overrode current text')
        input.press('ArrowDown');require(bool(input.get_attribute('aria-activedescendant')),'keyboard selection not reflected in ARIA')
        require(opts.locator('[aria-selected=true]').count()<=1,'invalid nested selection')
        selected=page.locator('#'+input.get_attribute('aria-activedescendant'))
        require(selected.get_attribute('aria-selected')=='true','active option not selected')
        input.press('Escape');require(input.get_attribute('aria-expanded')=='false','escape did not dismiss')
        require(len(server.requests)==b0 and len(server.denied)==d0,'typing phase contacted fixture providers or attempted external requests')
        done('slow old response rejected; keyboard and Escape; no provider traffic during typing')
        # Actual exact detail instead of globally querying all providers; use API from browser.
        phase(server,'browser-open-suggestion')
        with page.expect_response(lambda r:r.url.startswith(base+SUG),timeout=7000):input.fill(PREFIX)
        opts.first.wait_for(state='visible',timeout=6500);input.press('ArrowDown')
        with page.expect_response(lambda r:r.url.startswith(base+DETAIL),timeout=10000) as detailres:input.press('Enter')
        dr=detailres.value.json();require(dr.get('ok') is True,'suggestion exact detail failed')
        did=(dr.get('detail',dr).get('item') or {}).get('id','')
        require(did.startswith('ai-short:'),'AI keyboard selection did not retain exact id')
        done('keyboard Enter reached real exact detail')
        # Navigate back to actual AI route and click favorite on an exact identity.
        phase(server,'browser-favorite')
        back=page.locator('#detailBackBtn')
        if back.is_visible():back.click()
        else:page.keyboard.press('Escape')
        page.locator('#aiShortDramaPage').wait_for(state='visible',timeout=8500)
        # Use a title filter to ensure the chosen same-title provider card is on this visible page.
        input=page.locator('#aiShortSearch');input.fill(EXACT)
        page.locator('#aiShortSubmit').click()
        row=page.locator('[data-ai-card="'+provider_id(A,'104')+'"]');row.wait_for(state='visible',timeout=10000)
        fav=row.locator('[data-ai-favorite]')
        if fav.get_attribute('aria-pressed')!='true':
            with page.expect_response(lambda r:urlsplit(r.url).path==FAV and r.request.method=='POST',timeout=8000):fav.click()
        page.wait_for_function("""id=>document.querySelector('[data-ai-card="'+id+'"] [data-ai-favorite]')?.getAttribute('aria-pressed')==='true'""",arg=provider_id(A,'104'),timeout=6000)
        actual=api(base,FAV)['state'].get('favorites',[])
        require(any(x.get('id')==provider_id(A,'104') for x in actual),'favorite not persisted to real DB')
        require(not any(x.get('id')==provider_id(B,'901') for x in actual),'same-name favorite collision')
        done('favorites persist exact identity (no same-name alias)')
        require(row.locator('[data-ai-resume]').is_visible(),'seeded exact continue-watch action missing')
        done('same exact identity exposes existing resume action')
        # Ordinary main search field: no AI namespace, actual cached ordinary title.
        phase(server,'browser-global-suggest')
        wait_idle(page);g0=len(server.requests);g1=len(server.denied);ix=len(report['requests'])
        trigger=page.locator('#openSearchBtn');trigger.click()
        search=page.locator('#searchInput');search.wait_for(state='visible',timeout=5000)
        j=PREFIX+'\u771f\u666e\u901a\u6761\u76ee'
        with page.expect_response(lambda z:urlsplit(z.url).path==SUG,timeout=7000):search.fill(j)
        global_opts=page.locator('#searchSuggest [role=option]')
        global_opts.first.wait_for(timeout=7500)
        require(j in global_opts.first.inner_text(),'main visible suggestion missing ordinary cached exact title')
        require(any(z.get('scope')=='all' for z in report['requests'][ix:] if z['path']==SUG),'main search scope incorrect')
        require(len(server.requests)==g0 and len(server.denied)==g1,'ordinary typeahead triggered provider request')
        search.press('Escape');done('ordinary global search: isolated scope, visible suggestions, no provider traffic')
        require(not report['page_errors'],'uncaught browser exception: '+repr(report['page_errors']))
        report['ok']=True
    except Exception as exc:
        report['ok']=False;report['failure']=str(exc)[:650]
        try:report['visible_card_count']=page.locator('[data-ai-card]').count()
        except Exception:pass
    finally:
        for rt,z in held:
            try:rt.abort()
            except Exception:pass
        ctx.close()
    return report

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    p.add_argument('--api-only',action='store_true');args=p.parse_args()
    exe=args.server.resolve(strict=True)
    if args.out and args.out.exists():p.error('Use a new output')
    report={'server_sha256':digest(exe.read_bytes()),'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'errors':[],'browser':[]}
    with tempfile.TemporaryDirectory(prefix='biro-ai-real-') as d:
        folder=pathlib.Path(d);with_fixture=serve_ai(folder)
        with with_fixture as (fixture,origin):
            try:
                with real_ai_server(exe,folder/'profile',origin) as base:
                    try:report['backend']=backend(base,fixture)
                    except Exception as e:report['errors'].append({'phase':'backend','error':str(e)[:650]})
                    if not args.api_only:
                        from playwright.sync_api import sync_playwright
                        with sync_playwright() as pw:
                            browser=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking','--disable-component-update'])
                            try:
                                report['edge_version']=browser.version
                                for viewport,theme in [((1280,830),'dark'),((390,830),'light')]:
                                    report['browser'].append(browser_trial(browser,base,fixture,viewport,theme))
                            finally:browser.close()
                # Fresh startup on an unavailable synthetic provider (not cached success, no real origin).
                fixture.fail_catalog=True;phase(fixture,'provider-failure')
                with real_ai_server(exe,folder/'failure-profile',origin) as base:
                    code,j=request(base,AI,dict(page=1,page_size=8))
                    require(not j.get('items') and (j.get('source_status') in ('unavailable','partial') or not j.get('ok')),'failing cold synthetic provider was reported as success')
                    report['provider_failure']={'status':code,'ok':j.get('ok'),'source_status':j.get('source_status'),'items':0}
            except Exception as e:report['errors'].append({'phase':'server-or-error-case','error':str(e)[:650]})
            report['fixture_requests']=fixture.requests
            report['blocked_backend_proxy_attempts']=fixture.denied
    report['ok']=not report['errors'] and all(x.get('ok') for x in report['browser'])
    if args.out:
        with args.out.open('x',encoding='utf8') as fp:json.dump(report,fp,indent=2,ensure_ascii=False)
    print(json.dumps({'ok':report['ok'],'errors':report['errors'],'browser':[{'ok':x.get('ok'),'failure':x.get('failure'),'checks':x['checks']} for x in report['browser']],
                      'backend':bool(report.get('backend')),'provider_failure':report.get('provider_failure'),'fixture_requests':len(report.get('fixture_requests',[]))},ensure_ascii=True))
    return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
