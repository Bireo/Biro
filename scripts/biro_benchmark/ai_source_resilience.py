#!/usr/bin/env python3
"""Loopback source resilience / negative tests. No real provider stress or scanning."""
import argparse,json,pathlib,sys,tempfile,time,urllib.request,urllib.parse,urllib.error
sys.dont_write_bytecode=True
from run import configure_bench_storage,digest
from ai_fixture import serve_ai,real_ai_server,A,B,provider_id
from api_contract import require
OPEN=urllib.request.build_opener(urllib.request.ProxyHandler({}))
AI='/api/ai-short-dramas'
def fetch(base,path,query=None,timeout=60):
    url=base+path+('?'+urllib.parse.urlencode(query) if query else '')
    try:
        with OPEN.open(url,timeout=timeout) as response:return response.status,json.load(response)
    except urllib.error.HTTPError as e:
        try:reply=json.load(e)
        except Exception:reply={}
        return e.code,reply

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    args=p.parse_args();exe=args.server.resolve(strict=True)
    report={'server_sha256':digest(exe.read_bytes()),'cases':[],'data_scope':'deliberate local simulated HTTP faults, no external target'}
    with tempfile.TemporaryDirectory(prefix='biro-ai-faults-') as d:
        root=pathlib.Path(d)
        with serve_ai(root) as (mock,origin):
            cases=['normal','403','520','empty','malformed','schema','duplicate','partial-page','timeout']
            normal_ids=None
            for scenario in cases:
                mock.scenario=scenario;mock.phase=scenario;t=time.monotonic();row={'scenario':scenario}
                try:
                    with real_ai_server(exe,root/scenario,origin) as base:
                        status,x=fetch(base,AI,dict(page=1,page_size=60))
                        ids=[c.get('id') for c in x.get('items',[])]
                        row.update(http=status,source_status=x.get('source_status'),items=len(ids),scan_truncated=x.get('scan_truncated'),source_succeeded=x.get('sources_succeeded'))
                        require(len(ids)==len(set(ids)),'duplicate work IDs in source result')
                        if scenario=='normal':
                            require(len(ids)>30,'fixture baseline not populated');normal_ids=set(ids)
                        elif scenario=='duplicate':
                            require(normal_ids is not None and set(ids)==normal_ids,'duplicate raw source changed canonical works')
                        elif scenario in ('403','520','empty','malformed','schema'):
                            require(not ids and (x.get('source_status') in ('empty','unavailable','partial') or x.get('ok') is False),
                                     'bad/empty source fabricated a result or claimed ready')
                        elif scenario=='partial-page':
                            require(ids and x.get('source_status')=='partial' and len(ids)<len(normal_ids or []),
                                     'second-page failure lost valid rows or was not marked partial')
                        elif scenario=='timeout':
                            require(x.get('source_status') in ('partial','unavailable') and len(ids)<len(normal_ids or []),'delayed source not transparently handled')
                        # Real server should remain responsive despite malformed data and delayed provider.
                        st,settings=fetch(base,'/api/settings',timeout=6)
                        require(st==200 and settings.get('ok') is True,'service not responsive after injected fault')
                        row['ok']=True
                except Exception as e:row['ok']=False;row['error']=str(e)[:400]
                row['seconds']=round(time.monotonic()-t,2);report['cases'].append(row)
            report['mock_events']=[{'scenario':x['phase'],'path':x['path'],'ac':x['ac'],'pg':x['pg'],'t':x['t']} for x in mock.requests]
    report['ok']=all(x.get('ok') for x in report['cases'])
    if args.out:
        with args.out.open('x',encoding='utf8') as f:json.dump(report,f,indent=2,ensure_ascii=False)
    print(json.dumps({'ok':report['ok'],'cases':report['cases']},ensure_ascii=True))
    return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
