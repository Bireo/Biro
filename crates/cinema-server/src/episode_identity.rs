//! Strict episode alignment for AI short-drama catalog cards.
//! Existing global VOD title/index fallback is deliberately not used.
use std::collections::BTreeMap;
use sha2::{Digest,Sha256};
use crate::ai_short_core::{CardGroup,ProviderKey};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EpisodeNumber { pub season:u32,pub episode:u32 }
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineRef { pub provider:ProviderKey,pub line_id:String }
#[derive(Clone, Debug)]
pub struct EpisodeInput {
    pub line:LineRef,
    pub label:String,
    /// Adapter verified explicit season/episode, or None to parse only anchored standard labels.
    pub verified:Option<EpisodeNumber>,
    /// Stable provider episode identifier if exposed; otherwise a unique exact label per line.
    pub provider_episode_id:Option<String>,
    /// Opaque link to an already validated stream. Not a URL and never synthesized.
    pub stream_ref:String,
}
#[derive(Clone, Debug)]
pub struct EpisodeGroup { pub id:String,pub label:String,pub number:Option<EpisodeNumber>,pub streams:Vec<EpisodeInput> }

fn digits(s:&str)->Option<u32>{
    if s.is_empty()||s.len()>5||!s.bytes().all(|b|b.is_ascii_digit()){return None;}
    s.parse().ok().filter(|n|*n>0&&*n<=10000)
}
fn normalize_label(s:&str)->String{
    s.trim().chars().filter(|c|!c.is_whitespace()).map(|c|match c{'\u{ff01}'..='\u{ff5e}'=>char::from_u32(c as u32-0xfee0).unwrap_or(c),_=>c}).flat_map(char::to_lowercase).collect()
}
pub fn anchored_episode(label:&str)->Option<EpisodeNumber>{
    let s=normalize_label(label);
    let pair=|season,episode|Some(EpisodeNumber{season,episode});
    if let Some((a,b))=s.strip_prefix('s').and_then(|v|v.split_once('e')){return pair(digits(a)?,digits(b)?);}
    if let Some((a,b))=s.strip_prefix("第").and_then(|v|v.split_once("季第")){
        return pair(digits(a)?,digits(b.strip_suffix('集')?)?);
    }
    if let Some(v)=s.strip_prefix('第').and_then(|v|v.strip_suffix('集')){return pair(1,digits(v)?);}
    if let Some(v)=s.strip_prefix("ep").or_else(||s.strip_prefix('e')){return pair(1,digits(v)?);}
    pair(1,digits(&s)?)
}
fn valid(s:&str)->bool{!s.trim().is_empty()&&s.len()<=256&&!s.chars().any(char::is_control)}
fn hex(s:&str)->String{s.as_bytes().iter().map(|b|format!("{b:02x}")).collect()}
fn canonical_id(series:&CardGroup,n:&EpisodeNumber)->String{format!("{}:ep:s{}e{}",series.id,n.season,n.episode)}
fn scoped_id(series:&CardGroup,input:&EpisodeInput,id:&str)->String{
    // Episode IDs must stay bounded for persistence/UI; SHA-256 hashes a length-delimited identity,
    // not a source URL, sequence, title, or truncated key.
    let mut h=Sha256::new();
    for part in [&series.id[..],&input.line.provider.source_id[..],&input.line.provider.provider_series_id[..],&input.line.line_id[..],id] {
        h.update((part.len() as u64).to_be_bytes());h.update(part.as_bytes());
    }
    format!("ai-short:ep:p:{:x}",h.finalize())
}

