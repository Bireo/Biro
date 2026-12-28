/**
 * Evidence-only source labels. Provider configuration and metadata reachability
 * are not measurements of the current rendition, ad content or all releases.
 */
const HEALTH_LABELS={
  unknown:{metadata:'目录未测',playback:'播放未测',tone:'neutral'},
  ready:{metadata:'目录正常',playback:'已观察首帧',tone:'ok'},
  degraded:{metadata:'目录不稳',playback:'播放不稳',tone:'warn'},
  cooldown:{metadata:'目录暂缓',playback:'播放暂缓',tone:'warn'},
  disabled:{metadata:'目录停用',playback:'播放停用',tone:'neutral'},
};

function laneHealth(raw,lane){
  const state=typeof raw?.state==='string'&&Object.hasOwn(HEALTH_LABELS,raw.state)?raw.state:'unknown';
  const row=HEALTH_LABELS[state];
  // Ignore stale configured latency and invalid / unknown measurements.
  const latency=state==='ready'&&typeof raw?.latency_ms==='number'&&Number.isFinite(raw.latency_ms)&&raw.latency_ms>=0
    ? Math.round(raw.latency_ms):null;
  return {state,label:row[lane],tone:row.tone,latency_ms:latency,
    latencyText:latency!==null?`${latency} ms`:''};
}

/** Input must be runtime_health. The optional enabled flag is config truth only. */
export function sourceHealthPresentation(runtimeHealth,enabled=true){
  const disabled=enabled===false || runtimeHealth?.metadata?.state==='disabled'&&runtimeHealth?.playback?.state==='disabled';
  const metadata=laneHealth(disabled?{state:'disabled'}:runtimeHealth?.metadata,'metadata');
  const playback=laneHealth(disabled?{state:'disabled'}:runtimeHealth?.playback,'playback');
  return {
    disabled,metadata,playback,
    summary:disabled?'已停用':`${metadata.label} · ${playback.label}`,
    // Metadata RTT is deliberately separated from playback startup.
    detail:disabled?'已停用':[
      metadata.label,metadata.latencyText,
      playback.label,playback.latencyText?('首帧 '+playback.latencyText):''
    ].filter(Boolean).join(' · '),
  };
}

const DECLARATION = /^(?:(4K|2160P|UHD|1080P|FHD|720P|HD|2K|1440P)\s*[（(]来源标称[）)]|标称\s*(4K|2160P|UHD|1080P|FHD|720P|HD|2K|1440P))$/iu;
const EXPLICIT_QUALITY = /^(4K|2160P|UHD|1080P|FHD|720P|HD|2K|1440P)$/iu;
const LOW_QUALITY = /(?:^|[^a-z0-9])(?:TC|TS|CAM|480P|360P)(?:[^a-z0-9]|$)|枪版|抢先版|预告|标清|低清/iu;
const COMPLETE = /^(?:已?完结|全\s*\d{1,4}\s*集|全集|第\s*\d{1,4}\s*集(?:全剧)?(?:已)?完结)$/u;
function normalizedText(value){return typeof value==='string'?value.trim().normalize('NFKC'):'';}
function normalizedResolution(token){
  switch(token?.toUpperCase()){
    case '2160P':case 'UHD':case '4K':return '4K';
    case '1440P':case '2K':return '1440P';
    case 'FHD':case '1080P':return '1080P';
    case '720P':return '720P';
    case 'HD':return 'HD';
    default:return null;
  }
}
function explicitDeclaredQuality(value,allowExact=false){
  const text=normalizedText(value);
  const declared=text.match(DECLARATION);
  if(declared)return normalizedResolution(declared[1]||declared[2]);
  return allowExact?normalizedResolution(text.match(EXPLICIT_QUALITY)?.[1]):null;
}
const QUALITY_RANK={'HD':1,'720P':2,'1080P':3,'1440P':4,'4K':5};

/**
 * Only current-session decoded dimensions are measured, and only when caller
 * expressly passes them. Stream declarations must carry the new source-marked
 * token; historic labels/provider names/specs are no evidence.
 */
export function sourceQualityEvidence(stream,currentDecoded=null){
  const width=currentDecoded?.width,height=currentDecoded?.height;
  if(Number.isSafeInteger(width)&&Number.isSafeInteger(height)&&width>0&&height>0){
    return {state:'verified',label:`${width}×${height}`,resolution:null,hd:Math.min(width,height)>=720};
  }
  const quality=typeof stream==='string'?stream:stream?.quality;
  const resolution=explicitDeclaredQuality(quality);
  return resolution
    ? {state:'source_declared',label:`标称${resolution}`,resolution,hd:true}
    : {state:'unknown',label:'未验证',resolution:null,hd:false};
}
export function formatSourceQuality(stream,currentDecoded=null){return sourceQualityEvidence(stream,currentDecoded).label;}

/**
 * Catalog filtering accepts an explicit source declaration, not playback-proof.
 * A general media title, origin/provider name, implicit aggregate badge,
 * duration, rating or absence of low-quality keywords proves nothing.
 */
export function classifyResourceEvidence(card){
  // The MacCMS raw remarks are retained in runtime. Explicit source-marked
  // tokens can also arrive in quality or badges. Legacy inferred bare badges
  // are ignored; "共 N 集" is inventory count, not a completed series.
  const runtime=normalizedText(card?.runtime),episodeLabel=normalizedText(card?.episodeLabel);
  const cardQuality=normalizedText(card?.quality);
  const badges=Array.isArray(card?.badges)?card.badges.map(normalizedText).filter(Boolean):[];
  const declared=[explicitDeclaredQuality(runtime,true),explicitDeclaredQuality(episodeLabel,true),
    explicitDeclaredQuality(cardQuality),...badges.map(value=>explicitDeclaredQuality(value))].filter(Boolean);
  declared.sort((a,b)=>QUALITY_RANK[b]-QUALITY_RANK[a]);
  const lowQuality=[runtime,episodeLabel,cardQuality,...badges].some(value=>LOW_QUALITY.test(value));
  const quality=declared.length&&!lowQuality?sourceQualityEvidence('标称'+declared[0]):sourceQualityEvidence('');
  const complete=[runtime,episodeLabel].some(value=>COMPLETE.test(value));
  return {quality,lowQuality,isHdClean:quality.hd&&!lowQuality,
    completion:complete?'source_declared':'unknown',isCompleted:complete};
}
