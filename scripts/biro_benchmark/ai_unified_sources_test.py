#!/usr/bin/env python3
"""Real unified source settings and official-link-only catalogue, isolated DB and loopback fixture."""
import argparse,json,pathlib,sys,tempfile
from urllib.parse import quote,urlsplit
sys.dont_write_bytecode=True
from run import configure_bench_storage,digest
from ai_fixture import serve_ai,real_ai_server,A,B,provider_id
from ai_search_real import api,request,AI,SUG,DETAIL,cards,phase
from api_contract import require
CCTV='official_catalog:cctv_ai'
def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    a=p.parse_args();exe=a.server.resolve(strict=True)
    report={'server_sha256':digest(exe.read_bytes()),'checks':[],'ok':False}
    with tempfile.TemporaryDirectory(prefix='biro-unified-source-') as d:
        root=pathlib.Path(d)
        with serve_ai(root) as (f,origin),real_ai_server(exe,root/'profile',origin) as base:
            try:
                def setmode(source,**kw):return api(base,'/api/vod/sources/toggle',body={'id':source,**kw})
                def registry():return {s['id']:s for s in api(base,'/api/vod/sources')['sources']}
                first=registry()
                require(first[A]['enabled'] and first[A]['ai_short']['mode']=='auto','existing source default not automatic unified')
                setmode(B,ai_short_mode='off');phase(f,'unified-A-only')
                x=api(base,AI,dict(page=1,page_size=60))
                ids={z['id'] for z in cards(x)}
                require(provider_id(A,'104') in ids and provider_id(B,'901') not in ids,'source mode off not respected')
                rr=registry()
                require(rr[B]['enabled'] and rr[B]['ai_short']['mode']=='off','specialist toggle incorrectly disabled ordinary source')
                require(rr[A]['ai_short']['categories'],'capability labels not surfaced in unified source settings')
                report['checks'].append('existing provider mode auto; source capability/category shown; AI-off preserves ordinary source')
                snap=x.get('snapshot_id')
                setmode(A,enabled=False);setmode(B,ai_short_mode='auto')
                code,bad=request(base,AI,dict(page=2,page_size=60,snapshot_id=snap))
                require(code==409 and bad.get('ok') is False,'source mode change kept obsolete snapshot')
                y=api(base,AI,dict(page=1,page_size=60))
                ids={z['id'] for z in cards(y)}
                require(provider_id(B,'901') in ids and provider_id(A,'104') not in ids,'global disabled source still in AI catalogue')
                report['checks'].append('global provider off updates AI and invalidates pagination')
                # Invalid mode only exercises schema validation on disposable source state.
                st,bad=request(base,'/api/vod/sources/toggle',body={'id':A,'ai_short_mode':'not-a-valid-mode'})
                require(bad.get('ok') is False and not registry()[A]['enabled'],'invalid source mode unexpectedly mutated fixture')
                setmode(B,ai_short_mode='off')
                empty=api(base,AI,dict(page=1,page_size=60))
                require(not cards(empty) and empty.get('sources_queried')==0,'all AI providers disabled still queried')
                require(not api(base,SUG,dict(q='\u51e1',scope='ai_short_drama')).get('items'),'revoked provider remains in suggestion cache')
                report['checks'].append('invalid mode rejected; disabled all gives zero queries and zero stale suggestions')
                # Curated official metadata/public watch links from the app's own vetted registry.
                # This is not synthetic video, and we do NOT open the links or request playback.
                setmode(CCTV,enabled=True,ai_short_mode='auto');phase(f,'official-metadata-only')
                z=api(base,AI,dict(page=1,page_size=60,source=CCTV))
                official=cards(z)
                require(official and all(v.get('ai_short',{}).get('availability')=='official_watch' for v in official),'official source not discoverable as link-only')
                special=official[0];did=special['id']
                d=api(base,DETAIL+special['kind']+'/'+quote(did,safe=''))
                detail=d.get('detail',d); item=detail.get('item',{})
                require(item.get('id')==did and not detail.get('streams'),'official link-only detail falsely exposes native streams')
                eps=detail.get('episodes') or []
                require(len(eps)==6 and all(not e.get('streams') for e in eps),'official episode links must not become native streams')
                meta=item.get('ai_short') or d.get('ai_short') or detail.get('ai_short') or {}
                watch=meta.get('official_watch_url') or special['ai_short'].get('official_watch_url')
                host=urlsplit(watch or '').hostname
                require(host and (host=='cctv.com' or host.endswith('.cctv.com')),'official watch link not verified CCTV host')
                report['checks'].append('actual official CCTV metadata and six episodes, official host links; no native stream and never followed a media URL')
                report['official_work_count']=len(official);report['official_episode_count']=len(eps)
                report['ok']=True
            except Exception as e:report['failure']=str(e)[:500]
            report['mock_provider_requests']=f.requests
    if a.out:
        with a.out.open('x',encoding='utf8') as fp:json.dump(report,fp,indent=2,ensure_ascii=False)
    print(json.dumps({k:v for k,v in report.items() if k!='mock_provider_requests'},ensure_ascii=True))
    return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
