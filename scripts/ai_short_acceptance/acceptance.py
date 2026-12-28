#!/usr/bin/env python3
"""Independent synthetic acceptance oracle; not an implementation of the Biro classifier.

`python -B acceptance.py selftest` checks fixture consistency and validator sensitivity only.
To test the real backend, export measured observations from an isolated Biro adapter and
run `python -B acceptance.py check observations.json`. Do not label selftest as product PASS.
No network, media, accounts or private user resources are accessed.
"""
from __future__ import annotations
from pathlib import Path
from collections import Counter
import argparse, json, copy, sys

ROOT = Path(__file__).resolve().parent
F = json.loads((ROOT/'fixtures.json').read_text(encoding='utf-8'))
SRC = {s['id'] for s in F['source_options']}
STATUSES = {'source_declared','confirmed'}
CATEGORIES = {'live_action','comic','animation','unknown'}
SOURCE_STATUS = {'ready','empty','unavailable','partial'}
class ContractError(AssertionError): pass

def need(ok, msg):
    if not ok: raise ContractError(msg)

def result(items=None, *, page=1, size=2, total=0, has_more=False, source_status='ready', queried=4):
    return {'ok':True,'items':items or [],'page':page,'page_size':size,'total':total,
        'has_more':has_more,'source_status':source_status,'sources_queried':queried,
        'classified_count':len(F['mock_contract_cards']),'source_options':copy.deepcopy(F['source_options'])}

def inspect_listing(r, *, scenario='listing', expected_page=None, expected_status=None):
    need(isinstance(r,dict),f'{scenario}: object response expected')
    need(r.get('ok') is True,f'{scenario}: ok not true')
    need(r.get('source_status') in SOURCE_STATUS,f'{scenario}: invalid source_status')
    if expected_status: need(r['source_status']==expected_status,f'{scenario}: wrong source_status')
    for key in ('page','page_size','total','sources_queried','classified_count'):
        need(type(r.get(key)) is int and r[key]>=0,f'{scenario}: invalid {key}')
    if expected_page: need(r['page']==expected_page,f'{scenario}: page changed')
    need(r['page']>0 and 0<r['page_size']<=100,f'{scenario}: invalid pagination bounds')
    need(type(r.get('has_more')) is bool,f'{scenario}: has_more missing')
    need(isinstance(r.get('items'),list),f'{scenario}: items must be an array')
    need(len(r['items'])<=r['page_size'],f'{scenario}: page too large')
    if r['source_status'] in {'empty','unavailable'}:
        need(not r['items'] and not r['has_more'],f'{scenario}: misleading empty/unavailable rows')
    ids=[]
    for card in r['items']:
        need(isinstance(card,dict),f'{scenario}: invalid card')
        cid=card.get('id'); need(isinstance(cid,str) and cid.startswith('ai-short:') and '://' not in cid,f'{scenario}: unstable/URL id')
        ids.append(cid)
        need(card.get('kind')=='series',f'{scenario}: invalid backing media kind: {cid}')
        need(isinstance(card.get('title'),str) and card['title'].strip(),f'{scenario}: missing title')
        a=card.get('ai_short'); need(isinstance(a,dict),f'{scenario}: no classification evidence')
        need(a.get('status') in STATUSES and a.get('category') in CATEGORIES,f'{scenario}: ambiguous AI truth/category')
        need(a.get('confidence') in {'strong','moderate'},f'{scenario}: invalid confidence')
        need(isinstance(a.get('evidence'),list) and a['evidence'],f'{scenario}: missing evidence')
        for ev in a['evidence']:
            need(isinstance(ev,dict) and all(isinstance(ev.get(k),str) and ev[k].strip() for k in ('kind','source_id','label')),
                 f'{scenario}: evidence lacks attribution')
            need(ev['source_id'] in SRC,f'{scenario}: unknown or disabled source leaked into fixture')
        need(type(a.get('source_count')) is int and a['source_count']>=1,f'{scenario}: invalid source_count')
        need(a['source_count'] <= len({ev['source_id'] for ev in a['evidence']}),f'{scenario}: claimed unattributed source count')
    need(len(ids)==len(set(ids)),f'{scenario}: duplicate work IDs in one page')
    need(isinstance(r.get('source_options'),list),f'{scenario}: source options missing')
    need(all(o.get('id') in SRC and o.get('label') for o in r['source_options']),f'{scenario}: disabled/unknown source option')
    return ids

