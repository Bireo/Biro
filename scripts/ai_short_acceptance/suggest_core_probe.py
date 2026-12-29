#!/usr/bin/env python3
"""Independent synthetic Rust probe of actual local search suggestion index.
No server/internet, no real catalogue, no cargo build, E: scratch only.
"""
import argparse,hashlib,json,os,pathlib,subprocess,tempfile
ROOT=pathlib.Path(__file__).resolve().parent

def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--project',type=pathlib.Path,required=True);p.add_argument('--out',type=pathlib.Path);a=p.parse_args()
 core=(a.project/'crates/cinema-server/src/search_suggest.rs').resolve(strict=True);scratch=(pathlib.Path(ROOT.resolve().anchor)/'Biro-Verification'/'ai-short-review') if os.name=='nt' else ROOT;scratch.mkdir(exist_ok=True,parents=True)
 env=os.environ.copy();env['TEMP']=env['TMP']=env['TMPDIR']=str(scratch)
 code='#[path='+json.dumps(str(core).replace('\\','/'),ensure_ascii=False)+']\nmod search_suggest;\nuse search_suggest::*;\n'
 code+=r'''
fn entry(id:&str,title:&str,heat:f32)->SuggestEntry{SuggestEntry{id:id.into(),kind:"series".into(),scope:ItemScope::Catalog,title:title.into(),year:Some("2026".into()),sub_category:None,aliases:vec![],trusted_pinyin:vec![],canonical_identity:None,heat,low_quality:false}}
fn index(rows:Vec<SuggestEntry>)->SuggestIndex{let mut x=SuggestIndex::default();for r in rows{assert!(x.upsert(r));}x}
fn search(i:&SuggestIndex,q:&str)->SuggestResult{i.search(q,SearchScope::All,8,0,true).unwrap()}
fn ids(r:&SuggestResult)->Vec<&str>{r.items.iter().map(|e|e.id.as_str()).collect()}
fn main(){
 let mut rows=vec![entry("a","凡人修仙传",2.0),entry("b","凡人修仙传 第二季",9999.0),entry("c","凡人之路",10.0),entry("d","不凡旅途",90.0),entry("e","另一部作品",10000.0),entry("f","凡心",1.0)];
 let mut alias=entry("alias","云图故事",0.1);alias.aliases=vec!["Ｃｌｏｕｄ Atlas".into(),"云图外传".into()];alias.trusted_pinyin=vec!["yun tu".into()];rows.push(alias);
 let mut ai=entry("ai-short:p:6169:31","凡人的实验",10000.);ai.scope=ItemScope::AiShortDrama;rows.push(ai);
 let mut bad=entry("low","凡人修仙传",99999.0);bad.low_quality=true;rows.push(bad);
 let ix=index(rows.clone());let mut rev=rows;rev.reverse();let j=index(rev);
 let qs=[("凡",5),("凡人",3),("凡人修",2),("凡人修仙传",2)];
 for (q,n) in qs{let r=search(&ix,q);assert_eq!(r.total,n);assert_eq!(r,search(&j,q));println!("QUERY\t{q}\t{}\t{}",n,ids(&r).join(","));}
 let r=search(&ix,"凡人修仙传");assert_eq!(ids(&r),vec!["a","b"]);assert_eq!(r.items[0].match_reason,MatchReason::ExactTitle);assert_eq!(r.items[1].match_reason,MatchReason::TitlePrefix);println!("PASS\texact precedes 4999x hotter sequel");
 let r=search(&ix,"cloud-atlas");assert_eq!(r.total,1);assert_eq!(r.items[0].id,"alias");assert_eq!(r.items[0].match_reason,MatchReason::ExactAlias);assert_eq!(r.items[0].matched_text,"Ｃｌｏｕｄ Atlas");
 let r=search(&ix,"云图外");assert_eq!(r.items[0].match_reason,MatchReason::AliasPrefix);println!("PASS\ttrusted alias exact+prefix, case/fullwidth normalization");
 let r=search(&ix,"yuntu");assert_eq!(r.total,1);assert_eq!(r.items[0].match_reason,MatchReason::ExactPinyin);assert_eq!(search(&ix,"fanren").total,0);assert_eq!(search(&ix,"frxxz").total,0);println!("PASS\ttrusted pinyin only; no invented transliteration or acronym");
 assert_eq!(ix.search("凡",SearchScope::AiShortDrama,8,0,true).unwrap().items[0].id,"ai-short:p:6169:31");assert!(!ids(&search(&ix,"凡")).iter().any(|id|id.starts_with("ai-short:")));println!("PASS\tAI scope separate with backing kind series");
 let lo=ix.search("凡人修仙传",SearchScope::All,8,0,false).unwrap();assert_eq!(lo.total,3);assert_eq!(lo.items[0].id,"low");println!("PASS\tlow quality option filters actual row");
 let mut x=SuggestIndex::default();let mut m=entry("verified1","白鸽信号",10.0);m.canonical_identity=Some("fixture:issuer:1".into());let mut n=entry("verified2","白鸽信号",20.0);n.canonical_identity=m.canonical_identity.clone();assert!(x.upsert(m));assert!(x.upsert(n));assert!(x.upsert(entry("remake","白鸽信号",100.0)));assert_eq!(ids(&search(&x,"白鸽信号")),vec!["remake","verified2"]);println!("PASS\tverified identity dedup; different same-title works preserved");
 let all=search(&ix,"凡");let p1=ix.search("凡",SearchScope::All,2,0,true).unwrap();let p2=ix.search("凡",SearchScope::All,2,2,true).unwrap();let p3=ix.search("凡",SearchScope::All,2,4,true).unwrap();let cat=ids(&p1).into_iter().chain(ids(&p2)).chain(ids(&p3)).collect::<Vec<_>>();assert_eq!(cat,ids(&all));assert!(p1.has_more&&p2.has_more&&!p3.has_more);println!("PASS\tdeterministic pagination without duplication or truncation misreport");
 assert_eq!(search(&ix,"").total,0);assert_eq!(search(&ix,"不可能存在的虚构目录标题xyz").total,0);assert_eq!(ix.search("凡",SearchScope::All,0,0,true).unwrap_err(),SuggestError::InvalidLimit);assert_eq!(ix.search("凡",SearchScope::All,8,201,true).unwrap_err(),SuggestError::InvalidOffset);assert_eq!(ix.search(&"凡".repeat(129),SearchScope::All,8,0,true).unwrap_err(),SuggestError::QueryTooLong);assert_eq!(ix.search("凡\u{0000}",SearchScope::All,8,0,true).unwrap_err(),SuggestError::InvalidQuery);println!("PASS\tbounded query/offset/limit; unknown and empty no pseudo-candidates");
 let mut bounded=SuggestIndex::with_capacity(2);assert!(bounded.upsert(entry("1","幽灵旧标题",1.0)));assert!(bounded.upsert(entry("1","实际新标题",2.0)));assert_eq!(search(&bounded,"幽灵").total,0);assert!(bounded.upsert(entry("2","二",0.)));assert!(bounded.upsert(entry("3","三",0.)));assert_eq!(search(&bounded,"实际新标题").total,0);assert!(search(&bounded,"三").truncated);assert!(!bounded.upsert(entry("https://fixture.invalid/nope","伪造URL",0.)));println!("PASS\tupdated ID replaces stale, bounded index eviction/truncation truthful, URL ID rejected");
 assert_ne!(normalize("沙丘2021"),normalize("沙丘1984"));assert_eq!(normalize("第 ２ 季"),"第2季");println!("PASS\trelease years and seasons preserved");
}
'''
 with tempfile.TemporaryDirectory(prefix='suggest-core-rust-',dir=scratch) as td:
  d=pathlib.Path(td);f=d/'probe.rs';f.write_text(code,encoding='utf8');exe=d/('probe.exe' if os.name=='nt' else 'probe')
  build=subprocess.run(['rustc','--edition=2021','-Awarnings','-o',str(exe),str(f)],env=env,cwd=d,capture_output=True,text=True,encoding='utf-8',timeout=90)
  if build.returncode:raise RuntimeError(build.stderr)
  run=subprocess.run([str(exe)],cwd=d,env=env,capture_output=True,text=True,encoding='utf-8',timeout=10,check=True)
 checks=[s.split('\t',1)[1] for s in run.stdout.splitlines() if s.startswith('PASS\t')];qs=[s.split('\t')[1:] for s in run.stdout.splitlines() if s.startswith('QUERY\t')]
 out={'ok':True,'notice':'actual Rust local index; synthetic fixture; NOT live catalog ingestion or HTTP', 'source_sha256':hashlib.sha256(core.read_bytes()).hexdigest(),'queries':qs,'checks':checks}
 if a.out:a.out.write_text(json.dumps(out,ensure_ascii=False,indent=2)+'\n',encoding='utf8')
 print(json.dumps(out,ensure_ascii=False,indent=2));return 0
if __name__=='__main__':raise SystemExit(main())
