"""Real localhost Biro DOM/style parity across the existing film, series, anime and AI catalogs.

Use --binary with the local-only synthetic-source fixture (populated pages required).
Use --base-url for an explicitly authorized isolated localhost normal preview.
Never drives external sites, private catalogs, media playback, or writes to app settings.
"""
from __future__ import annotations
import argparse,contextlib,json,os,re,sys,tempfile
from pathlib import Path
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
ROOT=Path(__file__).resolve().parents[1]
VIEWPORTS=((1747,995),(1280,768),(390,830))
VIEWS=('movie','series','anime','ai_short_drama')
ANDROID='Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Mobile Safari/537.36'
METRICS_JS="""()=>{
 const shell=document.getElementById('catalogShell');
 const box=(el)=>{if(!el)return null;const r=el.getBoundingClientRect(),s=getComputedStyle(el);const round=n=>Math.round(n*100)/100;
  return {x:round(r.x),y:round(r.y),width:round(r.width),height:round(r.height),fontSize:s.fontSize,lineHeight:s.lineHeight,
    fontFamily:s.fontFamily,fontWeight:s.fontWeight,background:s.backgroundColor,color:s.color,borderRadius:s.borderRadius,
    padding:s.padding,margin:s.margin,display:s.display,columns:s.gridTemplateColumns,rowGap:s.rowGap,columnGap:s.columnGap};};
 const q=(sel)=>shell?.querySelector(sel);
 return {view:shell?.dataset.catalogView,theme:document.body.classList.contains('theme-light')?'light':'dark',
  mobile:document.body.classList.contains('biro-mobile'),viewport:[innerWidth,innerHeight],overflow:document.documentElement.scrollWidth>innerWidth+1,
  titleText:q('#catalogTitleEl')?.textContent,statusText:q('#catalogStatusLine')?.textContent,
  shell:box(shell),header:box(q('.page-header')),title:box(q('#catalogTitleEl')),subtitle:box(q('#catalogStatusLine')),
  toolbar:box(q('.catalog-filter-shell')),topbar:box(q('.catalog-top-bar')),categoryStrip:box(q('.catalog-sub-strip')),
  sortBar:box(q('.inline-seg-pill')),filterBtn:box(q('.drawer-toggle-btn')),activePill:box(q('.catalog-sub-strip .filter-pill.active')),
  grid:box(q('.poster-grid')),card:box(q('.poster-grid .poster-card')),poster:box(q('.poster-grid .poster-card .poster-frame')),
  count:shell?.querySelectorAll('.poster-grid .poster-card').length||0,
  forbidden:!!document.querySelector('#aiShortDramaPage,#aiShortSearch,#aiShortSourcesPanel')};
}"""
def loopback(url):
    u=urlsplit(url)
    return u.scheme in ('http','https') and u.hostname in ('127.0.0.1','localhost','::1')
def context_options(work,w,h):
    args=['--disable-background-networking','--disable-component-update','--no-first-run',
          '--disable-breakpad','--disable-crash-reporter','--disable-gpu','--disable-gpu-shader-disk-cache',
          '--disk-cache-dir='+str(work/'cache'),'--crash-dumps-dir='+str(work/'crash')]
    out={'headless':True,'viewport':{'width':w,'height':h},'args':args,'service_workers':'block'}
    if os.getenv('BIRO_TEST_BROWSER'):out['executable_path']=os.environ['BIRO_TEST_BROWSER']
    if w<=400:out.update(user_agent=ANDROID,is_mobile=True,has_touch=True,device_scale_factor=1)
    return out
