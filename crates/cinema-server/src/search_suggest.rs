//! Local-only catalog title suggestions. No I/O, external search, user history, or URLs.
use std::collections::{BTreeMap, VecDeque};

pub const MAX_INDEX_ENTRIES: usize = 20_000;
pub const MAX_QUERY_CHARS: usize = 128;
pub const MAX_RESULT_LIMIT: usize = 25;
pub const MAX_OFFSET: usize = 200;
const MAX_FIELD_CHARS: usize = 256;
const MAX_ALIAS_FIELDS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemScope { Catalog, AiShortDrama }
impl ItemScope {
    pub fn as_str(self) -> &'static str {
        match self { Self::Catalog => "catalog", Self::AiShortDrama => "ai_short_drama" }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope { All, AiShortDrama }
impl SearchScope {
    pub fn parse(raw: Option<&str>) -> Result<Self, SuggestError> {
        match raw.unwrap_or("all") {
            "all" => Ok(Self::All),
            "ai_short_drama" => Ok(Self::AiShortDrama),
            _ => Err(SuggestError::InvalidScope),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self { Self::All => "all", Self::AiShortDrama => "ai_short_drama" }
    }
    fn accepts(self, scope: ItemScope) -> bool {
        // The ordinary search and dedicated AI section are distinct existing catalogs.
        matches!((self, scope), (Self::All, ItemScope::Catalog) | (Self::AiShortDrama, ItemScope::AiShortDrama))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestError { InvalidScope, QueryTooLong, InvalidQuery, InvalidLimit, InvalidOffset }
impl SuggestError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidScope => "invalid_scope", Self::QueryTooLong => "query_too_long",
            Self::InvalidQuery => "invalid_query", Self::InvalidLimit => "invalid_limit",
            Self::InvalidOffset => "invalid_offset",
        }
    }
}
#[derive(Debug, Clone)]
pub struct SuggestEntry {
    pub id: String,
    pub kind: String,
    pub scope: ItemScope,
    pub title: String,
    pub year: Option<String>,
    pub sub_category: Option<String>,
    pub source_label: Option<String>,
    pub poster_url: Option<String>,
    /// Only explicit provider/user-authorized metadata. Never generate an alias from a query.
    pub aliases: Vec<String>,
    /// Only explicit trusted pinyin or output of a reviewed local conversion library.
    /// No hardcoded guesses, network transliteration or automatic initials.
    pub trusted_pinyin: Vec<String>,
    /// Optional real shared identity supplied by a provider (e.g. a verified external ID).
    /// Never synthesize from title/year. Identical titles/remakes can be separate works.
    pub canonical_identity: Option<String>,
    pub heat: f32,
    pub low_quality: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchReason {
    ExactTitle, ExactAlias, TitlePrefix, AliasPrefix, TitleContains, AliasContains,
    ExactPinyin, PinyinPrefix, PinyinContains,
}
impl MatchReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactTitle => "exact_title", Self::ExactAlias => "exact_alias",
            Self::TitlePrefix => "title_prefix", Self::AliasPrefix => "alias_prefix",
            Self::TitleContains => "title_contains", Self::AliasContains => "alias_contains",
            Self::ExactPinyin => "exact_pinyin", Self::PinyinPrefix => "pinyin_prefix",
            Self::PinyinContains => "pinyin_contains",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestItem {
    pub id: String,
    pub kind: String,
    pub scope: ItemScope,
    pub title: String,
    pub year: Option<String>,
    pub sub_category: Option<String>,
    pub source_label: Option<String>,
    pub poster_url: Option<String>,
    pub match_reason: MatchReason,
    pub matched_text: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestResult {
    pub items: Vec<SuggestItem>,
    pub total: usize,
    pub has_more: bool,
    pub truncated: bool,
}

// Direction embeddings/overrides/isolate delimiters in untrusted metadata can
// reorder adjacent labels. Ordinary RTL letters and emoji joiners remain valid.
fn unsafe_directional_format(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn matching_ignorable(c: char) -> bool {
    // Keep ordinary directional marks in display text, ignore only for matching.
    matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}')
}
fn separator(c: char) -> bool {
    c.is_whitespace() || (c.is_ascii_punctuation() && !"+#&@%=".contains(c))
        || "·・•—–‧…，。！？；：、（）【】［］｛｝《》〈〉「」『』“”‘’〔〕﹏～".contains(c)
}
/// Conservative normalization: fullwidth ASCII, case, whitespace and punctuation.
/// Preserve every title digit/season/year and all other Chinese spelling variants.
pub fn normalize(raw: &str) -> String {
    raw.chars().flat_map(|c| {
        let c = if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
            char::from_u32(c as u32 - 0xfee0).unwrap()
        } else { c };
        c.to_lowercase()
    }).filter(|&c| !c.is_control() && !unsafe_directional_format(c) && !matching_ignorable(c) && !separator(c)).collect()
}
fn valid_metadata(s: &str) -> bool {
    !s.trim().is_empty()
        && s.chars().take(MAX_FIELD_CHARS + 1).count() <= MAX_FIELD_CHARS
        && !s.chars().any(|c| c.is_control() || unsafe_directional_format(c))
        && !s.contains("://")
        && !s.contains('\\')
}
fn meta_option(s: Option<String>) -> Option<String> { s.filter(|s| valid_metadata(s)) }
fn safe_suggest_poster(s:Option<String>)->Option<String>{s.filter(|v|v.len()<=2048&&(v.starts_with("https://")||v.starts_with("http://"))&&!v.chars().any(|c|c.is_control()||unsafe_directional_format(c)||matches!(c,'?'|'#'|'@'|'\\')))}
fn safe_source_label(s: Option<String>) -> Option<String> {
    s.filter(|value| {
        let lower=value.to_ascii_lowercase();
        valid_metadata(value)&&value.chars().count()<=32&&!value.chars().any(|c|matches!(c,'@'|'?'|'#'|'='|'.'|'/'|'\\'))
            && !["token","password","authorization","api_key","apikey","bearer","secret","密码","令牌"].iter().any(|word|lower.contains(word))
    })
}
#[derive(Debug, Clone)]
struct Field { value: String, norm: String }
fn fields(values: Vec<String>, pinyin: bool) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    for value in values.into_iter().take(MAX_ALIAS_FIELDS) {
        if !valid_metadata(&value) { continue; }
        let norm = normalize(&value);
        if norm.is_empty() || (pinyin && (!norm.chars().all(|c| c.is_ascii_alphabetic()) || norm.len() < 2))
            || out.iter().any(|f| f.norm == norm) { continue; }
        out.push(Field { value, norm });
    }
    out
}
#[derive(Debug, Clone)]
struct Indexed {
    entry: SuggestEntry,
    title: Field,
    aliases: Vec<Field>,
    pinyin: Vec<Field>,
}
impl Indexed {
    fn new(mut entry: SuggestEntry) -> Option<Self> {
        if !valid_metadata(&entry.id) || !valid_metadata(&entry.title)
            || !matches!(entry.kind.as_str(), "movie"|"series"|"anime"|"variety"|"documentary"|"short_drama")
        { return None; }
        let norm = normalize(&entry.title);
        if norm.is_empty() { return None; }
        let aliases = fields(std::mem::take(&mut entry.aliases), false);
        let pinyin = fields(std::mem::take(&mut entry.trusted_pinyin), true);
        entry.year = meta_option(entry.year);
        entry.sub_category = meta_option(entry.sub_category);
        entry.source_label = safe_source_label(entry.source_label);
        entry.poster_url=safe_suggest_poster(entry.poster_url);
        entry.canonical_identity = meta_option(entry.canonical_identity);
        let title = Field { value: entry.title.clone(), norm };
        Some(Self { entry, title, aliases, pinyin })
    }
}
type StableKey = (ItemScope, String, String); // scope, kind, stable ID
#[derive(Debug)]
pub struct SuggestIndex {
    entries: BTreeMap<StableKey, Indexed>,
    fifo: VecDeque<StableKey>,
    capacity: usize,
    truncated: bool,
}
impl Default for SuggestIndex {
    fn default() -> Self { Self::with_capacity(MAX_INDEX_ENTRIES) }
}
impl SuggestIndex {
    pub fn with_capacity(capacity: usize) -> Self {
        Self { entries: BTreeMap::new(), fifo: VecDeque::new(), capacity: capacity.clamp(1, MAX_INDEX_ENTRIES), truncated: false }
    }
    pub fn clear(&mut self) {
        self.entries.clear(); self.fifo.clear(); self.truncated = false;
    }
    pub fn len(&self) -> usize { self.entries.len() }
    pub fn upsert(&mut self, entry: SuggestEntry) -> bool {
        let Some(indexed) = Indexed::new(entry) else { return false; };
        let key = (indexed.entry.scope, indexed.entry.kind.clone(), indexed.entry.id.clone());
        if !self.entries.contains_key(&key) {
            if self.entries.len() == self.capacity {
                if let Some(old) = self.fifo.pop_front() { self.entries.remove(&old); }
                self.truncated = true;
            }
            self.fifo.push_back(key.clone());
        }
        self.entries.insert(key, indexed);
        true
    }
    pub fn remove(&mut self, scope: ItemScope, kind: &str, id: &str) -> bool {
        let key = (scope, kind.to_owned(), id.to_owned());
        let removed = self.entries.remove(&key).is_some();
        if removed { self.fifo.retain(|k| k != &key); }
        removed
    }
    pub fn search(&self, raw: &str, scope: SearchScope, limit: usize, offset: usize, filter_low_quality: bool) -> Result<SuggestResult, SuggestError> {
        if limit == 0 || limit > MAX_RESULT_LIMIT { return Err(SuggestError::InvalidLimit); }
        if offset > MAX_OFFSET { return Err(SuggestError::InvalidOffset); }
        if raw.chars().take(MAX_QUERY_CHARS + 1).count() > MAX_QUERY_CHARS { return Err(SuggestError::QueryTooLong); }
        if raw.chars().any(|c| c.is_control() || unsafe_directional_format(c)) { return Err(SuggestError::InvalidQuery); }
        let q = normalize(raw);
        if q.is_empty() { return Ok(SuggestResult { items: Vec::new(), total: 0, has_more: false, truncated: self.truncated }); }
        let pinyin_query = q.len() >= 2 && q.chars().all(|c| c.is_ascii_alphabetic());
        let mut best: BTreeMap<(ItemScope, String, String, String), Candidate<'_>> = BTreeMap::new();
        for it in self.entries.values() {
            if !scope.accepts(it.entry.scope) || (filter_low_quality && it.entry.low_quality) { continue; }
            let mut matched = match_field(&it.title, &q, [MatchReason::ExactTitle, MatchReason::TitlePrefix, MatchReason::TitleContains]);
            for field in &it.aliases {
                matched = choose_match(matched, match_field(field, &q, [MatchReason::ExactAlias, MatchReason::AliasPrefix, MatchReason::AliasContains]));
            }
            if pinyin_query {
                for field in &it.pinyin {
                    matched = choose_match(matched, match_field(field, &q, [MatchReason::ExactPinyin, MatchReason::PinyinPrefix, MatchReason::PinyinContains]));
                }
            }
            let Some(matched) = matched else { continue; };
            let candidate = Candidate { it, matched };
            let (mode, id) = match &it.entry.canonical_identity {
                Some(id) => ("verified", id.clone()), None => ("stable", it.entry.id.clone())
            };
            let group = (it.entry.scope, it.entry.kind.clone(), mode.into(), id);
            if best.get(&group).is_none_or(|old| compare_candidate(&candidate, old).is_lt()) { best.insert(group, candidate); }
        }
        let mut ranked: Vec<_> = best.into_values().collect();
        ranked.sort_by(compare_candidate);
        let total = ranked.len();
        let items = ranked.into_iter().skip(offset).take(limit).map(|m| SuggestItem {
            id: m.it.entry.id.clone(), kind: m.it.entry.kind.clone(), scope: m.it.entry.scope,
            title: m.it.entry.title.clone(), year: m.it.entry.year.clone(), sub_category: m.it.entry.sub_category.clone(), source_label:m.it.entry.source_label.clone(),poster_url:m.it.entry.poster_url.clone(),
            match_reason: m.matched.reason, matched_text: m.matched.field.value.clone(),
        }).collect();
        Ok(SuggestResult { items, total, has_more: offset + limit < total, truncated: self.truncated })
    }
}
#[derive(Clone, Copy)]
struct Matching<'a> { reason: MatchReason, start: usize, excess: usize, field: &'a Field }
fn match_field<'a>(field: &'a Field, q: &str, rank: [MatchReason; 3]) -> Option<Matching<'a>> {
    let offset = field.norm.find(q)?;
    let reason = if field.norm == q { rank[0] } else if offset == 0 { rank[1] } else { rank[2] };
    Some(Matching { reason, start: field.norm[..offset].chars().count(),
        excess: field.norm.chars().count().saturating_sub(q.chars().count()), field })
}
fn compare_match(a: &Matching, b: &Matching) -> std::cmp::Ordering {
    (a.reason, a.start, a.excess).cmp(&(b.reason, b.start, b.excess))
}
fn choose_match<'a>(a: Option<Matching<'a>>, b: Option<Matching<'a>>) -> Option<Matching<'a>> {
    match (a, b) {
        (Some(x), Some(y)) => Some(if compare_match(&x, &y).is_le() { x } else { y }),
        (Some(x), None) => Some(x), (None, x) => x,
    }
}
struct Candidate<'a> { it: &'a Indexed, matched: Matching<'a> }
fn heat(x: f32) -> f32 { if x.is_finite() && x > 0.0 { x } else { 0.0 } }
fn compare_candidate(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    compare_match(&a.matched, &b.matched)
        .then_with(|| heat(b.it.entry.heat).total_cmp(&heat(a.it.entry.heat)))
        .then_with(|| a.it.title.norm.cmp(&b.it.title.norm))
        .then_with(|| a.it.entry.kind.cmp(&b.it.entry.kind))
        .then_with(|| a.it.entry.id.cmp(&b.it.entry.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(id: &str, title: &str, heat: f32) -> SuggestEntry {
        SuggestEntry { id: id.into(), kind: "anime".into(), scope: ItemScope::Catalog, title: title.into(),
            year: None, sub_category: None, source_label:None,poster_url:None, aliases: vec![], trusted_pinyin: vec![], canonical_identity: None,
            heat, low_quality: false }
    }
    fn fixture() -> SuggestIndex {
        let mut ix = SuggestIndex::default();
        for row in [entry("a", "凡人修仙传", 2.0), entry("b", "凡人修仙传 第二季", 9999.0),
            entry("c", "凡人之路", 10.0), entry("d", "不凡旅途", 99.0),
            entry("e", "另一部作品", 10000.0), entry("f", "凡心", 1.0)] { assert!(ix.upsert(row)); }
        let mut ai = entry("ai1", "凡人的实验", 10000.0);
        ai.scope = ItemScope::AiShortDrama; ai.kind = "series".into();
        assert!(ix.upsert(ai));
        ix
    }
    #[test]
    fn successive_chinese_queries_narrow_and_exact_is_first() {
        let i = fixture();
        let one = i.search("凡", SearchScope::All, 8, 0, true).unwrap();
        let two = i.search("凡人", SearchScope::All, 8, 0, true).unwrap();
        let three = i.search("凡人修", SearchScope::All, 8, 0, true).unwrap();
        let full = i.search("凡人修仙传", SearchScope::All, 8, 0, true).unwrap();
        assert_eq!((one.total, two.total, three.total, full.total), (5,3,2,2));
        assert!(one.items.iter().any(|m| m.id == "a"));
        assert_eq!(three.items[0].id, "a");
        assert_eq!((&full.items[0].id[..], full.items[0].match_reason), ("a", MatchReason::ExactTitle));
        assert_eq!(full.items[1].match_reason, MatchReason::TitlePrefix);
        assert!(!one.items.iter().any(|m| ["e","ai1"].contains(&m.id.as_str())));
    }
    #[test]
    fn aliases_pinyin_and_width_only_explicit() {
        let mut i = fixture();
        let mut a = entry("x", "云图", 2.0);
        a.aliases = vec!["Ｃｌｏｕｄ Atlas".into()];
        a.trusted_pinyin = vec!["yun tu".into()];
        assert!(i.upsert(a));
        let alias = i.search("cloud-atlas", SearchScope::All, 8, 0, true).unwrap();
        assert_eq!(alias.items[0].match_reason, MatchReason::ExactAlias);
        let p = i.search("yuntu", SearchScope::All, 8, 0, true).unwrap();
        assert_eq!(p.items[0].match_reason, MatchReason::ExactPinyin);
        let none = i.search("fanren", SearchScope::All, 8, 0, true).unwrap();
        assert_eq!(none.total, 0, "never invent romanization");
        assert_eq!(normalize("第 ２ 季"), "第2季");
        assert_ne!(normalize("沙丘2021"), normalize("沙丘1984"));
    }
    #[test]
    fn scopes_dedup_quality_and_no_pseudo_hits() {
        let mut i = fixture();
        let mut bad = entry("low", "凡人修仙传", 99999.0); bad.low_quality = true;
        assert!(i.upsert(bad));
        assert!(i.upsert(entry("a", "凡人修仙传", 2.0))); // stable id replacement
        let mut v1 = entry("v1", "鹤", 2.0); v1.canonical_identity = Some("imdb:tt123".into());
        let mut v2 = entry("v2", "鹤", 1.0); v2.canonical_identity = Some("imdb:tt123".into());
        assert!(i.upsert(v1)); assert!(i.upsert(v2));
        assert!(i.upsert(entry("unrelated", "鹤", 3.0))); // no title-only merge
        assert_eq!(i.search("鹤", SearchScope::All, 8, 0, true).unwrap().total, 2);
        assert_eq!(i.search("凡人修仙传", SearchScope::All, 8, 0, true).unwrap().items[0].id, "a");
        assert_eq!(i.search("凡人修仙传", SearchScope::All, 8, 0, false).unwrap().items[0].id, "low");
        let ai = i.search("凡", SearchScope::AiShortDrama, 8, 0, true).unwrap();
        assert_eq!(ai.total, 1);
        assert_eq!(ai.items[0].id, "ai1");
        assert_eq!(i.search("火星虚构词", SearchScope::All, 8, 0, true).unwrap().total, 0);
    }
    #[test]
    fn limits_pagination_deterministic_and_cap() {
        let i = fixture();
        let all = i.search("凡", SearchScope::All, 8, 0, true).unwrap();
        let a = i.search("凡", SearchScope::All, 2, 0, true).unwrap();
        let b = i.search("凡", SearchScope::All, 2, 2, true).unwrap();
        assert_eq!(&all.items[..2], &a.items);
        assert_eq!(&all.items[2..4], &b.items);
        assert!(a.has_more && b.has_more);
        assert_eq!(i.search("凡", SearchScope::All, 1, 5, true).unwrap().items.len(), 0);
        assert_eq!(i.search("／。", SearchScope::All, 1, 0, true).unwrap().total, 0);
        assert_eq!(i.search(&"字".repeat(129), SearchScope::All, 1, 0, true).unwrap_err(), SuggestError::QueryTooLong);
        assert_eq!(i.search("凡\n", SearchScope::All, 1, 0, true).unwrap_err(), SuggestError::InvalidQuery);
        assert_eq!(i.search("凡", SearchScope::All, 26, 0, true).unwrap_err(), SuggestError::InvalidLimit);
        assert_eq!(i.search("凡", SearchScope::All, 1, 201, true).unwrap_err(), SuggestError::InvalidOffset);
        assert_eq!(SearchScope::parse(Some("other")).unwrap_err(), SuggestError::InvalidScope);
        let mut capped = SuggestIndex::with_capacity(2);
        assert!(capped.upsert(entry("a", "凡甲", 0.0)));
        assert!(capped.upsert(entry("b", "凡乙", 0.0)));
        assert!(capped.upsert(entry("c", "凡丙", 0.0)));
        assert_eq!(capped.len(), 2);
        let c = capped.search("凡", SearchScope::All, 2, 0, true).unwrap();
        assert!(c.truncated); assert!(!c.items.iter().any(|m| m.id=="a"));
        capped.clear(); assert_eq!(capped.len(), 0);
        assert!(!capped.search("凡", SearchScope::All, 2, 0, true).unwrap().truncated);
    }
    #[test]
    fn directional_metadata_guard_preserves_real_script_and_display_text() {
        let mut i = SuggestIndex::default();
        assert!(!i.upsert(entry("bad-bidi", "凡\u{202e}人", 0.0)));
        assert_eq!(i.search("凡\u{202e}", SearchScope::All, 8, 0, true).unwrap_err(), SuggestError::InvalidQuery);
        assert!(i.upsert(entry("arabic", "مرحبا بالعالم", 0.0)));
        assert_eq!(i.search("مرحبا", SearchScope::All, 8, 0, true).unwrap().items[0].id, "arabic");
        assert!(i.upsert(entry("marked", "凡\u{200f}人", 0.0)));
        let marked = i.search("凡人", SearchScope::All, 8, 0, true).unwrap();
        assert_eq!(marked.items[0].matched_text, "凡\u{200f}人");
        assert_eq!(normalize("👩‍💻"), "👩‍💻");
        assert_eq!(normalize("第２季·测试！"), "第2季测试");
    }
    #[test]
    fn malformed_metadata_does_not_create_suggestions() {
        let mut i = SuggestIndex::default();
        assert!(!i.upsert(entry("https://invalid.test/item", "凡人", 0.0)));
        assert!(!i.upsert(entry("x", "C:\\private\\secret", 0.0)));
        let mut row = entry("a", "凡人", f32::NAN);
        row.aliases.push("https://private.test/token".into());
        row.trusted_pinyin.push("https://private.test/token".into());
        assert!(i.upsert(row));
        assert_eq!(i.search("private", SearchScope::All, 8, 0, true).unwrap().total, 0);
    }
}

#[cfg(test)]mod card_preview_tests {
 use super::*;
 #[test]fn source_and_cover_metadata_are_bounded_and_do_not_merge_titles(){
   let mut ix=SuggestIndex::default();
   let make=|id:&str,year:&str,source:&str,poster:&str|SuggestEntry{id:id.into(),kind:"series".into(),scope:ItemScope::AiShortDrama,title:"凡人合成".into(),year:Some(year.into()),sub_category:Some("AI短剧".into()),source_label:Some(source.into()),poster_url:Some(poster.into()),aliases:vec![],trusted_pinyin:vec![],canonical_identity:None,heat:1.0,low_quality:false};
   assert!(ix.upsert(make("a","2025","来源甲","https://covers.invalid/owned.png")));assert!(ix.upsert(make("b","2026","https://user:token@example.invalid","https://covers.invalid/a.png?token=private")));let r=ix.search("凡人合成",SearchScope::AiShortDrama,25,0,true).unwrap();assert_eq!(r.items.len(),2);let a=r.items.iter().find(|i|i.id=="a").unwrap();let b=r.items.iter().find(|i|i.id=="b").unwrap();assert_eq!(a.source_label.as_deref(),Some("来源甲"));assert!(a.poster_url.is_some());assert!(b.source_label.is_none()&&b.poster_url.is_none());assert_eq!(b.year.as_deref(),Some("2026"));
 }
}
