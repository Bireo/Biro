#!/usr/bin/env python3
"""Read-only route/visible navigation inventory from current source (not claim of runtime coverage)."""
import argparse,json,pathlib,re,sys,time
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage
def group(path):
    for prefix,name in [
      ('/api/ai-short','AI catalog'),('/api/search','Search'),('/api/discover','Discover'),('/api/browse','Catalog'),
      ('/api/detail','Detail'),('/api/episode-progress','Progress'),('/api/progress','Progress'),('/api/user-state','Favorites/Sync'),
      ('/api/sync','Favorites/Sync'),('/api/vod','Unified sources'),('/api/sources','Library/Sources'),('/api/library','Library/Sources'),
      ('/api/play','Playback'),('/api/media','Playback'),('/api/hls','Playback'),('/api/stream','Playback'),
      ('/api/cast','DLNA/Handoff'),('/api/purify','Purification'),('/api/subtitle','Subtitles'),('/api/ocr','OCR'),
      ('/api/packs','Optional packs'),('/api/updater','Updater'),('/api/settings','Settings'),('/api/hardware','Hardware'),('/api/ai/','Hardware/AI runtime')]:
        if path.startswith(prefix):return name
    return 'Other API (review required)'
def main():
    configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('--out',type=pathlib.Path,required=True);a=p.parse_args()
    src=(ROOT/'crates/cinema-server/src/lib.rs').read_text(encoding='utf8')
    rows=[]
    # Enumerate literal router bindings and declared HTTP method combinations only; dynamic/nested
    # routes and helper-internal calls require source review, so numbers are lower-bound inventory.
    for m in re.finditer(r'\.route\(\s*"([^"]+)"\s*,\s*(.*?)\)\s*',src,re.S):
        # Read up to closing chained router call, preserving POST/GET combinations.
        line=src[m.start():src.find('\n',m.start()) if '\n' in src[m.start():] else len(src)]
        path=m.group(1)
        methods=sorted(set(re.findall(r'\b(get|post|put|delete|patch|head|options)\s*\(',line)))
        rows.append({'path':path,'methods_in_literal':methods,'group':group(path),'default_test_policy':'fixture or read-only only; no destructive/provider/account actions'})
    html=(ROOT/'apps/cinema_web/index.html').read_text(encoding='utf8')
    nav=sorted(set(re.findall(r'data-view="([^"]+)"',html)));mobile=sorted(set(re.findall(r'data-mtab="([^"]+)"',html)))
    report={'utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'literal_routes':len(rows),'routes':rows,
            'desktop_navigation':nav,'mobile_navigation':mobile,'not_asserting_coverage':True}
    with a.out.open('x',encoding='utf8') as f:json.dump(report,f,indent=2,ensure_ascii=False)
    print(json.dumps({'routes':len(rows),'desktop_navigation':nav,'mobile_navigation':mobile},ensure_ascii=True))
if __name__=='__main__':main()
