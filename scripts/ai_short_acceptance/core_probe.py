#!/usr/bin/env python3
"""Compile an independent small probe of the *actual* dependency-free AI taxonomy core.
Synthetic raw MacCMS examples are mapped explicitly in this harness to Candidate (this
is not a test of the network parser/episode resolver). No user library or external URL.
Rust temporary file/executable and output on E:; no cargo target or project edits.
"""
import argparse, hashlib, json, os, pathlib, subprocess, tempfile
from acceptance import F, inspect_classifications
ROOT=pathlib.Path(__file__).resolve().parent

def rust_string(s):return json.dumps(str(s),ensure_ascii=False)
def rs(s):return 'String::from('+rust_string(s)+')'
def candidate(row,src):
 v=row['vod'];proof=row['trusted_adapter_evidence'];pr=proof['first_party_confirmation'];au=proof['verified_authority']
 mapping=src.get('ai_category_map',{}).get(str(v['type_id'])); raw=v['type_name'];
 if not raw and mapping:raw={'unknown':'AI短剧','comic':'AI漫剧','animation':'AI动画短剧','live_action':'AI真人短剧'}[mapping]
 tags=[x.strip() for x in v['vod_class'].split(',') if x.strip()]
 authority='None' if au is None else 'Some(VerifiedAuthority{namespace:'+rs(au['namespace'])+',series_id:'+rs(au['id'])+'})'
 allowed=src['enabled']
 category={'unknown':'Unknown','comic':'Comic','animation':'Animation','live_action':'LiveAction'}[pr.get('subtype','unknown') if pr else 'unknown']
 # Only the explicitly synthetic allowlisted creator assertion becomes verified.
 verified=bool(pr and pr['verified'] and src.get('creator_confirmation_allowlisted'))
 return ('('+rust_string(row['case_id'])+',Candidate{provider:ProviderKey{source_id:'+rs(src['id'])+',provider_series_id:'+rs(v['vod_id'] or '')+'},authorized:'+str(allowed).lower()+',authority:'+authority+',title:'+rs(v['vod_name'])+',raw_category:'+rs(raw)+',structured_tags:vec!['+','.join(rs(x) for x in tags)+'],narrative:Narrative::'+('ShortDrama' if verified else 'Unknown')+',production:Production::'+('VerifiedCreatorGenerated' if verified else 'Unknown')+',style:Category::'+category+',year:Some('+v['vod_year']+'),heat:100})')