def inspect_classifications(rows, *, stage):
    """Adapter observation for one input at a time; group identity exported after aggregation."""
    need(isinstance(rows,list),f'{stage}: missing classification observations')
    table={r['case_id']:r for r in rows}
    expected={r['case_id']:r['expected'] for r in F['raw_maccms']}
    need(len(table)==len(rows) and set(table)==set(expected),f'{stage}: missing/duplicate fixture cases')
    good={}
    for name,e in expected.items():
        m=table[name]
        need(m.get('admit') is e['admit'],f'{stage}: misclassified {name}')
        if e['admit']:
            need(m.get('status')==e['status'],f'{stage}: unsupported evidence certainty on {name}')
            need(m.get('category')==e['category'],f'{stage}: misclassified AI subtype {name}')
            mid=m.get('media_id')
            need(isinstance(mid,str) and mid and '://' not in mid,f'{stage}: no stable ID for {name}')
            good[name]=mid
    groups=F['expected_identity_groups']
    expected_id_by_group={g:{good[c] for c in cases} for g,cases in groups.items()}
    need(all(len(ids)==1 for ids in expected_id_by_group.values()),f'{stage}: verified same work not deduplicated')
    need(len({next(iter(ids)) for ids in expected_id_by_group.values()})==len(groups),f'{stage}: different works merged on title or weak evidence')
    return good

def check(o):
    a=inspect_classifications(o['classifications'],stage='initial classification')
    b=inspect_classifications(o['classifications_reordered'],stage='sources/order reversed')
    need(a==b,'work identity changes when provider order changes')
    listings=o['listings']
    all_ids=[]
    for i,p in enumerate(listings['pages'],1):
        all_ids.extend(inspect_listing(p,scenario=f'full page {i}',expected_page=i))
        need(p['total']==len(set(a.values())),f'full page {i}: total is not stable admitted unique count')
        need(p['has_more']==(i<len(listings['pages'])),f'full page {i}: inconsistent has_more')
    need(len(all_ids)==len(set(all_ids)) and set(all_ids)==set(a.values()),'pagination dropped or duplicated an admitted work')
    need(all(aid==bid for aid,bid in zip(all_ids,listings['replayed_ids'])) and len(all_ids)==len(listings['replayed_ids']),'sort/page tie order is unstable')
    for category in ['live_action','comic','animation','unknown']:
        p=listings['by_category'][category]; ids=inspect_listing(p,scenario=f'category {category}')
        need(all(c['ai_short']['category']==category for c in p['items']),f'category filter leaked other subtype {category}')
        need(bool(ids),f'category fixture expected a nonempty result: {category}')
    confirmed=listings['confirmed']; inspect_listing(confirmed,scenario='confirmed filter')
    need(len(confirmed['items'])==1 and confirmed['items'][0]['ai_short']['status']=='confirmed','confirmed filter leaked source declarations')
    ps=listings['source_a']; inspect_listing(ps,scenario='source filter')
    need(ps['items'] and all(any(ev['source_id']=='synthetic-a' for ev in c['ai_short']['evidence']) for c in ps['items']),'source filter leaked another provider or lost expected matches')
    inspect_listing(listings['empty'],scenario='healthy empty',expected_status='empty')
    inspect_listing(listings['unavailable'],scenario='all sources failed',expected_status='unavailable')
    inspect_listing(listings['partial'],scenario='some sources failed',expected_status='partial')
    need(bool(listings['partial']['items']),'partial failure should retain admitted rows')
    t=o['retry_trace']; need(t['requested_pages']==[1,2,2] and t['visible_ids_before_failure']==t['visible_ids_after_failure'], 'page error discarded existing data or skipped page on retry')
    need(len(t['visible_ids_after_retry'])==len(set(t['visible_ids_after_retry'])) and set(t['visible_ids_before_failure']) < set(t['visible_ids_after_retry']), 'retry duplicated or failed to append')
    e=o['episode_observations']; before={ep['episode']:ep['id'] for ep in e['before']}; after={ep['episode']:ep['id'] for ep in e['after']}
    need(set(before)=={2,3} and set(after)=={1,2,3} and all(before[n]==after[n] for n in before),'inserting missing first episode rekeys an existing episode')
    need(len(set(after.values()))==3,'multiple episodes share ID')
    for k,expected in F['episodes']['stream_expectations'].items():
        need(set(e['lines_by_episode'][k])==set(expected),f'episode {k} mapped wrong lines (do not fallback by index)')
    p=e['resumed']; need(p['media_id']==a['live-a'] and p['episode_id']==before[2] and p['episode_number']==2 and p['position_ms']==19000,'resume transferred to index/another episode/timestamp')
    need(e['other_episode_position_ms']==0,'per-episode progress leaked onto another episode')
    return {'classification_cases':len(a)+sum(not r['expected']['admit'] for r in F['raw_maccms']), 'unique_works':len(set(a.values())), 'pages':len(listings['pages']), 'backend_contract':'observations passed (only as reliable as supplied actual adapter trace)'}

