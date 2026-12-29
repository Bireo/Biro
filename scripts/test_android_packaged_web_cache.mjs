import assert from 'node:assert/strict';
import {readFile,stat} from 'node:fs/promises';
import {dirname,join,posix,resolve,relative} from 'node:path';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
const root=resolve(dirname(fileURLToPath(import.meta.url)),'..');
const web=resolve(process.argv[2]||join(root,'apps/cinema_web'));
const helper=resolve(process.argv[3]||join(root,'mobile/android/app/src/main/java/io/biro/cinema/BiroPackagedWebCache.java'));
const java=await readFile(helper,'utf8');
const required=[...java.match(/String\[\] REQUIRED = \{([\s\S]*?)\};/)[1].matchAll(/"([^"]+)"/g)].map(x=>x[1]);
const html=await readFile(join(web,'index.html'),'utf8');
const pending=[...html.matchAll(/(?:src|href)=["']\.\/assets\/([^"']+\.(?:js|css))["']/g)].map(x=>x[1]);
const reachable=new Set(['index.html']);
async function queue(rel,specifier) {
  const name=posix.normalize(posix.join(posix.dirname(rel),specifier));
  assert(!name.startsWith('../')&&!posix.isAbsolute(name),'asset escaped packaged UI directory');
  if(!reachable.has(name))pending.push(name);
}
while(pending.length){
 const rel=pending.pop();if(reachable.has(rel))continue;reachable.add(rel);
 const path=join(web,rel),source=await readFile(path,'utf8');
 assert(relative(web,path).split(/[\\/]/)[0]!=='..');
 if(rel.endsWith('.js')){
   for(const m of source.matchAll(/(?:\bfrom\s*|\bimport\s*)["'](\.\/[^"']+\.js)["']/g))await queue(rel,m[1]);
   for(const m of source.matchAll(/\bimport\s*\(\s*["'](\.\/[^"']+\.js)["']\s*\)/g))await queue(rel,m[1]);
 }else if(rel.endsWith('.css')){
   for(const m of source.matchAll(/@import\s+(?:url\(\s*)?["'](\.\/[^"']+\.css)["']/g))await queue(rel,m[1]);
 }
}
test('Android cache critical set equals actual packaged entry static module/script/styles closure',()=>{
 assert.equal(required.length,new Set(required).size);
 assert.deepEqual([...required].sort(),[...reachable].sort());
 assert(required.includes('player-extras.js')&&required.includes('authorized-hls-time-map.js')&&required.includes('vendor/hls.min.js')&&required.includes('player-purify-compat-route.js'));
});
test('nested cache assets are canonical verified and warm marker remains small',async()=>{
 assert.match(java,/f\.getCanonicalFile\(\)\.equals\(f\.getAbsoluteFile\(\)\)/);
 let bytes=0, marker='1.0.16@apk:99999999999999999999';
 for(const name of required){const sz=(await stat(join(web,name))).size;assert(sz>0);bytes+=sz;marker+='\n'+name+':'+sz+':'+('0'.repeat(64));}
 assert(Buffer.byteLength(marker,'utf8')<=4096,'critical cache completeness marker length bound exceeded');
 console.log('critical closure files='+required.length+' bytes='+bytes+' marker_bytes='+Buffer.byteLength(marker,'utf8'));
});
