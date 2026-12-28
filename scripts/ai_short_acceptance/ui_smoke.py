#!/usr/bin/env python3
"""Product Biro frontend against fake API, not the user's Biro instance.
All requests intercepted; reads only static project assets. Existing Edge/Playwright only.
Profile, cache, TEMP = E:. Backend classification/native playback not measured.
"""
import argparse, copy, hashlib, json, mimetypes, os, pathlib, tempfile, time
from urllib.parse import urlsplit, parse_qs, unquote
from acceptance import F, result
ROOT=pathlib.Path(__file__).resolve().parent
ORIGIN='http://biro-synthetic.invalid'
STATIC_EXT={'.js','.mjs','.css','.html','.png','.svg','.ico','.jpg','.jpeg','.webp','.woff','.woff2','.json','.wasm'}

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--project',type=pathlib.Path,required=True)
    p.add_argument('--browser',type=pathlib.Path,required=True)
    p.add_argument('--out',type=pathlib.Path)
    p.add_argument('--desktop-only',action='store_true')
    p.add_argument('--baseline-only',action='store_true',help='static nav check, no browser launch')
    a=p.parse_args(); web=(a.project/'apps/cinema_web').resolve(strict=True)
    if os.name=='nt' and ROOT.drive.upper()!='E:':p.error('isolated runner must be on E:')
    html=(web/'index.html').read_text(encoding='utf-8')
    if 'data-view="ai_short_drama"' not in html:
        print('BLOCKED: real desktop navigation route ai_short_drama not present. No UI evaluated.');return 2
    if a.baseline_only:
        print('Desktop route exists in source; no runtime verification claimed.');return 0
    if not a.browser.exists():p.error('Existing browser executable required; do not download.')
    scratch=(pathlib.Path(ROOT.resolve().anchor)/'Biro-Verification'/'ai-short-review'/'playwright-scratch') if os.name=='nt' else ROOT/'playwright-scratch';scratch.mkdir(exist_ok=True,parents=True)
    for key in ('TEMP','TMP','TMPDIR','PLAYWRIGHT_BROWSERS_PATH'):os.environ[key]=str(scratch)
    tempfile.tempdir=str(scratch)
    from playwright.sync_api import sync_playwright, expect
    cards=copy.deepcopy(F['mock_contract_cards'])
    for i in range(22):
        c=copy.deepcopy(cards[i%7]);c['id']='ai-short:fixture:ui-extra-'+str(i);c['title']='合成占位剧-'+str(i);c['heat_score']=10-i;cards.append(c)
    first=cards[0]; card_by_id={c['id']:c for c in cards}; evidence=[]
    for mode,w,h in [('desktop',1280,800)]+([] if a.desktop_only else [('ios26',320,760),('android',390,760)]):
        with tempfile.TemporaryDirectory(prefix='biro-ai-ui-',dir=scratch) as td, sync_playwright() as pw:
            d=pathlib.Path(td);ctx=pw.chromium.launch_persistent_context(str(d/'profile'),executable_path=str(a.browser),headless=True,
              viewport={'width':w,'height':h},is_mobile=mode!='desktop',has_touch=mode!='desktop',service_workers='block',
              args=['--disable-background-networking','--disable-component-update','--no-first-run','--disable-breakpad','--disable-crash-reporter','--disable-gpu','--disable-gpu-shader-disk-cache','--disk-cache-dir='+str(d/'cache'),'--crash-dumps-dir='+str(d/'crash')])
            history=[];exceptions=[];blocked=[];favorites={};fail_page_2={'enabled':True};snapshot_mismatch={'enabled':False}
            cw=[{'id':first['id'],'kind':'series','title':first['title'],'episodeIdx':1,'episodeLabel':'第02集','ai_short':first['ai_short'],'positionSec':19,'durationSec':70,'updatedAt':1700000000}]
            discover={k:[] for k in ('hero','hot_all','movies','series','cn_anime','jp_anime','anime','variety','calendar')};discover['quality_stats']={'sources_queried':0,'raw_count':0,'merged_count':0,'filtered_low_quality':0}
            def send(route,obj,status=200):route.fulfill(status=status,content_type='application/json; charset=utf-8',body=json.dumps(obj,ensure_ascii=False))
            def serve(route):
                req=route.request;u=urlsplit(req.url)
                if f'{u.scheme}://{u.netloc}'!=ORIGIN:
                    if len(blocked)<30:blocked.append(req.url.split('?')[0])
                    route.abort();return
                path=unquote(u.path);q={k:v[-1] for k,v in parse_qs(u.query,keep_blank_values=True).items()}
                if path.startswith('/api/'):
                    entry={'path':path,'q':q,'method':req.method}
                    if req.method=='POST':
                        try:entry['body']=req.post_data_json
                        except Exception:entry['body']={}
                    history.append(entry)
                    if path=='/api/ai-short-dramas':
                        n=int(q.get('page','1'));size=int(q.get('page_size','24'));query=q.get('q','');cat=q.get('category','all');status=q.get('status','all');source=q.get('source','all')
                        if n==2 and fail_page_2['enabled'] and not query and cat=='all':send(route,{'ok':False,'error':'synthetic failed page 2'},400);return
                        if query=='offline':send(route,result(page=n,size=size,source_status='unavailable'));return
                        c=[v for v in cards if (cat=='all' or v['ai_short']['category']==cat) and (status=='all' or v['ai_short']['status']==status) and (source=='all' or any(e['source_id']==source for e in v['ai_short']['evidence'])) and (not query or query in v['title'] or query=='partial')]
                        if q.get('sort')=='title':c.sort(key=lambda x:(x['title'],x['id']))
                        start=(n-1)*size;out=result(c[start:start+size],page=n,size=size,total=len(c),has_more=start+size<len(c),source_status='partial' if query=='partial' else ('ready' if c else 'empty'))
                        out['snapshot_id']='synthetic-snap-'+hashlib.sha256(repr([query,cat,status,source,q.get('sort','hot')]).encode()).hexdigest()[:12]
                        if n==2 and snapshot_mismatch['enabled']:out['snapshot_id']='synthetic-obsolete-snapshot'
                        out['scan_truncated']=query=='partial';send(route,out);return
                    if path=='/api/search/suggest':
                        query=q.get('q','');scope=q.get('scope','all');
                        suggestions=[{'id':v['id'],'kind':v['kind'],'title':v['title'],'year':v['year'],'sub_category':v['sub_category'],'match_reason':'title_prefix' if v['title'].startswith(query) else 'title_contains','matched_text':None,'scope':'ai_short_drama'} for v in cards if query and query in v['title']][:8]
                        if scope=='all' and query=='凡':suggestions=[{'id':'fixture:catalog:a','kind':'series','title':'凡人修仙传','year':'2026','sub_category':'剧集','match_reason':'title_prefix','matched_text':None,'scope':'catalog'}]
                        send(route,{'ok':True,'query':query,'scope':scope,'coverage':'ai_provider_catalog' if scope=='ai_short_drama' else 'cached_catalog','items':suggestions,'truncated':False,'has_more':False});return
                    if path=='/api/user-state':
                        if req.method=='POST':
                            ch=entry.get('body',{}).get('favorite_change')
                            if ch:
                                if ch.get('item'):favorites[ch['id']]=ch['item']
                                else:favorites.pop(ch['id'],None)
                        send(route,{'ok':True,'state':{'favorites':list(favorites.values()),'favoriteVersions':{},'continueWatching':cw,'taste':{}}});return
                    if path=='/api/discover':send(route,{'ok':True,'discover':discover,'local_library':[]});return
                    if path=='/api/settings':send(route,{'ok':True,'settings':{'reducedMotion':True,'rememberProgress':True}});return
                    if path=='/api/library':send(route,{'ok':True,'items':[],'addons':[],'sources':[]});return
                    if path.startswith('/api/detail/series/'):
                        id=path.split('/',4)[-1];c=card_by_id.get(id)
                        if id=='ai-short:fixture:unrelated-other-source':c=first # intentional wrong same-title response
                        if not c:send(route,{'ok':False,'error':'synthetic ID not found'},404);return
                        eps=copy.deepcopy(F['episodes']['after']) if id==first['id'] else [{'id':id+':e1','episode':1,'season':1,'title':'第01集'}]
                        for e in eps:e.update({'overview':'','thumbnail':None,'released':None,'streams':[]})
                        send(route,{'ok':True,'detail':{'item':c,'episodes':eps,'streams':[],'danmaku_samples':[]},'hub_streams':[{'id':'poison','label':'伪造同名旁路线路','url':'/never-load-generic-video.mp4','quality':'4K','source_kind':'hub'}],'pansou_hits':[{'title':'伪造同名旁路线路'}],'magnet_hits':[]});return
                    if path=='/api/episode-progress':
                        prog=F['episodes']['saved_progress'] if q.get('episode_id')==F['episodes']['saved_progress']['episode_id'] else None
                        send(route,{'ok':True,'progress':prog,'items':[F['episodes']['saved_progress']] if q.get('media_id')==first['id'] else []});return
                    if path=='/api/recommend':send(route,{'ok':True,'recommend':{'items':[]}});return
                    send(route,{'ok':False,'error':'synthetic non-scope endpoint'});return
                if path=='/':f=web/'index.html'
                elif path.startswith('/assets/'):f=web/path[len('/assets/'):]
                else:f=web/path.lstrip('/')
                try:f=f.resolve();f.relative_to(web)
                except ValueError:route.abort();return
                if f.is_file() and f.suffix.lower() in STATIC_EXT:
                    mime='text/javascript' if f.suffix.lower() in {'.js','.mjs'} else mimetypes.guess_type(f.name)[0] or 'application/octet-stream'
                    route.fulfill(status=200,content_type=mime,body=f.read_bytes());return
                route.fulfill(status=404,body='synthetic file not found')
            ctx.route('**/*',serve);page=ctx.pages[0];page.on('pageerror',lambda e:exceptions.append(str(e)))
            report={'mode':mode,'viewport':w,'checks':[]}
            def pass_(s):report['checks'].append(s)
            def card_count(n):expect(page.locator('[data-ai-card]')).to_have_count(n,timeout=12000)
            def wait_api(pred,ms=5000):
                stop=time.monotonic()+ms/1000
                while time.monotonic()<stop:
                    if any(pred(e) for e in history):return
                    page.wait_for_timeout(50)
                raise AssertionError('expected API call missing')
            def no_overflow():
                overflow=page.evaluate("() => ({document:document.documentElement.scrollWidth-document.documentElement.clientWidth,section:(()=>{const a=document.querySelector('#aiShortDramaPage');return a?a.scrollWidth-a.clientWidth:999})()})")
                assert overflow['document']<=2 and overflow['section']<=2,f'layout horizontal overflow {overflow}'
            try:
                page.goto(ORIGIN+('/?platform='+mode if mode!='desktop' else '/'),wait_until='load',timeout=15000)
                nav=page.locator('[data-view="ai_short_drama"]' if mode=='desktop' else '[data-mtab="ai_short_drama"]')
                if mode=='desktop':
                    page.locator('#openSearchBtn').click();g=page.locator('#searchInput');expect(g).to_be_visible();g.fill('凡');wait_api(lambda e:e['path']=='/api/search/suggest' and e['q'].get('scope')=='all' and e['q'].get('q')=='凡');expect(page.locator('#searchSuggest [role=option]')).to_have_count(1);expect(page.locator('#searchSuggest [role=option]')).to_contain_text('凡人修仙传');page.wait_for_timeout(400)
                    assert not any(e['path']=='/api/search' for e in history),'typeahead sent full-search request';g.press('Escape');g.press('Escape');pass_('global search shell uses local suggestion scope; no full-search-per-keystroke')
                expect(nav).to_be_visible(timeout=10000);nav.click();expect(page.locator('#aiShortDramaPage')).to_be_visible(timeout=10000)
                wait_api(lambda e:e['path']=='/api/ai-short-dramas');card_count(24);no_overflow();pass_('first-class navigation + 24 cards with missing poster placeholders + no horizontal overflow')
                if mode=='desktop':
                    page.locator('#aiShortMore').click();expect(page.locator('#aiShortRetry')).to_be_visible(timeout=10000);card_count(24)
                    fail_page_2['enabled']=False;page.locator('#aiShortRetry').click();card_count(len(cards))
                    pages=[int(e['q'].get('page','1')) for e in history if e['path']=='/api/ai-short-dramas']
                    assert pages[:3]==[1,2,2],f'failed page skipped or previous page lost: {pages}';page2=[e for e in history if e['path']=='/api/ai-short-dramas' and e['q'].get('page')=='2'];assert len(page2)==2 and page2[0]['q'].get('snapshot_id') and page2[0]['q']['snapshot_id']==page2[1]['q'].get('snapshot_id'),'snapshot not pinned when retrying same page';pass_('page 2 hard failure retained page 1; retry same page with same snapshot, no duplicate')
                    page.locator('#aiShortReset').click();card_count(24);snapshot_mismatch['enabled']=True;page.locator('#aiShortMore').click();expect(page.locator('#aiShortMessage')).to_contain_text('目录批次已失效或改变');card_count(24);expect(page.locator('#aiShortRetry')).to_contain_text('从第一页刷新');snapshot_mismatch['enabled']=False;page.locator('#aiShortRetry').click();card_count(24);expect(page.locator('#aiShortMessage')).to_contain_text('AI 短剧目录');pass_('mixed snapshot rejected; retain old rows and restart from first page')
                page.locator('[data-ai-category="comic"]').click();wait_api(lambda e:e['path']=='/api/ai-short-dramas' and e['q'].get('category')=='comic')
                card_count(sum(c['ai_short']['category']=='comic' for c in cards));pass_('subtype filter sends correct route and updates list')
                page.locator('[data-ai-category="all"]').click();card_count(24)
                page.locator('#aiShortStatus').select_option('confirmed');card_count(sum(c['ai_short']['status']=='confirmed' for c in cards));pass_('confirmed evidence filter')
                page.locator('#aiShortStatus').select_option('all');card_count(24)
                page.locator('#aiShortSource').select_option('synthetic-a');card_count(sum(any(e['source_id']=='synthetic-a' for e in c['ai_short']['evidence']) for c in cards));pass_('attributed source filter')
                page.locator('#aiShortSource').select_option('all');card_count(24)
                page.locator('#aiShortSort').select_option('title');wait_api(lambda e:e['path']=='/api/ai-short-dramas' and e['q'].get('sort')=='title');card_count(24)
                page.locator('#aiShortSort').select_option('hot');card_count(24)
                s=page.locator('#aiShortSearch');s.fill('折纸行星');page.locator('#aiShortSubmit').click();card_count(1)
                assert '折纸行星' in page.locator('[data-ai-card]').first.inner_text();pass_('scoped in-zone search')
                s.fill('不存在的合成条目');page.locator('#aiShortSubmit').click();card_count(0);expect(page.locator('#aiShortMessage')).to_be_visible();empty=page.locator('#aiShortMessage').inner_text()
                s.fill('offline');page.locator('#aiShortSubmit').click();wait_api(lambda e:e['path']=='/api/ai-short-dramas' and e['q'].get('q')=='offline');expect(page.locator('#aiShortRetry')).to_be_visible();expect(page.locator('#aiShortMessage')).to_contain_text('暂不可用');offline=page.locator('#aiShortMessage').inner_text()
                assert empty.strip() and offline.strip() and empty!=offline,'healthy empty and all-sources unavailable rendered identically';pass_('unavailable distinct from genuinely empty')
                s.fill('partial');page.locator('#aiShortSubmit').click();card_count(24);expect(page.locator('#aiShortMessage')).to_contain_text('部分资源来源暂不可用');expect(page.locator('#aiShortMessage')).to_contain_text('本批收录范围有限');pass_('partial source and scan-truncation warnings retain results')
                s.fill('晨雾信箱');page.locator('#aiShortSubmit').click();card_count(3);pass_('three same-title distinct identities rendered')
                if mode=='desktop':
                    fav=page.locator('[data-ai-card]').first.locator('[data-ai-favorite]');expect(fav).to_be_visible();fav.click()
                    wait_api(lambda e:e['path']=='/api/user-state' and e['method']=='POST' and e.get('body',{}).get('favorite_change',{}).get('id')==first['id']);pass_('favorite uses existing state API and stable ID')
                    page.locator('[data-ai-card]').first.locator('[data-ai-open]').first.click();wait_api(lambda e:e['path']=='/api/detail/series/'+first['id'])
                    assert all('title' not in e['q'] for e in history if e['path']=='/api/detail/series/'+first['id']);expect(page.locator('#appMain')).to_contain_text(first['title']);expect(page.locator('#appMain')).not_to_contain_text('伪造同名旁路线路');pass_('exact detail using stable ID; malicious generic same-title hub line omitted')
                    page.locator('#detailBackBtn').click();card_count(3)
                    page.locator('[data-ai-card="ai-short:fixture:unrelated-other-source"]').locator('[data-ai-open]').first.click();wait_api(lambda e:e['path']=='/api/detail/series/ai-short:fixture:unrelated-other-source');expect(page.locator('#appMain')).to_contain_text('AI 短剧索引已失效');pass_('mismatched same-title detail response rejected; no silent replacement')
                    page.locator('#detailErrBack').click();card_count(3);s.fill('晨');wait_api(lambda e:e['path']=='/api/search/suggest' and e['q'].get('scope')=='ai_short_drama' and e['q'].get('q')=='晨');expect(page.locator('#aiShortSearchSuggest [role=option]')).to_have_count(3)
                    before=len([e for e in history if e['path']=='/api/detail/series/'+first['id']]);page.locator('#aiShortSearchSuggest [role=option]').first.click()
                    end=time.monotonic()+8
                    while len([e for e in history if e['path']=='/api/detail/series/'+first['id']])<=before and time.monotonic()<end:page.wait_for_timeout(50)
                    assert len([e for e in history if e['path']=='/api/detail/series/'+first['id']])>before,'suggestion did not use exact detail ID'
                    expect(page.locator('#appMain')).to_contain_text(first['title']);pass_('scoped live suggestion exact-ID detail integration')
                    page.locator('#detailBackBtn').click();card_count(3);resume=page.locator('[data-ai-card]').first.locator('[data-ai-resume]');expect(resume).to_be_visible();resume.click();expect(page.locator('#playerEmptyState')).to_be_visible(timeout=12000)
                    expect(page.locator('#playerEmptyDesc')).to_contain_text('不会使用其他同名影片');expect(page.locator('#playerEmptySearchBtn')).to_be_hidden()
                    assert not any(e['path']=='/api/detail/enrich' or (e['path']=='/api/media/resolve-meta' and first['id'] in json.dumps(e.get('body',{}))) for e in history),'AI identity went through generic title fallback';pass_('resume uses same identity; no source does not trigger generic deep search')
                    assert not any(e['path']=='/api/search' for e in history),'typeahead wrongly called full search endpoint'
                report['ok']=True
            except Exception as e:report['ok']=False;report['error']=str(e)[:1000]
            finally:
                report['pageerrors']=exceptions;report['blocked_external_requests']=blocked;report['requests']=history;ctx.close();evidence.append(report)
    r={'notice':'Actual Biro web UI with mocked API; no backend classifier/native player verification','ok':all(x['ok'] and not x['pageerrors'] for x in evidence),'runs':evidence}
    if a.out:a.out.write_text(json.dumps(r,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print(json.dumps(r,ensure_ascii=False,indent=2));return 0 if r['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
