/** Pure candidate. Not wired into production: accept exact current-token response only. */
const EPS=0.002, MAX_SEC=60*60*24*7;
const same=(a,b)=>Math.abs(a-b)<=EPS;
const time=(n)=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=MAX_SEC;
export function readAuthorizedHlsTimeMap(header,{expectedGeneration,responseGeneration,expectedToken,responseToken,consent,engine}={}){
 if(consent!==true || engine!=='hlsjs' || !expectedToken || expectedToken!==responseToken || !Number.isSafeInteger(expectedGeneration) || expectedGeneration!==responseGeneration || typeof header!=='string'||header.length>4096)return null;
 let value;try{value=JSON.parse(header)}catch{return null}
 const original=value?.original_duration_sec, playback=value?.playback_duration_sec, rows=value?.retained;
 if(!time(original)||!time(playback)||original<=0||playback<=0||playback>original+EPS||!Array.isArray(rows)||!rows.length||rows.length>16)return null;
 let previousO=0,previousP=0;const out=[];
 for(const r of rows){
  const a=r?.original_start_sec,b=r?.original_end_sec,c=r?.playback_start_sec,d=r?.playback_end_sec;
  if(![a,b,c,d].every(time)||b<=a||d<=c||a<previousO-EPS||!same(c,previousP)||!same(b-a,d-c)||b>original+EPS||d>playback+EPS)return null;
  out.push(Object.freeze({a,b,c,d}));previousO=b;previousP=d;
 }
 if(!same(previousP,playback))return null;
 const originalFromLocal=t=>{
  if(!Number.isFinite(t))return null;
  t=Math.min(playback,Math.max(0,t));
  if(t>=playback)return out.at(-1).b; // actual ended handler may explicitly mark original EOF
  const r=out.find(x=>t<x.d)||out.at(-1);
  return r.a+Math.max(0,t-r.c);
 };
 const localFromOriginal=t=>{
  if(!Number.isFinite(t))return null;
  t=Math.min(original,Math.max(0,t));
  for(const r of out){
   if(t<r.a)return r.c; // seek inside removed interval snaps to next retained
   if(t<r.b)return r.c+(t-r.a);
  }
  return playback;
 };
 return Object.freeze({original,playback,spans:Object.freeze(out),originalFromLocal,localFromOriginal});
}