def mock_observations():
    """Reference observations for testing this oracle, never product evidence."""
    a=[]
    for row in F['raw_maccms']:
        e=row['expected']; a.append({'case_id':row['case_id'],'admit':e['admit'],'category':e['category'],'status':e['status'],'media_id':'ai-short:fixture:'+e['identity_group'] if e['admit'] else None})
    cards=F['mock_contract_cards']; n=len(cards)
    pages=[result(cards[i:i+2],page=i//2+1,size=2,total=n,has_more=i+2<n) for i in range(0,n,2)]
    def selected(pred):
        c=[x for x in cards if pred(x)]; return result(c,size=24,total=len(c),source_status='ready' if c else 'empty')
    return {'classifications':a,'classifications_reordered':copy.deepcopy(list(reversed(a))),'listings':{'pages':pages,'replayed_ids':[c['id'] for c in cards],
       'empty':result(source_status='empty'),'unavailable':result(source_status='unavailable',queried=4),'partial':result(cards[:1],size=2,total=1,source_status='partial'),
       'by_category':{k:selected(lambda c,k=k:c['ai_short']['category']==k) for k in CATEGORIES},'confirmed':selected(lambda c:c['ai_short']['status']=='confirmed'),
       'source_a':selected(lambda c:any(e['source_id']=='synthetic-a' for e in c['ai_short']['evidence']))},
       'retry_trace':{'requested_pages':[1,2,2],'visible_ids_before_failure':[c['id'] for c in cards[:2]],'visible_ids_after_failure':[c['id'] for c in cards[:2]],'visible_ids_after_retry':[c['id'] for c in cards[:4]]},
       'episode_observations':{'before':F['episodes']['before'],'after':F['episodes']['after'],'lines_by_episode':F['episodes']['stream_expectations'],'resumed':{**F['episodes']['saved_progress'],'episode_number':2},'other_episode_position_ms':0}}

def selftest():
    o=mock_observations(); report=check(o)
    failures=[]
    def mutate(name,fn):
        trial=copy.deepcopy(o);fn(trial)
        try:check(trial)
        except ContractError:failures.append(name)
        else:raise ContractError('validator missed deliberately corrupted fixture: '+name)
    def case(obs,key):return next(c for c in obs['classifications'] if c['case_id']==key)
    mutate('tutorial falsely admitted',lambda x:case(x,'ai-tutorial').update(admit=True))
    mutate('ordinary short drama admitted',lambda x:case(x,'ordinary').update(admit=True))
    mutate('disabled source admitted',lambda x:case(x,'disabled-source').update(admit=True))
    mutate('missing stable provider ID admitted',lambda x:case(x,'missing-provider-id').update(admit=True))
    mutate('source declaration promoted to confirmed',lambda x:case(x,'comic').update(status='confirmed'))
    mutate('same-title remakes coalesced',lambda x:case(x,'same-title-remake').update(media_id=case(x,'live-a')['media_id']))
    mutate('stable merged identity broken',lambda x:case(x,'live-b').update(media_id='different'))
    mutate('reordered IDs changed',lambda x:x['classifications_reordered'][0].update(case_id='lost'))
    mutate('partial source failure mislabeled empty',lambda x:x['listings']['partial'].update(source_status='empty'))
    mutate('pagination skipped record',lambda x:x['listings']['pages'][1]['items'].pop())
    mutate('duplicate across page boundary',lambda x:x['listings']['pages'][1]['items'].__setitem__(0,x['listings']['pages'][0]['items'][0]))
    mutate('retry skipped failed page',lambda x:x['retry_trace'].update(requested_pages=[1,2,3]))
    mutate('episode insertion rekeys ep2',lambda x:x['episode_observations']['after'][1].update(id='other-episode'))
    mutate('index fallback misassigns line',lambda x:x['episode_observations']['lines_by_episode']['1'].append('synthetic-a'))
    mutate('progress follows wrong episode',lambda x:x['episode_observations']['resumed'].update(episode_number=3))
    return {'result':'PASS fixture selftest only; NO PRODUCT run', 'raw_cases':len(F['raw_maccms']), 'admitted_groups':len(F['expected_identity_groups']), 'deliberate_mutations_rejected':len(failures),'mutation_names':failures}

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__); p.add_argument('mode',choices=['selftest','check','mock']);p.add_argument('observations',nargs='?');n=p.parse_args()
    try:
        if n.mode=='selftest':report=selftest()
        elif n.mode=='mock':report=mock_observations()
        else:
            if not n.observations:p.error('check requires observations.json from an actual isolated product adapter')
            report=check(json.loads(Path(n.observations).read_text(encoding='utf-8')))
        print(json.dumps(report,ensure_ascii=False,indent=2))
    except (ContractError,KeyError,TypeError,ValueError) as exc:
        print('FAIL:',exc,file=sys.stderr);raise SystemExit(1)
