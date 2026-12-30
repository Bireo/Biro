//! Isolated, source-evidence-only AI short-drama admission, identity and paging.
//! No I/O, storage, URLs, external source registration or media acquisition.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category { Unknown, LiveAction, Comic, Animation }
impl Category { pub fn as_str(self)->&'static str { match self { Self::Unknown=>"unknown",Self::LiveAction=>"live_action",Self::Comic=>"comic",Self::Animation=>"animation" } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status { SourceDeclared, Confirmed }
impl Status { pub fn as_str(self)->&'static str { match self { Self::SourceDeclared=>"source_declared",Self::Confirmed=>"confirmed" } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence { Moderate, Strong }
impl Confidence { pub fn as_str(self)->&'static str { match self { Self::Moderate=>"moderate",Self::Strong=>"strong" } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Production {
    Unknown,
    // These variants may only be populated by trusted adapter-specific structured fields.
    SourceDeclaresGenerated,
    VerifiedCreatorGenerated,
    UserVerifiedGenerated,
    ExplicitlyNotGenerated,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Narrative { Unknown, ShortDrama, Other }
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VerifiedAuthority { pub namespace: String, pub series_id: String }
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProviderKey { pub source_id: String, pub provider_series_id: String }
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Evidence { pub kind: &'static str, pub source_id: String, pub label: &'static str }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classification { pub status: Status, pub category: Category, pub confidence: Confidence, pub evidence: Vec<Evidence> }

#[derive(Clone, Debug)]
pub struct Candidate {
    pub provider: ProviderKey,
    pub authorized: bool, // enabled AND lawful/configured source AND declared AI taxonomy/adapter capability
    pub authority: Option<VerifiedAuthority>, // populated only by vetted adapter, never raw arbitrary input
    pub title: String,
    pub raw_category: String, // exact source type_name/category, not title/description
    pub structured_tags: Vec<String>, // exact source metadata tags, not tokenized title/description
    pub narrative: Narrative, // source-adapter explicit structure
    pub production: Production, // source-adapter explicit provenance
    pub style: Category, // source-adapter structured style, not visual inference
    pub year: Option<u16>,
    pub heat: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectReason { UnauthorizedSource, MissingIdentity, UnsafeContent, NonNarrative, NonAi, ConflictingMetadata, InsufficientEvidence }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision { Include(Classification), Exclude(RejectReason), Uncertain(RejectReason) }

fn normalize(s:&str)->String {
    s.trim().chars().map(|c| match c {
        '\u{3000}'=>' ',
        '\u{ff01}'..='\u{ff5e}'=>char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _=>c,
    }).flat_map(char::to_lowercase).collect()
}
// A committed source lookup must be a real title match, not a category/tag-only coincidence.
pub fn title_matches_query(title:&str,q:&str)->bool{let q=normalize(q);!q.is_empty()&&normalize(title).contains(&q)}
fn exact(s:&str)->String { normalize(s).chars().filter(|c| !c.is_whitespace() && *c!='-' && *c!='_').collect() }
fn supported_id(s:&str)->bool {
    !s.is_empty() && s.len()<=128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b':'|b'.'))
}
fn stable_pair(a:&str,b:&str)->bool { supported_id(a)&&supported_id(b)&&a.len().saturating_add(b.len())<=104 }

pub fn explicit_ai_drama(s:&str)->Option<Category> {
    let k=exact(s);
    match k.as_str() {
        "ai短剧"|"ai微短剧"|"ai生成短剧"|"ai生成微短剧"|"ai原创短剧"|"人工智能生成短剧"|"生成式ai短剧"|"aigc短剧"|"ai短剧专区"|"ai微短剧专区"|"aigeneratedshortdrama"|"aishortdrama"|"aigeneratedmicrodrama"=>Some(Category::Unknown),
        "ai真人短剧"|"ai真人剧"|"ai真人"|"ai真人微短剧"|"ai生成真人短剧"|"ai仿真短剧"|"ai写实短剧"|"ai影视短剧"|"ai实拍短剧"|"ai古装短剧"|"ai都市短剧"|"ai科幻短剧"|"ai悬疑短剧"|"ai短剧真人"|"aigc真人短剧"|"aigc真人剧"|"aigc真人微短剧"|"aigeneratedliveactionshortdrama"|"ailiveactiondrama"|"aishortliveaction"=>Some(Category::LiveAction),
        "ai漫剧"|"ai漫画短剧"|"ai漫画剧"|"ai生成漫剧"|"aigc漫剧"|"ai漫剧专区"|"ai动态漫"|"ai动态漫画"|"ai沙雕漫"|"ai二次元漫剧"|"ai玄幻漫剧"|"ai爽剧漫剧"|"aigeneratedcomicdrama"|"aicomicdrama"=>Some(Category::Comic),
        "ai动画短剧"|"ai动画剧"|"ai动画"|"ai动画片"|"ai动漫短剧"|"ai动画微短剧"|"ai生成动画短剧"|"ai三维短剧"|"ai3d短剧"|"ai3d动画短剧"|"ai2d动画短剧"|"ai国漫短剧"|"ai卡通短剧"|"aigc动画短剧"|"aigc动画剧"|"aigc动画"|"aianimatedshortdrama"|"aigeneratedanimatedshortdrama"=>Some(Category::Animation),
        _=>None,
    }
}
pub fn explicit_short_drama(s:&str)->bool { matches!(exact(s).as_str(),"短剧"|"微短剧"|"网络微短剧"|"竖屏短剧"|"短篇剧集"|"爽文短剧"|"女频恋爱"|"反转爽剧"|"漫剧"|"漫画短剧"|"shortdrama"|"microdrama") }
pub fn explicitly_generated(s:&str)->bool { matches!(exact(s).as_str(),"ai生成"|"ai制作"|"ai原创"|"aigc"|"aigc制作"|"人工智能生成"|"生成式ai"|"文生视频"|"ai视频"|"aigenerated"|"aiproduced"|"fullyaigenerated") }
fn ordinary_tag(s:&str)->bool { matches!(exact(s).as_str(),"真人短剧"|"普通短剧"|"传统短剧"|"非ai"|"非ai生成"|"真人实拍"|"notai"|"nonaigenerated") }
fn other_kind(s:&str)->bool { matches!(exact(s).as_str(),"教程"|"教学"|"网课"|"软件教程"|"短剧教程"|"ai短剧教程"|"ai漫剧教程"|"影视解说"|"短剧解说"|"幕后花絮"|"预告片"|"综艺"|"纪录片"|"体育"|"tutorial"|"howto"|"review"|"trailer"|"behindthescenes") }
// Preserve every mainstream deny term other than the intentionally separate short-drama carveout.
// Keep normal short-drama genre tags ("爽文", "女频", "反转") admissible while blocking adult/tutorial/commentary noise.
fn unsafe_text(s:&str)->bool {
    let n=normalize(s);
    const DENY:&[&str]=&["伦理","福利","成人","里番","写真","三级","情色","午夜","美女","热舞","有声","解说","预告","花絮","体育","足球","篮球","赛事","电影解说","影视解说","porn","adult video","nsfw","xxx","18+"];
    DENY.iter().any(|word| n.contains(word))
}
/// Refines `Category::Unknown` into a concrete AI short-drama sub-style ONLY AFTER a candidate
/// has already been admitted as an AI short drama. Never used to relax admission criteria.
pub fn infer_admitted_style(title:&str,tags:&[String],extra_text:&str)->Category {
    let mut anim_score:i32=0;
    let mut comic_score:i32=0;
    let mut live_score:i32=0;
    for tag in tags {
        if let Some(explicit) = explicit_ai_drama(tag) {
            match explicit {
                Category::Animation => anim_score += 8,
                Category::Comic => comic_score += 8,
                Category::LiveAction => live_score += 8,
                Category::Unknown => {}
            }
        }
        let k=exact(tag);
        if matches!(k.as_str(),"动画"|"动画片"|"动画剧"|"3d"|"3d动画"|"三维"|"三维动画"|"cg"|"卡通"|"国漫"|"番剧"|"二次元动画"|"神话"|"animation"|"animated"|"anime"|"cartoon"|"cgi") {
            anim_score+=4;
        }
        if matches!(k.as_str(),"漫剧"|"漫画"|"动态漫"|"动态漫画"|"条漫"|"沙雕漫"|"comic"|"manga") {
            comic_score+=4;
        }
        if matches!(k.as_str(),"真人"|"真人剧"|"写实"|"实拍"|"仿真"|"古装"|"都市"|"现代"|"现代都市"|"甜宠"|"霸总"|"年代"|"民国"|"言情"|"现代言情"|"职场"|"家庭"|"战神"|"赘婿"|"重生"|"逆袭"|"悬疑"|"脑洞悬疑"|"科幻"|"仙侠"|"古装仙侠"|"宫斗"|"女频"|"女频恋爱"|"爽文"|"反转"|"反转爽剧"|"剧情"|"爱情"|"喜剧"|"动作"|"惊悚"|"drama"|"liveaction"|"scifi"|"thriller"|"romance"|"action"|"comedy"|"horror"|"mystery") {
            live_score+=3;
        }
    }
    let hay=normalize(&format!("{title} {extra_text}"));
    for kw in ["ai动画","动画短剧","动画片","3d动画","三维动画","cg动画","文生视频ai系列动画","文生视频动画","卡通动画","国漫动画"] {
        if hay.contains(kw) { anim_score+=4; }
    }
    for kw in ["动态漫","动态漫画","沙雕漫","漫剧","条漫"] {
        if hay.contains(kw) { comic_score+=4; }
    }
    for kw in ["ai真人","真人剧","真人短剧","写实短剧","仿真短剧","实拍感","数字人演员","古装短剧","都市短剧","悬疑短剧","霸总","甜宠"] {
        if hay.contains(kw) { live_score+=4; }
    }
    if anim_score==0 && comic_score==0 && live_score==0 {
        return Category::Unknown;
    }
    if anim_score>=comic_score && anim_score>=live_score { Category::Animation }
    else if comic_score>=live_score { Category::Comic }
    else { Category::LiveAction }
}
fn non_narrative_title(s:&str)->bool {
    let n=exact(s);
    ["ai短剧制作教程","ai漫剧制作教程","ai短剧教程","ai漫剧教程","ai短剧教学","ai短剧培训","ai短剧工具推荐","如何制作ai短剧","如何制作ai漫剧","aishortdramatutorial","howtomakeaishortdrama","aicomicdramatutorial"].iter().any(|w|n.contains(w))
}
fn merge_style(a: Category,b: Category)->Option<Category>{
    if a==Category::Unknown { Some(b) } else if b==Category::Unknown || a==b { Some(a) } else { None }
}

pub fn classify(c:&Candidate)->Decision{
    use RejectReason::*;
    if !c.authorized { return Decision::Exclude(UnauthorizedSource); }
    if !stable_pair(&c.provider.source_id,&c.provider.provider_series_id)||c.title.trim().is_empty() { return Decision::Exclude(MissingIdentity); }
    let fields=std::iter::once(c.raw_category.as_str()).chain(c.structured_tags.iter().map(String::as_str)).collect::<Vec<_>>();
    if unsafe_text(&c.title)||fields.iter().any(|s|unsafe_text(s)) { return Decision::Exclude(UnsafeContent); }
    if c.narrative==Narrative::Other || fields.iter().any(|s|other_kind(s)) || non_narrative_title(&c.title) { return Decision::Exclude(NonNarrative); }
    if c.production==Production::ExplicitlyNotGenerated || fields.iter().any(|s|ordinary_tag(s)) { return Decision::Exclude(NonAi); }

    let mut evidence=Vec::new();
    let mut style=c.style;
    let mut merged_taxonomy=false;
    let mut short=c.narrative==Narrative::ShortDrama;
    let mut generated=false;
    let mut add=|kind,label| evidence.push(Evidence {kind,source_id:c.provider.source_id.clone(),label});
    for (i,field) in fields.iter().enumerate() {
        if let Some(found)=explicit_ai_drama(field) {
            let Some(s)=merge_style(style,found) else { return Decision::Uncertain(ConflictingMetadata); };
            style=s; short=true; generated=true;
            if !merged_taxonomy {
                add(if i==0 {"source_category"} else {"source_tag"},"片源明确标注 AI 短剧");
            }
            merged_taxonomy=true;
        } else {
            if explicit_short_drama(field) { short=true; }
            if explicitly_generated(field) { generated=true; }
        }
    }
    if c.narrative==Narrative::ShortDrama || fields.iter().any(|s|explicit_short_drama(s)) {
        add("structured_short_drama","结构化短剧类型");
    }
    if fields.iter().any(|s|explicitly_generated(s)) {
        add("structured_ai_tag","结构化 AI 制作标签");
    }
    let status=match c.production {
        Production::VerifiedCreatorGenerated=>{generated=true;add("verified_creator","已验证创作者制作声明");Status::Confirmed},
        Production::UserVerifiedGenerated=>{generated=true;add("user_verified","用户明确确认 AI 制作");Status::Confirmed},
        Production::SourceDeclaresGenerated=>{generated=true;add("source_production","片源结构化 AI 制作声明");Status::SourceDeclared},
        _=>Status::SourceDeclared,
    };
    if !short || !generated { return Decision::Uncertain(InsufficientEvidence); }
    if style==Category::Unknown {
        style=infer_admitted_style(&c.title,&c.structured_tags,"");
    }
    evidence.sort(); evidence.dedup();
    let confidence=if status==Status::Confirmed || evidence.len()>=2 { Confidence::Strong } else { Confidence::Moderate };
    Decision::Include(Classification{status,category:style,confidence,evidence})
}

#[derive(Clone, Debug)]
pub struct CardGroup {
    pub id: String, // stable namespaced source/provider ID, never normalized title
    pub representative: Candidate,
    pub providers: Vec<ProviderKey>,
    pub classification: Classification,
}
impl CardGroup {
    pub fn source_count(&self)->usize { self.providers.iter().map(|k|k.source_id.as_str()).collect::<BTreeSet<_>>().len() }
}
fn hex(s:&str)->String { s.as_bytes().iter().map(|b|format!("{:02x}",b)).collect() }
fn provider_id(k:&ProviderKey)->String { format!("ai-short:p:{}:{}",hex(&k.source_id),hex(&k.provider_series_id)) }
fn authority_id(k:&VerifiedAuthority)->String { format!("ai-short:a:{}:{}",hex(&k.namespace),hex(&k.series_id)) }
fn compatible(a:&CardGroup,b:&CardGroup)->bool {
    let years=match (a.representative.year,b.representative.year) { (Some(a),Some(b))=>a==b,_=>true };
    years && merge_style(a.classification.category,b.classification.category).is_some()
}
fn combine(mut dst:CardGroup, src:CardGroup)->CardGroup {
    dst.classification.category=merge_style(dst.classification.category,src.classification.category).expect("checked compatibility");
    dst.classification.status=dst.classification.status.max(src.classification.status);
    dst.classification.confidence=dst.classification.confidence.max(src.classification.confidence);
    dst.classification.evidence.extend(src.classification.evidence);
    dst.classification.evidence.sort(); dst.classification.evidence.dedup();
    dst.providers.extend(src.providers);dst.providers.sort();dst.providers.dedup();
    // Deterministic representative choice. Preserve known year even if the chosen row lacks it.
    let year=dst.representative.year.or(src.representative.year);
    let left=(dst.representative.heat,&dst.representative.title,&dst.representative.provider);
    let right=(src.representative.heat,&src.representative.title,&src.representative.provider);
    if right>left { dst.representative=src.representative; }
    dst.representative.year=year;
    dst
}

/// Exact provider dedup first. Cross-source merge only from explicitly verified, compatible identity.
/// Provider contradictory updates are excluded for the entire current snapshot, not resolved by arrival order.
pub fn group_candidates(candidates:Vec<Candidate>)->Vec<CardGroup>{
    let mut provider_map:BTreeMap<ProviderKey,Option<CardGroup>>=BTreeMap::new();
    for c in candidates {
        let k=c.provider.clone();
        let Decision::Include(classification)=classify(&c) else {
            // If the same provider ID produces contradictory/unclassified metadata, do not let a previous positive win.
            if c.authorized && stable_pair(&k.source_id,&k.provider_series_id) { provider_map.insert(k,None); }
            continue;
        };
        let mut row=CardGroup{id:provider_id(&k),representative:c,providers:vec![k.clone()],classification};
        match provider_map.remove(&k) {
            None=>{provider_map.insert(k,Some(row));},
            Some(None)=>{provider_map.insert(k,None);},
            Some(Some(old))=>{
                if !compatible(&old,&row) {
                    provider_map.insert(k,None);
                } else {
                    let authority=if old.representative.authority==row.representative.authority { row.representative.authority.clone() } else { None };
                    row=combine(old,row);row.representative.authority=authority;
                    provider_map.insert(k,Some(row));
                }
            }
        }
    }
    let mut groups=Vec::new();
    let mut authority_map:BTreeMap<VerifiedAuthority,Vec<CardGroup>>=BTreeMap::new();
    for row in provider_map.into_values().flatten(){
        if let Some(k)=row.representative.authority.clone().filter(|k|stable_pair(&k.namespace,&k.series_id)) {
            authority_map.entry(k).or_default().push(row);
        }else{groups.push(row);}
    }
    for (key,mut rows) in authority_map{
        let conflict=rows.iter().enumerate().any(|(i,a)|rows[i+1..].iter().any(|b|!compatible(a,b)));
        if conflict { groups.extend(rows);continue; }
        let mut combined=rows.remove(0);
        for next in rows { combined=combine(combined,next); }
        combined.id=authority_id(&key);
        groups.push(combined);
    }
    groups.sort_by(|a,b|a.id.cmp(&b.id)); groups
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort { Hot, Newest, Title }
#[derive(Clone, Debug)]
pub struct Filters { pub category:Option<Category>,pub status:Option<Status>,pub source:Option<String>,pub query:String,pub sort:Sort,pub page:u32,pub page_size:u32 }
impl Default for Filters {
    fn default()->Self{Self{category:None,status:None,source:None,query:String::new(),sort:Sort::Hot,page:1,page_size:24}}
}
#[derive(Clone, Debug)]
pub struct Page {pub items:Vec<CardGroup>,pub total:usize,pub page:u32,pub page_size:u32,pub has_more:bool,pub classified_count:usize}
/// Page a single immutable deduped snapshot. Filtering does not alter group IDs or source evidence.
pub fn select_groups(groups:&[CardGroup],f:&Filters)->Vec<CardGroup>{
    let q=normalize(&f.query.chars().take(120).collect::<String>());
    let mut rows:Vec<_>=groups.iter().filter(|row|{
        f.category.is_none_or(|cat|row.classification.category==cat)
        && f.status.is_none_or(|s|row.classification.status==s)
        && f.source.as_ref().is_none_or(|src|row.providers.iter().any(|p|&p.source_id==src))
        &&(q.is_empty()||normalize(&row.representative.title).contains(&q)||normalize(&row.representative.raw_category).contains(&q)
            ||row.representative.structured_tags.iter().any(|tag|normalize(tag).contains(&q)))
    }).collect();
    rows.sort_by(|a,b|{
        let first=match f.sort{
            Sort::Hot=>b.representative.heat.cmp(&a.representative.heat),
            Sort::Newest=>b.representative.year.cmp(&a.representative.year),
            Sort::Title=>normalize(&a.representative.title).cmp(&normalize(&b.representative.title)),
        };
        first.then_with(||a.id.cmp(&b.id))
    });
    // Stable diversity only for equal primary heat scores. Public list APIs often omit heat
    // altogether, so source-ID tie sorting otherwise fills the first several pages with one source.
    // Do not reorder across a proven distinct heat score, duplicate records, or change a snapshot.
    if f.sort == Sort::Hot {
        let mut mixed=Vec::with_capacity(rows.len());
        for bucket in rows.chunk_by(|a,b|a.representative.heat==b.representative.heat) {
            let mut by_source=BTreeMap::<&str,VecDeque<&CardGroup>>::new();
            for row in bucket {
                by_source.entry(row.representative.provider.source_id.as_str()).or_default().push_back(*row);
            }
            loop {
                let mut added=false;
                for queue in by_source.values_mut(){if let Some(r)=queue.pop_front(){mixed.push((*r).clone());added=true;}}
                if !added{break;}
            }
        }
        return mixed;
    }
    rows.into_iter().cloned().collect()
}
pub fn page_selected(rows: Vec<CardGroup>,classified_count:usize,page:u32,page_size:u32)->Page{
    let page=page.max(1);
    let page_size=page_size.clamp(1,60);
    let n=rows.len();
    let start=(u64::from(page-1)*u64::from(page_size)).min(n as u64) as usize;
    let end=start.saturating_add(page_size as usize).min(n);
    Page{items:rows.into_iter().skip(start).take(end-start).collect(),total:n,page,page_size,has_more:end<n,classified_count}
}
pub fn page_groups(groups:&[CardGroup],f:&Filters)->Page{
    page_selected(select_groups(groups,f),groups.len(),f.page,f.page_size)
}

#[derive(Clone,Debug)]
pub struct SourceCapability {pub id:String,pub enabled:bool,pub authorized:bool,pub category_id:String,pub category_name:String}
#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord)]
pub struct SourceQuery {pub source_id:String,pub category_id:String}
/// Queries can only originate from a configured enabled provider's explicit exact AI-drama category.
/// No universal-catalog fallback, new endpoints, raw query parameter interpolation, or title-keyword discovery.
pub fn plan_source_queries(caps:&[SourceCapability])->Vec<SourceQuery>{
    let mut plans=BTreeSet::new();
    let mut seen_sources=BTreeSet::new();
    let mut per_source=BTreeMap::<String,usize>::new();
    for cap in caps {
        if !cap.enabled || !cap.authorized || !supported_id(&cap.id)
           || explicit_ai_drama(&cap.category_name).is_none()
           || unsafe_text(&cap.category_name)
           || cap.category_id.is_empty() || cap.category_id.len()>10 || !cap.category_id.bytes().all(|b|b.is_ascii_digit()) {continue;}
        if !seen_sources.contains(&cap.id)&&seen_sources.len()>=8 {continue;}
        let count=per_source.entry(cap.id.clone()).or_default();
        if *count>=4 {continue;}
        if plans.insert(SourceQuery{source_id:cap.id.clone(),category_id:cap.category_id.clone()}) {
            seen_sources.insert(cap.id.clone());*count+=1;
        }
    }
    plans.into_iter().collect()
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum SourceStatus { Ready, Empty, Unavailable, Partial }
impl SourceStatus {pub fn as_str(self)->&'static str {match self{Self::Ready=>"ready",Self::Empty=>"empty",Self::Unavailable=>"unavailable",Self::Partial=>"partial"}}}
pub fn source_status(attempted:usize,succeeded:usize,filtered_total:usize)->SourceStatus{
    if attempted==0||succeeded==0 {SourceStatus::Unavailable}
    else if succeeded<attempted {SourceStatus::Partial}
    else if filtered_total==0 {SourceStatus::Empty}
    else{SourceStatus::Ready}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn c(source:&str,id:&str,title:&str,category:&str)->Candidate{
        Candidate{provider:ProviderKey{source_id:source.into(),provider_series_id:id.into()},authorized:true,authority:None,title:title.into(),raw_category:category.into(),structured_tags:vec![],narrative:Narrative::Unknown,production:Production::Unknown,style:Category::Unknown,year:Some(2026),heat:1}
    }
    fn accepted(c:&Candidate)->Classification{match classify(c){Decision::Include(x)=>x,other=>panic!("unexpected {other:?}")}}
    #[test]fn explicit_taxonomy_only(){
        let x=accepted(&c("fixture","1","合成星灯","ＡＩ漫剧"));assert_eq!(x.category,Category::Comic);assert_eq!(x.status,Status::SourceDeclared);assert_eq!(x.confidence,Confidence::Moderate);
        for title in ["AI短剧:故事","AI生成短剧","人工智能创作","AI新番"]{assert!(matches!(classify(&c("fixture","1",title,"短剧")),Decision::Uncertain(_)));}
        for cat in ["日漫","动画","短篇电影","AI动漫","AI短剧制作课程","AI影视","连续剧","微电影"]{assert!(!matches!(classify(&c("fixture","1","AI故事",cat)),Decision::Include(_)));}
    }
    #[test]fn production_requires_short_narrative(){
        let mut x=c("s","1","合成作品","剧情片");x.production=Production::VerifiedCreatorGenerated;assert!(matches!(classify(&x),Decision::Uncertain(_)));
        x.narrative=Narrative::ShortDrama;let a=accepted(&x);assert_eq!(a.status,Status::Confirmed);assert_eq!(a.confidence,Confidence::Strong);
        x.production=Production::SourceDeclaresGenerated;assert_eq!(accepted(&x).status,Status::SourceDeclared);
        x.production=Production::ExplicitlyNotGenerated;assert_eq!(classify(&x),Decision::Exclude(RejectReason::NonAi));
    }
    #[test]fn deny_and_non_narrative_never_relaxed(){
        for (title,category) in [("成人AI合成","AI短剧"),("AI短剧制作教程","AI短剧"),("教程片","AI短剧解说"),("数据","AI短剧福利"),("AI short drama NSFW","AI短剧")]{assert!(!matches!(classify(&c("s","1",title,category)),Decision::Include(_)));}
        let mut x=c("s","1","正常合成","AI漫剧");x.structured_tags.push("教程".into());assert_eq!(classify(&x),Decision::Exclude(RejectReason::NonNarrative));
        x.structured_tags=vec!["AI真人短剧".into()];assert_eq!(classify(&x),Decision::Uncertain(RejectReason::ConflictingMetadata));
    }
    #[test]fn no_unsupported_source_or_provider_identity(){
        let mut x=c("s","1","作品","AI短剧");x.authorized=false;assert_eq!(classify(&x),Decision::Exclude(RejectReason::UnauthorizedSource));
        x.authorized=true;x.provider.provider_series_id="".into();assert_eq!(classify(&x),Decision::Exclude(RejectReason::MissingIdentity));
    }
    #[test]fn conservative_identity_no_title_merge(){
        let a=c("s1","7","同名","AI漫剧");let b=c("s2","7","同名","AI漫剧");
        let rows=group_candidates(vec![a.clone(),a,b]);assert_eq!(rows.len(),2);assert_ne!(rows[0].id,rows[1].id);
        assert_eq!(rows[0].source_count(),1);
    }
    #[test]fn authority_cross_source_merge_only_no_conflicts(){
        let mut a=c("s1","7","星灯","AI短剧");let mut b=c("s2","9","星灯译名","AI漫剧");
        let official=VerifiedAuthority{namespace:"fixture-studio".into(),series_id:"series42".into()};a.authority=Some(official.clone());b.authority=Some(official);
        let rows=group_candidates(vec![a.clone(),b.clone()]);assert_eq!(rows.len(),1);assert_eq!(rows[0].source_count(),2);assert_eq!(rows[0].classification.category,Category::Comic);assert_eq!(rows[0].classification.evidence.len(),2);
        b.year=Some(2025);assert_eq!(group_candidates(vec![a.clone(),b.clone()]).len(),2);
        b.year=Some(2026);a.raw_category="AI真人短剧".into();assert_eq!(group_candidates(vec![a,b]).len(),2);
    }
    #[test]fn conflicting_provider_rows_not_arrival_dependent(){
        let a=c("s1","7","作品","AI短剧");let b=c("s1","7","作品","普通短剧");
        assert!(group_candidates(vec![a.clone(),b.clone()]).is_empty());assert!(group_candidates(vec![b,a]).is_empty());
    }
    #[test]fn same_provider_preserves_release_identity_and_remakes(){
        let mut older=c("s","100","同名","AI真人短剧");older.year=Some(2023);
        let newer=c("s","200","同名","AI真人短剧");let groups=group_candidates(vec![older,newer]);assert_eq!(groups.len(),2);assert_ne!(groups[0].id,groups[1].id);
    }
    #[test]fn deterministic_paging_stable_filters(){
        let groups=group_candidates((0..5).map(|i|{let mut x=c("s",&i.to_string(),&format!("样片{i}"),if i%2==0{"AI漫剧"}else{"AI真人短剧"});x.heat=i;x}).collect());
        let mut f=Filters{page_size:2,..Default::default()};let a=page_groups(&groups,&f);assert_eq!(a.total,5);assert!(a.has_more);
        f.page=2;let b=page_groups(&groups,&f);assert!(a.items.iter().all(|r|b.items.iter().all(|s|r.id!=s.id)));assert!(b.has_more);
        f.page=3;let z=page_groups(&groups,&f);assert_eq!(z.items.len(),1);assert!(!z.has_more);
        f.page=u32::MAX;assert!(page_groups(&groups,&f).items.is_empty());
        f.page=1;f.category=Some(Category::Comic);assert_eq!(page_groups(&groups,&f).total,3);
        f.query="样片2".into();let q=page_groups(&groups,&f);assert_eq!(q.total,1);assert_eq!(q.classified_count,5);
    }
    #[test]fn equal_heat_round_robin_preserves_rank_and_paging(){
        let mut candidates=Vec::new();
        for source in ["a","b","c"]{for n in 1..=4{
            let mut row=c(source,&n.to_string(),&format!("样片{source}{n}"),"AI漫剧");
            row.heat=if source=="a"&&n==4{99}else{0};
            candidates.push(row);
        }}
        let groups=group_candidates(candidates);
        let f=Filters{page_size:5,..Default::default()};
        let a=page_groups(&groups,&f);
        assert_eq!(a.items[0].representative.heat,99);
        assert_eq!(a.items[1..4].iter().map(|r|r.representative.provider.source_id.as_str()).collect::<Vec<_>>(),vec!["a","b","c"]);
        let b=page_groups(&groups,&Filters{page:2,..f});
        assert!(a.items.iter().all(|r|b.items.iter().all(|other|r.id!=other.id)));
        assert_eq!(select_groups(&groups,&Filters::default()).len(),groups.len());
    }
    #[test]fn strict_source_query_plan(){
        let cap=|id:&str,cid:&str,name:&str,allow:bool,enabled:bool| SourceCapability{id:id.into(),category_id:cid.into(),category_name:name.into(),authorized:allow,enabled};
        let plans=plan_source_queries(&[cap("s","3","AI漫剧",true,true),cap("s","3","AI漫剧",true,true),cap("s","4","短剧",true,true),cap("s","4&wd=x","AI短剧",true,true),cap("bad","8","AI短剧",false,true),cap("disabled","8","AI短剧",true,false)]);
        assert_eq!(plans,vec![SourceQuery{source_id:"s".into(),category_id:"3".into()}]);
    }
    #[test]fn empty_and_partial_are_distinct(){
        assert_eq!(source_status(0,0,0),SourceStatus::Unavailable);
        assert_eq!(source_status(3,0,0),SourceStatus::Unavailable);
        assert_eq!(source_status(3,1,0),SourceStatus::Partial);
        assert_eq!(source_status(3,3,0),SourceStatus::Empty);
        assert_eq!(source_status(3,3,2),SourceStatus::Ready);
    }
    #[test]fn short_drama_tags_not_blocked_and_style_refined(){
        let mut live=c("s","10","霸总重生","AI短剧");
        live.structured_tags=vec!["女频".into(),"反转".into(),"爽文".into()];
        assert_eq!(accepted(&live).category,Category::LiveAction);
        let mut anim=c("s","11","中国神话","AI短剧");
        anim.structured_tags=vec!["动画".into(),"神话".into()];
        assert_eq!(accepted(&anim).category,Category::Animation);
        let mut comic=c("s","12","修仙动态漫","AI短剧");
        comic.structured_tags=vec!["动态漫".into()];
        assert_eq!(accepted(&comic).category,Category::Comic);
        let mut mixed=c("s","13","古装反转","AI短剧");
        mixed.structured_tags=vec!["AI漫剧".into(),"古装".into(),"爽文".into()];
        assert_eq!(accepted(&mixed).category,Category::Comic);
    }
}