/// All canonical episodes match by their explicit (season,episode) key.
/// Unknown/special labels are source and line scoped. Duplicate ambiguous labels within a line are dropped.
/// Never substitute the Nth entry on another line; unavailable episode streams remain genuinely unavailable.
pub fn group_episodes(series:&CardGroup,inputs:Vec<EpisodeInput>)->Vec<EpisodeGroup>{
    let mut exact:BTreeMap<(LineRef,String),Option<(String,EpisodeInput,Option<EpisodeNumber>)>>=BTreeMap::new();
    for input in inputs{
        if !series.providers.contains(&input.line.provider)||!valid(&input.line.line_id)||!valid(&input.stream_ref)||!valid(&input.label){continue;}
        let number=input.verified.clone().filter(|n|n.season>0&&n.episode>0&&n.season<=10000&&n.episode<=10000).or_else(||anchored_episode(&input.label));
        let local_id=input.provider_episode_id.as_deref().filter(|x|valid(x)).unwrap_or(input.label.trim());
        let key=if let Some(n)=&number{format!("n{}:{}",n.season,n.episode)}else{format!("p{}",hex(local_id))};
        let global_id=if let Some(n)=&number{canonical_id(series,n)}else{scoped_id(series,&input,local_id)};
        // Repeated exact same stream is a dedup; competing streams within the same ambiguous line
        // are not guessed. Separate, verified line IDs may still offer the same canonical episode.
        let map_key=(input.line.clone(),key);
        match exact.get(&map_key){
            None=>{exact.insert(map_key,Some((global_id,input,number)));},
            Some(Some((_,existing,_))) if existing.stream_ref==input.stream_ref=>{},
            _=>{exact.insert(map_key,None);},
        }
    }
    let mut rows:BTreeMap<String,EpisodeGroup>=BTreeMap::new();
    for (id,input,number) in exact.into_values().flatten(){
        let row=rows.entry(id.clone()).or_insert_with(||EpisodeGroup{id,label:match &number{Some(n) if n.season>1=>format!("第{}季 第{}集",n.season,n.episode),Some(n)=>format!("第{}集",n.episode),None=>input.label.clone()},number,streams:Vec::new()});
        row.streams.push(input);
    }
    let mut groups=rows.into_values().collect::<Vec<_>>();
    groups.sort_by(|a,b|match (&a.number,&b.number){(Some(a),Some(b))=>a.cmp(b),(Some(_),None)=>std::cmp::Ordering::Less,(None,Some(_))=>std::cmp::Ordering::Greater,(None,None)=>a.id.cmp(&b.id)});
    groups
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::ai_short_core::*;
    fn provider(name:&str)->ProviderKey{ProviderKey{source_id:name.into(),provider_series_id:"fixture".into()}}
    fn group()->CardGroup{
        let c=|source:&str|Candidate{provider:provider(source),authorized:true,authority:Some(VerifiedAuthority{namespace:"fixture".into(),series_id:"original1".into()}),title:"合成样片".into(),raw_category:"AI漫剧".into(),structured_tags:vec![],narrative:Narrative::Unknown,production:Production::Unknown,style:Category::Unknown,year:Some(2026),heat:1};
        group_candidates(vec![c("a"),c("b")]).remove(0)
    }
    fn ep(source:&str,label:&str,stream:&str)->EpisodeInput{EpisodeInput{line:LineRef{provider:provider(source),line_id:"fixture-line".into()},label:label.into(),verified:None,provider_episode_id:None,stream_ref:stream.into()}}
    #[test]fn strict_anchored_labels(){
        assert_eq!(anchored_episode("S02E003"),Some(EpisodeNumber{season:2,episode:3}));
        assert_eq!(anchored_episode("第２季第３集"),Some(EpisodeNumber{season:2,episode:3}));
        assert_eq!(anchored_episode("第02集"),Some(EpisodeNumber{season:1,episode:2}));
        for name in ["预告01","01-02","EP01-extra","第1集完整版","特别篇","S0E2","00000"]{assert_eq!(anchored_episode(name),None);}
    }
    #[test]fn missing_first_episode_does_not_shift_index(){
        let g=group();
        let rows=group_episodes(&g,vec![ep("a","02","a2"),ep("a","03","a3"),ep("b","01","b1"),ep("b","EP03","b3"),ep("b","EP02","b2")]);
        assert_eq!(rows.len(),3);
        assert_eq!(rows[0].streams.iter().map(|e|e.stream_ref.as_str()).collect::<Vec<_>>(),vec!["b1"]);
        assert_eq!(rows[1].streams.iter().map(|e|e.stream_ref.as_str()).collect::<Vec<_>>(),vec!["a2","b2"]);
        assert_eq!(rows[2].streams.iter().map(|e|e.stream_ref.as_str()).collect::<Vec<_>>(),vec!["a3","b3"]);
    }
    #[test]fn ambiguity_and_specials_never_guess(){
        let g=group();
        let rows=group_episodes(&g,vec![ep("a","特别篇","a"),ep("b","特别篇","b"),ep("a","01","a1"),ep("a","EP01","a1_other"),ep("b","01","b1"),ep("foreign","01","wrong")]);
        assert_eq!(rows.len(),3);
        assert_eq!(rows[0].streams.len(),1);assert_eq!(rows[0].streams[0].stream_ref,"b1");
        assert_ne!(rows[1].id,rows[2].id);
        assert!(rows.iter().all(|r|r.streams.iter().all(|s|s.stream_ref!="wrong"&&s.stream_ref!="a1")));
    }
    #[test]fn source_reorder_changes_no_episode_id(){
        let g=group();let xs=vec![ep("a","03","a3"),ep("b","01","b1"),ep("a","02","a2")];
        let ids=|v|group_episodes(&g,v).into_iter().map(|r|r.id).collect::<Vec<_>>();
        assert_eq!(ids(xs.clone()),ids(xs.into_iter().rev().collect()));
    }
}
