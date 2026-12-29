#!/usr/bin/env python3
"""Run from the patched repository root: python3 scripts/test_webdav_favorites.py /path/to/cinema-server
Requires Node, Python 3, and the built server. Uses temporary profiles and a loopback-only mock DAV host.
"""
import pathlib,sys,os,subprocess,urllib.request,contextlib,json,http.server,threading,tempfile
from concurrent.futures import ThreadPoolExecutor
if len(sys.argv) != 2:raise SystemExit(__doc__)
binary=pathlib.Path(sys.argv[1]).resolve(strict=True)
w='apps/cinema_web/'
a=w+'app.js'
def read(f):return pathlib.Path(f).read_text(encoding='utf-8-sig')
folder=tempfile.TemporaryDirectory()
root=pathlib.Path(folder.name)
env=dict(os.environ,HOME=folder.name,APPDATA=folder.name,XDG_DATA_HOME=folder.name,XDG_CONFIG_HOME=folder.name,CINEMA_WEB_ROOT=str(pathlib.Path(w).resolve()),CINEMA_PORT='0',HTTP_PROXY='http://127.0.0.1:1',HTTPS_PROXY='http://127.0.0.1:1',ALL_PROXY='http://127.0.0.1:1',NO_PROXY='127.0.0.1,localhost')
opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
@contextlib.contextmanager
def server():
 global url
 proc=subprocess.Popen([str(binary)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
 try:
  for line in proc.stdout:
   if b'CINEMA_WEB_READY' in line:
    url=line.decode().split()[-1]
    break
  else:raise RuntimeError('Not running')
  yield
 finally:
  proc.terminate();proc.wait(timeout=5)
def api(route,data=None):
 req=urllib.request.Request(url+'/api/'+route,data=None if data is None else json.dumps(data).encode(),headers={'Content-Type':'application/json'})
 with opener.open(req,timeout=6) as reply:
  d=json.load(reply);assert d.get('ok',True),d;return d
key='/dav/biro-user-state.json'
files={};conflict=False;pause=False;ready=threading.Event();resume=threading.Event()
etag=0; failed=[]; validator='strong'
class Dav(http.server.BaseHTTPRequestHandler):
 def log_message(self,*a):pass
 def handle_req(self):
  global etag,conflict,pause
  is_snap=self.path==key
  status=200
  if self.command=='PUT':
   data=self.rfile.read(int(self.headers['Content-Length']))
   if is_snap:
    if pause:pause=False;ready.set();resume.wait(4)
    if key not in files:
     if self.headers.get('If-None-Match')!='*':failed.append('no create condition')
    elif self.headers.get('If-Match')!=f'"{etag}"':failed.append('no update condition')
    if conflict:
     conflict=False;status=412
     snap=json.loads(files[key]);snap['favorites'].append({'id':'parallel'});files[key]=json.dumps(snap).encode()
    etag+=1
   if status==200:files[self.path]=data
  data=files.get(self.path,b'') if self.command=='GET' else b''
  self.send_response(404 if self.command=='GET' and not data else status)
  if is_snap and self.command=='GET' and data and validator!='none':
   if validator=='list':self.send_header('ETag','"a", "b"')
   elif validator=='space':self.send_header('ETag','"a b"')
   elif validator=='multiple':
    self.send_header('ETag',f'"{etag}"');self.send_header('ETag','"other"')
   else:self.send_header('ETag',('W/' if validator=='weak' else '')+f'"{etag}"')
  self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
 do_MKCOL=do_PUT=do_GET=do_OPTIONS=handle_req
@contextlib.contextmanager
def device(name):
 env.update(CINEMA_DATA_DIR=folder.name+'/'+name,LOCALAPPDATA=folder.name+'/profile'+name)
 with server():yield
def change(id,add):
 return api('user-state',dict(favorite_change=dict(id=id,item={'id':id} if add else None)))['state']
def ids(state):return sorted(i['id'] for i in state['favorites'])
def sync():return ids(api('sync/run',cfg)['state'])
with http.server.HTTPServer(('127.0.0.1',0),Dav) as dav:
 threading.Thread(target=dav.serve_forever,daemon=True).start()
 cfg=dict(webdav_url='http://127.0.0.1:'+str(dav.server_port)+'/dav')
 with device('A'):
  api('user-state',{'favorites':[{'id':'x'}],'replace':True})
  assert sync()==['x']
 with device('B'):
  assert sync()==['x']
  change('b',True)
 with device('A'):
  api('user-state',{'favorites':[],'replace_favorites':True})
  assert sync()==[]
  backup=api('user-state/export')['backup']
  assert backup['favoriteVersions']['x']['deleted']
 with device('B'):
  assert sync()==['b']
  assert ids(api('user-state',dict(favorites=[{'id':'x'}],continueWatching=[dict(id='x',updatedAt=123,positionSec=43)]))['state'])==['b']
  assert sync()==['b']
  change('x',True)
  assert sync()==['b','x']
 with device('A'):
  assert sync()==['b','x']
  assert ids(api('user-state/import',{'backup':backup})['state'])==['b','x']
  change('x',False)
  conflict=True
  assert sync()==['b','parallel']
  print('OK 2 devices, deletes, offline new favorite, legacy stale writer, explicit readd, older backup, ETag conflict')
  pause=True
  with ThreadPoolExecutor(4) as pool:
   f=pool.submit(sync);assert ready.wait(3)
   change('b',False)
   resume.set();assert f.result()==['parallel']
   assert ids(json.loads(files[key]))==['parallel']
   list(pool.map(lambda i:change('q'+str(i),True),range(10)))
   assert len(sync())==11
  print('OK delete during PUT, concurrent favorite clicks')
  for validator in ('none','weak','list','space','multiple'):
   before=files[key];before_etag=etag
   try: sync();raise RuntimeError('accepted DAV without strong ETag')
   except AssertionError as e:assert 'ETag' in str(e)
   assert files[key]==before and etag==before_etag
  validator='strong'
  print('OK weak/absent/malformed-list/space/multiple ETag: no overwrite')
  files[key]=b'{broken'
  try: sync();raise RuntimeError('accepted invalid json')
  except AssertionError as e:assert '快照' in str(e)
  assert files[key]==b'{broken' and not failed,failed
  print('OK corrupt snapshot not overwritten')
 dav.shutdown()
env.update(CINEMA_DATA_DIR=folder.name+'/front',LOCALAPPDATA=folder.name+'/profile')
with server():
 js=read(a)
 excerpt=js[js.index('function isFavorited('):js.index('function ensureTasteShape(')]
 # Include actual production helper dependencies; no mocked replacements.
 ai_helpers=js[js.index('const cardCache = new Map();'):js.index('function renderPosterCard(')]
 test=r"""
import assert from 'node:assert/strict';
const listeners={}, window={addEventListener:(key,f)=>listeners[key]=f};
const state={view:'detail',favorites:[],player:{},continueWatching:[{id:'x',updatedAt:1234}],taste:{},syncConfig:{}};
const isStaticWebRuntime=()=>false,isPlayerWindow=()=>false,$=()=>null,$$=()=>[],recordTasteSignal=()=>{},showToast=(m)=>console.log(m),saveLocalJson=()=>{};
const apiGet=async path=>(await fetch(BASE+path)).json();
const apiPost=async(path,body)=>(await fetch(BASE+path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})).json();
"""+"const {keepMigrationHistory}=await import("+json.dumps(pathlib.Path(w+"migration-ui.js").resolve().as_uri())+");\n"+ai_helpers+excerpt+r"""
const card={id:'x',title:'Test'};
for(let i=0;i<3;i++)toggleFavorite(card);
await favoriteWrites;await refreshFavorites();assert.equal(isFavorited('x'),true);
toggleFavorite(card);await favoriteWrites;
state.favorites=[card];await schedulePersistUserState(true);
await loadPersistedUserState({rerender:false});assert.equal(state.favorites.length,0);
assert.equal((await apiGet('/api/user-state')).state.continueWatching[0].id,'x');
await apiPost('/api/user-state',{favorite_change:{id:'other',item:{id:'other'}}});
listeners.storage({key:'cinema_fav_v2'});await new Promise(r=>setTimeout(r,120));assert.equal(isFavorited('other'),true);
toggleFavorite(card);await favoriteWrites;await refreshFavorites();assert.equal(state.favorites.length,2);
assert.equal(state.favorites.find(x=>x.id==='x').ai_short,undefined);
const aiCard={id:'ai-short:fixture',kind:'series',title:'Test',ai_short:{status:'source_declared',category:'comic',confidence:'strong',evidence:[{label:'synthetic metadata'}]}};
toggleFavorite(aiCard);await favoriteWrites;await refreshFavorites();
assert.deepEqual(state.favorites.find(x=>x.id===aiCard.id).ai_short,{status:'source_declared',category:'comic'});
assert.equal(state.favorites.find(x=>x.id==='x').ai_short,undefined);
assert.equal(state.favorites.length,3);
toggleFavorite(aiCard);await favoriteWrites;await refreshFavorites();
assert.equal(state.favorites.some(x=>x.id===aiCard.id),false);
assert.equal(isFavorited('x'),true);assert.equal(isFavorited('other'),true);assert.equal(state.favorites.length,2);
console.log('JS + Rust OK rapid toggles, startup, stale progress, cross-window callback, re-add; AI marker remains independent of ordinary same-title favorite');
"""
 print(subprocess.check_output(['node','--input-type=module'],input=('const BASE='+json.dumps(url)+';\n'+test).encode()).decode())
folder.cleanup()