def navigate(page,view,mobile):
    if not mobile:page.locator(f'#navPill [data-view="{view}"]').click()
    elif view=='ai_short_drama':page.locator('#mobileTabBar [data-mtab="ai_short_drama"]').click()
    else:
        page.locator('#mobileTabBar [data-mtab="all"]').click()
        page.locator(f'#catalogShell [data-mobile-cat-view="{view}"]').click()
    page.wait_for_selector(f'#catalogShell[data-catalog-view="{view}"]')
    page.wait_for_function("""()=>{const el=document.querySelector('#catalogShell');return el&&!el.querySelector('.skel-poster-card')&&
      !/加载中|正在多源|正在聚合|读取目录/.test(el.querySelector('#catalogStatusLine')?.textContent||'');}""",timeout=45000)
    # Wait for the view-enter transition and the new grid's CSS layout.
    page.wait_for_timeout(350)
def assert_same(reference,actual,allow_empty=False):
    assert not actual['forbidden'], 'obsolete independent AI UI present'
    assert not actual['overflow'], 'document horizontal overflow'
    assert actual['theme']==reference['theme'] and actual['mobile']==reference['mobile']
    common=['header','title','subtitle','toolbar','topbar','categoryStrip','activePill']
    for part in common:
        ref,cur=reference[part],actual[part];assert ref and cur,(part,ref,cur)
        for k in ('x','y','height'):
            assert abs(ref[k]-cur[k])<=1.5,(part,k,ref[k],cur[k])
        if part not in ('title','subtitle','activePill'):
            assert abs(ref['width']-cur['width'])<=1.5,(part,'width',ref['width'],cur['width'])
        if part in ('title','subtitle','activePill'):
            for k in ('fontSize','fontWeight','lineHeight','fontFamily','background','color','borderRadius'):
                assert ref[k]==cur[k],(part,k,ref[k],cur[k])
    if not actual['count']:
        assert allow_empty,'AI catalog is empty; populated grid parity not established'
        return 'shell_only_no_AI_cards'
    assert reference['count'],'reference catalog empty; no populated grid comparison'
    for part in ('grid','card','poster'):
        ref,cur=reference[part],actual[part]
        assert ref and cur,(part,ref,cur)
        for k in ('x','y','width'):
            assert abs(ref[k]-cur[k])<=1.5,(part,k,ref[k],cur[k])
        if part=='grid':
            for k in ('columns','rowGap','columnGap'):
                assert ref[k]==cur[k],(part,k,ref[k],cur[k])
        if part=='poster':
            for k in ('height','borderRadius'):
                if isinstance(ref[k],(float,int)):assert abs(ref[k]-cur[k])<=1.5,(part,k)
                else:assert ref[k]==cur[k],(part,k)
    return 'populated_grid_same'
