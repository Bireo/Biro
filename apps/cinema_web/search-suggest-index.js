// Local-only catalog title suggestion index, parallel to Rust search_suggest.rs.
// Never sends queries, imports network clients, reads history, plays media, or invents titles.
export const MAX_INDEX_ENTRIES = 20000;
export const MAX_QUERY_CHARS = 128;
export const MAX_RESULT_LIMIT = 25;
export const MAX_OFFSET = 200;
const MAX_FIELD_CHARS = 256;
const MAX_ALIAS_FIELDS = 8;
const kinds = new Set(['movie', 'series', 'anime', 'variety', 'documentary', 'short_drama']);
const scopes = new Set(['catalog', 'ai_short_drama']);
const extraSeparators = '·・•—–‧…，。！？；：、（）【】［］｛｝《》〈〉「」『』“”‘’〔〕﹏～';
const reasonNames = [
  'exact_title', 'exact_alias', 'title_prefix', 'alias_prefix', 'title_contains',
  'alias_contains', 'exact_pinyin', 'pinyin_prefix', 'pinyin_contains',
];
const count = value => Array.from(value).length;
function atMostChars(value, max) {
  let n = 0;
  for (const _ of value) { if (++n > max) return false; }
  return true;
}
const unsafeDirectionalFormat = c => {
  const n = c.codePointAt(0);
  return (n >= 0x202a && n <= 0x202e) || (n >= 0x2066 && n <= 0x2069);
};
const matchingIgnorable = c => [0x061c, 0x200b, 0x200e, 0x200f].includes(c.codePointAt(0));
function containsUnsafeControl(value) {
  for (const c of value) if (control(c) || unsafeDirectionalFormat(c)) return true;
  return false;
}
const control = c => { const n = c.codePointAt(0); return n <= 31 || (n >= 127 && n <= 159); };
const unicodeWhitespace = c => {
  const n = c.codePointAt(0);
  return (n >= 9 && n <= 13) || [0x20, 0x85, 0xa0, 0x1680, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000].includes(n)
    || (n >= 0x2000 && n <= 0x200a);
};
const separator = c => {
  const n = c.codePointAt(0);
  if ("+#&@%=".includes(c)) return false;
  return unicodeWhitespace(c) || extraSeparators.includes(c) || (n >= 33 && n <= 47)
    || (n >= 58 && n <= 64) || (n >= 91 && n <= 96) || (n >= 123 && n <= 126);
};
export function normalizeSuggestionTitle(raw) {
  if (typeof raw !== 'string') return '';
  let out = '';
  for (let c of raw) {
    const n = c.codePointAt(0);
    if (n >= 0xff01 && n <= 0xff5e) c = String.fromCodePoint(n - 0xfee0);
    for (const lower of c.toLowerCase()) if (!control(lower) && !unsafeDirectionalFormat(lower) && !matchingIgnorable(lower) && !separator(lower)) out += lower;
  }
  return out;
}
function validMetadata(s) {
  return typeof s === 'string' && atMostChars(s, MAX_FIELD_CHARS) && s.trim() !== ''
    && !containsUnsafeControl(s) && !s.includes('://') && !s.includes('\\');
}
const meta = s => validMetadata(s) ? s : null;
function makeFields(values, pinyin = false) {
  const result = [];
  for (const value of (Array.isArray(values) ? values : []).slice(0, MAX_ALIAS_FIELDS)) {
    if (!validMetadata(value)) continue;
    const norm = normalizeSuggestionTitle(value);
    if (!norm || (pinyin && !/^[a-z]{2,}$/.test(norm)) || result.some(f => f.norm === norm)) continue;
    result.push({ value, norm });
  }
  return result;
}
function indexed(entry) {
  if (entry == null || !validMetadata(entry.id) || !validMetadata(entry.title)
      || !kinds.has(entry.kind) || !scopes.has(entry.scope)) return null;
  const norm = normalizeSuggestionTitle(entry.title);
  if (!norm) return null;
  return {
    id: entry.id, kind: entry.kind, scope: entry.scope,
    title: { value: entry.title, norm }, year: meta(entry.year), sub_category: meta(entry.sub_category), source_label:safeSuggestionSourceLabel(entry.source_label),cover_url:typeof entry.cover_url==='string'&&entry.cover_url.startsWith('/assets/')&&!entry.cover_url.includes('..')?entry.cover_url:null,
    aliases: makeFields(entry.aliases), pinyin: makeFields(entry.trusted_pinyin, true),
    canonical_identity: meta(entry.canonical_identity),
    heat: Number.isFinite(entry.heat) && entry.heat > 0 && Number.isFinite(Math.fround(entry.heat)) ? Math.fround(entry.heat) : 0,
    low_quality: entry.low_quality === true,
  };
}
function matchField(field, q, reasons) {
  const position = field.norm.indexOf(q);
  if (position < 0) return null;
  return { reason: field.norm === q ? reasons[0] : position === 0 ? reasons[1] : reasons[2],
    start: count(field.norm.slice(0, position)), excess: count(field.norm) - count(q), field };
}
function compareMatch(a, b) { return a.reason - b.reason || a.start - b.start || a.excess - b.excess; }
function choose(a, b) { return !a ? b : !b || compareMatch(a, b) <= 0 ? a : b; }
// Rust string ordering is Unicode scalar ordering; don't use locale-dependent browser sorts.
function compareText(a, b) {
  const x = Array.from(a), y = Array.from(b), length = Math.min(x.length, y.length);
  for (let i = 0; i < length; i++) {
    const delta = x[i].codePointAt(0) - y[i].codePointAt(0);
    if (delta !== 0) return delta;
  }
  return x.length - y.length;
}
function compareCandidate(a, b) {
  return compareMatch(a.matched, b.matched) || b.it.heat - a.it.heat
    || compareText(a.it.title.norm, b.it.title.norm) || compareText(a.it.kind, b.it.kind)
    || compareText(a.it.id, b.it.id);
}
export class SuggestionError extends Error {
  constructor(code) { super(code); this.name = 'SuggestionError'; this.code = code; }
}
export class CatalogSuggestionIndex {
  constructor(capacity = MAX_INDEX_ENTRIES) {
    this.capacity = Number.isInteger(capacity) ? Math.max(1, Math.min(MAX_INDEX_ENTRIES, capacity)) : MAX_INDEX_ENTRIES;
    this.entries = new Map();
    this.truncated = false;
  }
  clear() { this.entries.clear(); this.truncated = false; }
  get size() { return this.entries.size; }
  upsert(entry) {
    const it = indexed(entry);
    if (!it) return false;
    const key = JSON.stringify([it.scope, it.kind, it.id]);
    if (!this.entries.has(key) && this.entries.size === this.capacity) {
      this.entries.delete(this.entries.keys().next().value);
      this.truncated = true;
    }
    this.entries.set(key, it);
    return true;
  }
  remove(scope, kind, id) { return this.entries.delete(JSON.stringify([scope, kind, id])); }
  search(query, { scope = 'all', limit = 8, offset = 0, filter_low_quality = true } = {}) {
    if (!['all', 'ai_short_drama'].includes(scope)) throw new SuggestionError('invalid_scope');
    if (!Number.isInteger(limit) || limit < 1 || limit > MAX_RESULT_LIMIT) throw new SuggestionError('invalid_limit');
    if (!Number.isInteger(offset) || offset < 0 || offset > MAX_OFFSET) throw new SuggestionError('invalid_offset');
    if (typeof query !== 'string') throw new SuggestionError('invalid_query');
    if (!atMostChars(query, MAX_QUERY_CHARS)) throw new SuggestionError('query_too_long');
    if (containsUnsafeControl(query)) throw new SuggestionError('invalid_query');
    const q = normalizeSuggestionTitle(query);
    if (!q) return { items: [], total: 0, has_more: false, truncated: this.truncated };
    const pinyinQuery = /^[a-z]{2,}$/.test(q);
    const expectedScope = scope === 'all' ? 'catalog' : 'ai_short_drama';
    const matches = new Map();
    for (const it of this.entries.values()) {
      if (it.scope !== expectedScope || (filter_low_quality && it.low_quality)) continue;
      let m = matchField(it.title, q, [0, 2, 4]);
      for (const f of it.aliases) m = choose(m, matchField(f, q, [1, 3, 5]));
      if (pinyinQuery) for (const f of it.pinyin) m = choose(m, matchField(f, q, [6, 7, 8]));
      if (!m) continue;
      const key = JSON.stringify([it.scope, it.kind, it.canonical_identity ? 'verified' : 'stable', it.canonical_identity || it.id]);
      const cand = { it, matched: m };
      if (!matches.has(key) || compareCandidate(cand, matches.get(key)) < 0) matches.set(key, cand);
    }
    const ranked = Array.from(matches.values()).sort(compareCandidate);
    return {
      items: ranked.slice(offset, offset + limit).map(({ it, matched }) => ({
        id: it.id, kind: it.kind, scope: it.scope, title: it.title.value, year: it.year,
        sub_category: it.sub_category, ...(it.source_label?{source_label:it.source_label}:{}),...(it.cover_url?{cover_url:it.cover_url}:{}),match_reason: reasonNames[matched.reason], matched_text: matched.field.value,
      })),
      total: ranked.length, has_more: offset + limit < ranked.length, truncated: this.truncated,
    };
  }
}
// Map only safe metadata; no URL, path, episode, stream, synopsis, history or user ID.
function safeSuggestionSourceLabel(value) {
  if (typeof value !== 'string'||!value.trim()||Array.from(value).length>32||/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069\/@?#=.\\]/u.test(value)||/token|password|authorization|api_key|apikey|bearer|secret|密码|令牌/i.test(value)) return null;
  return value.trim();
}
export function catalogSuggestionEntry(card, {
  scope = 'catalog', lowQuality = false, trustedAliases = [], trustedPinyin = [], canonicalIdentity = null,
} = {}) {
  if (!card || typeof card !== 'object') return null;
  if (card.local_path != null) return null;
  // Match the ordinary server catalog gate regardless of the optional low-quality toggle.
  if (scope === 'catalog' && /伦理|福利|成人|里番|写真|三级|情色|午夜|美女|热舞|短剧|爽文|女频|反转|有声|解说|预告|花絮|体育|足球|篮球|赛事|电影解说|影视解说/.test(
    String(card.sub_category || card.sub || '') + ' ' + String(card.title || '')
  )) return null;
  return {
    id: card.id, kind: card.kind, scope, title: card.title,
    year: typeof card.year === 'number' && Number.isInteger(card.year) ? String(card.year) : card.year,
    sub_category: card.sub_category, source_label:safeSuggestionSourceLabel(card.source_label),cover_url:typeof card.poster_url==='string'&&card.poster_url.startsWith('/assets/')&&!card.poster_url.includes('..')?card.poster_url:null,
    aliases: [card.original_title, ...trustedAliases].filter(v => typeof v === 'string'),
    // Do not accept an inferred or unchecked card.pinyin field by default.
    trusted_pinyin: trustedPinyin, canonical_identity: canonicalIdentity,
    heat: Number(card.heat_score ?? card.hot_score ?? 0), low_quality: lowQuality === true,
  };
}
export function staticSuggestionParams(qs) {
  const integer = (key, fallback) => {
    const raw = qs.get(key);
    if (raw === null) return fallback;
    if (!/^\d+$/.test(raw)) throw new SuggestionError('invalid_' + key);
    const num = Number(raw);
    if (!Number.isSafeInteger(num)) throw new SuggestionError('invalid_' + key);
    return num;
  };
  const filter = qs.get('filter_low_quality');
  if (filter !== null && !['true', 'false'].includes(filter)) throw new SuggestionError('invalid_filter_low_quality');
  return {
    query: qs.get('q') ?? '',
    scope: qs.get('scope') ?? 'all',
    limit: integer('limit', 8),
    offset: integer('offset', 0),
    filter_low_quality: filter === null || filter === 'true',
  };
}
export function staticSuggestionResponse(index, qs, { coverage = 'static_catalog' } = {}) {
  try {
    const { query, ...params } = staticSuggestionParams(qs);
    return { ok: true, query, scope: params.scope, ...index.search(query, params), coverage };
  } catch (err) {
    if (err instanceof SuggestionError) return { ok: false, error: err.code };
    return { ok: false, error: 'suggestion_unavailable' };
  }
}
