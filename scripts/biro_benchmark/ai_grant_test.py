#!/usr/bin/env python3
"""Real Biro source-grant transition against owned synthetic source URLs only."""
import argparse,json,pathlib,sys,tempfile,time
sys.dont_write_bytecode=True
from run import configure_bench_storage,digest
from ai_fixture import serve_ai,real_ai_server,A,B,provider_id
from ai_search_real import api,request,AI,SUG,cards,phase
from api_contract import require

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path);a=p.parse_args()
    exe=a.server.resolve(strict=True)
    report={'server_sha256':digest(exe.read_bytes()),'checks':[],'fixture_only':True,'ok':False}
    with tempfile.TemporaryDirectory(prefix='biro-ai-grant-') as d:
        root=pathlib.Path(d)
        with serve_ai(root) as (fixture,origin), real_ai_server(exe,root/'profile',origin) as base:
            try:
                # Empty paired optional category fields mean auto-detect exact taxonomy via ac=list.
                def update(a_enabled,b_enabled):
                    return api(base,AI+'/sources',body={'authorized':True,'grants':[
                        {'source_id':A,'enabled':a_enabled,'category_id':None,'category_name':None},
                        {'source_id':B,'enabled':b_enabled,'category_id':None,'category_name':None}]})
                phase(fixture,'grant-A-only');update(True,False)
                items=api(base,AI,dict(page=1,page_size=60))
                ids={c['id'] for c in cards(items)}
                require(provider_id(A,'104') in ids and provider_id(B,'901') not in ids,'grant did not restrict source membership')
                require(any(x['phase']=='grant-A-only' and x['path']=='/mac-a' and x['ac']=='list' for x in fixture.requests),'auto discovery never read exact source taxonomy')
                report['checks'].append('grant one existing synthetic source without typing category; taxonomy discovered automatically')
                snapshot=items.get('snapshot_id')
                phase(fixture,'grant-B-only');update(False,True)
                code,j=request(base,AI,dict(page=2,page_size=60,snapshot_id=snapshot))
                require(code==409 and j.get('ok') is False,'revocation did not invalidate old pagination token')
                new=api(base,AI,dict(page=1,page_size=60))
                ids={c['id'] for c in cards(new)}
                require(provider_id(B,'901') in ids and provider_id(A,'104') not in ids,'revoked source reappeared')
                report['checks'].append('revoked source excluded and stale paging lease explicitly rejected')
                phase(fixture,'grant-none');update(False,False)
                none=api(base,AI,dict(page=1,page_size=60))
                require(not cards(none) and none.get('sources_queried')==0,'disabled all still queried provider')
                suggest=api(base,SUG,dict(q='\u51e1',scope='ai_short_drama'))
                require(not suggest.get('items'),'revoked index still suggests content')
                report['checks'].append('all disabled: zero AI provider queries and zero stale suggestions')
                report['ok']=True
            except Exception as e:report['failure']=str(e)[:450]
            report['provider_requests']=fixture.requests
    if a.out:
        with a.out.open('x',encoding='utf8') as f:json.dump(report,f,indent=2,ensure_ascii=False)
    print(json.dumps({k:v for k,v in report.items() if k!='provider_requests'},ensure_ascii=True));return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