def collect(base,out,allow_empty=False,width=None):
    if not loopback(base):raise ValueError('local preview only')
    from playwright.sync_api import sync_playwright
    results={}
    with sync_playwright() as pp:
        for w,h in VIEWPORTS:
            if width is not None and w!=width:continue
            with tempfile.TemporaryDirectory(prefix='biro-layout-browser-') as work:
                ctx=pp.chromium.launch_persistent_context(str(Path(work)/'userdata'),**context_options(Path(work),w,h))
                denied=[];errors=[]
                try:
                    def guard(route):
                        req=route.request
                        if (not loopback(req.url) or req.method not in ('GET','HEAD') or req.resource_type=='media'
                            or '/api/purify/' in req.url):denied.append((req.method,req.resource_type));route.abort()
                        else:route.continue_()
                    ctx.route('**/*',guard)
                    page=ctx.pages[0];page.on('pageerror',lambda e:errors.append(str(e)[:180]))
                    page.goto(base,wait_until='domcontentloaded',timeout=45000)
                    page.wait_for_selector('#mobileTabBar' if w<=400 else '#navPill')
                    width_data={}
                    for view in VIEWS:
                        navigate(page,view,w<=400)
                        metric=page.evaluate(METRICS_JS);width_data[view]=metric
                        page.screenshot(path=str(out/f'{w}-{view}.png'))
                    results[str(w)]=width_data
                    (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
                    reference=width_data['movie']
                    for other in ('series','anime'):
                        assert_same(reference,width_data[other],False)
                    verdict=assert_same(reference,width_data['ai_short_drama'],allow_empty)
                    width_data['parity']=verdict;width_data['blocked_request_count']=len(denied);width_data['page_errors']=errors
                    assert not errors,errors
                    results[str(w)]=width_data
                    (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
                    print(w,verdict,'title',width_data['ai_short_drama']['title']['fontSize'],'grid',width_data['ai_short_drama']['grid']['columns'] if width_data['ai_short_drama']['grid'] else 'empty',flush=True)
                finally:ctx.close()
    return results
def prepare_layout_fixture(af):
    # Invented posters satisfy the regular catalog's cover requirement. They are
    # generated here from solid test colours, not copied from any title or site.
    import struct,zlib
    def png(index):
        w,h=60,90
        a=40+index%100; b=55+(index*3)%110;c=65+(index*7)%105
        rows=b''.join(b'\0'+bytes([a,min(220,b+y//6),c])*w for y in range(h))
        def chunk(tag,data):return struct.pack('!I',len(data))+tag+data+struct.pack('!I',zlib.crc32(tag+data)&0xffffffff)
        return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('!2I5B',w,h,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(rows))+chunk(b'IEND',b'')
    original_send=af.LocalFixture._send
    original_get=af.LocalFixture.do_GET
    def fixture_send(handler,code,ct,body):
        if 'application/json' in ct:
            try:
                obj=json.loads(body)
                for item in obj.get('list',[]):
                    if isinstance(item,dict) and 'vod_id' in item:
                        item['vod_pic']=f'http://127.0.0.1:{handler.server.server_port}/poster-{item["vod_id"]}.png'
                        route=item.get('vod_play_url','')
                        # Handle older fixture variants that used extensionless local routes.
                        item['vod_play_url']=re.sub(r'(/clip-[0-9]+(?:-[0-9]+)?)(?=#|$)',r'\1.mp4',route)
                body=json.dumps(obj,ensure_ascii=False).encode()
            except (ValueError,TypeError,AttributeError):pass
        return original_send(handler,code,ct,body)
    def fixture_get(handler):
        match=re.fullmatch(r'/poster-([0-9]+)\.png',urlsplit(handler.path).path)
        if match:return original_send(handler,200,'image/png',png(int(match.group(1))))
        return original_get(handler)
    af.LocalFixture._send=fixture_send
    af.LocalFixture.do_GET=fixture_get
    af.CLASSES.update({94:'动作片',95:'国产剧',96:'国产动漫',97:'大陆综艺'})
    af.A_ROWS[:0]=[(str(5000+i),94+i%4,f'本地合成目录 {i:02}') for i in range(18)]
    af.B_ROWS[:0]=[(str(6000+i),94+i%4,f'本地合成目录B {i:02}') for i in range(18)]

def run():
    parser=argparse.ArgumentParser()
    mode=parser.add_mutually_exclusive_group(required=True);mode.add_argument('--binary',type=Path);mode.add_argument('--base-url')
    parser.add_argument('--out',type=Path,required=True);parser.add_argument('--allow-empty-ai',action='store_true');parser.add_argument('--width',type=int,choices=[w for w,h in VIEWPORTS])
    a=parser.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for key in ('TEMP','TMP','TMPDIR'):os.environ[key]=str(out)
    tempfile.tempdir=str(out)
    if a.base_url:collect(a.base_url.rstrip('/'),out,a.allow_empty_ai,a.width);return
    sys.path.insert(0,str(ROOT/'scripts'/'biro_benchmark'))
    import ai_fixture as af
    prepare_layout_fixture(af)
    with af.serve_ai(out,clip=b'') as (fixture,origin),af.real_ai_server(a.binary.resolve(),out/'profile',origin) as base:
        collect(base,out,False,a.width)
if __name__=='__main__':run()