def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--project',type=pathlib.Path,required=True);p.add_argument('--out',type=pathlib.Path);a=p.parse_args()
 core=(a.project/'crates/cinema-server/src/ai_short_core.rs').resolve(strict=True)
 scratch=(pathlib.Path(ROOT.resolve().anchor)/'Biro-Verification'/'ai-short-review') if os.name=='nt' else ROOT;scratch.mkdir(exist_ok=True,parents=True)
 env=os.environ.copy();env['TEMP']=env['TMP']=env['TMPDIR']=str(scratch)
 srcs={x['id']:x for x in F['sources']}; data='vec!['+','.join(candidate(r,srcs[r['source_id']]) for r in F['raw_maccms'])+']'
 code='#[path='+rust_string(str(core).replace('\\','/'))+']\nmod ai_short_core;\nuse ai_short_core::*;\n'
 code+='fn fixtures()->Vec<(&\'static str,Candidate)>{'+data+'}\n'
 code+=r'''
fn emit(stage:&str, rows:Vec<(&str,Candidate)>){
 let candidates:Vec<_>=rows.iter().map(|(_,c)|c.clone()).collect();let groups=group_candidates(candidates);
 for (name,x) in &rows {
  match classify(x){
   Decision::Include(c)=>{let id=groups.iter().find(|g|g.providers.contains(&x.provider)).expect("classified fixture not grouped").id.as_str();println!("CLASS\t{stage}\t{name}\ttrue\t{}\t{}\t{id}",c.category.as_str(),c.status.as_str());},
   _=>println!("CLASS\t{stage}\t{name}\tfalse\t\t\t")
  }
 }
 for n in 1..=4{
   let p=page_groups(&groups,&Filters{page:n,page_size:2,..Default::default()});
   println!("PAGE\t{stage}\t{}\t{}\t{}\t{}",p.page,p.total,p.has_more,p.items.iter().map(|g|g.id.as_str()).collect::<Vec<_>>().join(","));
 }
 for category in [Category::Unknown,Category::LiveAction,Category::Comic,Category::Animation]{
   let p=page_groups(&groups,&Filters{category:Some(category),..Default::default()});
   println!("CAT\t{stage}\t{}\t{}\t{}",category.as_str(),p.total,p.items.iter().map(|g|g.classification.category.as_str()).collect::<Vec<_>>().join(","));
 }
 for (name,params) in [("confirmed",Filters{status:Some(Status::Confirmed),..Default::default()}),("source_a",Filters{source:Some("synthetic-a".into()),..Default::default()}),("empty",Filters{query:"不存在的合成标题".into(),..Default::default()})]{
    let p=page_groups(&groups,&params);println!("FILTER\t{stage}\t{name}\t{}",p.total);
 }
}
fn main(){let original=fixtures();emit("initial",original.clone());let mut rev=original;rev.reverse();emit("reversed",rev);
 for (a,b,c) in [(0,0,0),(4,0,0),(4,2,1),(4,4,0),(4,4,7)]{println!("STATUS\t{a},{b},{c}\t{}",source_status(a,b,c).as_str());}}
'''
 with tempfile.TemporaryDirectory(prefix='core-rust-',dir=scratch) as d:
  d=pathlib.Path(d);f=d/'probe.rs'; f.write_text(code,encoding='utf-8');exe=d/('probe.exe' if os.name=='nt' else 'probe')
  run=subprocess.run(['rustc','--edition=2021','-Awarnings','-o',str(exe),str(f)],env=env,cwd=d,capture_output=True,text=True,encoding='utf-8',timeout=90)
  if run.returncode:raise RuntimeError(run.stderr)
  run=subprocess.run([str(exe)],cwd=d,env=env,capture_output=True,text=True,encoding='utf-8',timeout=10,check=True)
 result={'source_sha256':hashlib.sha256(core.read_bytes()).hexdigest(),'notice':'actual Rust ai_short_core; synthetic adapter maps raw fixtures; NOT server/episode/actual provider integration','classification':{'initial':[],'reversed':[]},'pages':{'initial':[],'reversed':[]},'categories':{'initial':{},'reversed':{}},'filters':{'initial':{},'reversed':{}},'source_status':{}}
 for l in run.stdout.splitlines():
  k,*p=l.split('\t')
  if k=='STATUS':result['source_status'][p[0]]=p[1];continue
  stage,*r=p
  if k=='CLASS':name,yes,cat,status,mid=r;result['classification'][stage].append({'case_id':name,'admit':yes=='true','category':cat or None,'status':status or None,'media_id':mid or None})
  elif k=='PAGE':n,total,more,ids=r;result['pages'][stage].append({'page':int(n),'total':int(total),'has_more':more=='true','ids':ids.split(',') if ids else []})
  elif k=='CAT':cat,total,vals=r;result['categories'][stage][cat]={'total':int(total),'categories':vals.split(',') if vals else []}
  elif k=='FILTER':name,total=r;result['filters'][stage][name]=int(total)
 g=inspect_classifications(result['classification']['initial'],stage='actual core');rev=inspect_classifications(result['classification']['reversed'],stage='actual reversed core');assert g==rev,'unstable identity after source reversal'
 pages=result['pages']['initial']; ids=[id for p in pages for id in p['ids']];assert len(ids)==len(set(ids))==len(set(g.values()))==7 and set(ids)==set(g.values())
 assert pages==result['pages']['reversed'];assert [p['has_more'] for p in pages]==[True,True,True,False];assert all(p['total']==7 for p in pages)
 expected={'unknown':3,'live_action':2,'comic':1,'animation':1}
 for k,count in expected.items():assert result['categories']['initial'][k]=={'total':count,'categories':[k]*count},(k,result['categories'])
 assert result['filters']['initial']=={'confirmed':1,'source_a':4,'empty':0},result['filters']
 assert list(result['source_status'].values())==['unavailable','unavailable','partial','empty','ready']
 result['ok']=True;result['checks']=['23 positive/negative fixture classification cases','7 grouped works; same-title unverified IDs distinct','identical IDs and 4 page order after source reversal','all four subtypes and source/status filters','source health states distinguished']
 if a.out:a.out.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
 print(json.dumps({k:v for k,v in result.items() if k in ('ok','notice','source_sha256','checks')},ensure_ascii=False,indent=2));return 0
if __name__=='__main__':raise SystemExit(main())
