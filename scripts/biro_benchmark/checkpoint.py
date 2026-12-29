#!/usr/bin/env python3
"""Create a local, replay-checked snapshot of this project's changed source and synthetic evidence only."""
import argparse,hashlib,json,os,pathlib,shutil,subprocess,sys,tempfile,time
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage
from verify import fingerprint
def sha(data):return hashlib.sha256(data).hexdigest()
def main():
    storage=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--report',type=pathlib.Path,required=True);p.add_argument('--logs',type=pathlib.Path,required=True);p.add_argument('--label',choices=['player','player-ai-search'],default='player')
    a=p.parse_args();reports=(storage/'reports').resolve();logroot=(storage/'temp').resolve();logdir=a.logs.resolve(strict=True)
    if a.report.resolve().parent!=reports or logdir.parent!=logroot or not logdir.name.startswith('biro-verification-logs-'):p.error('Expected this project verification files only')
    summary=json.loads(a.report.read_text(encoding='utf8'));live=fingerprint()
    if not summary['stable_sources'] or summary['source_after']!=live:raise SystemExit('Source not identical to reported stable gate; no checkpoint created')
    dest=storage.parent/'checkpoint'/(a.label+'-'+time.strftime('%Y%m%d-%H%M%SZ',time.gmtime()));dest.mkdir(parents=True,exist_ok=False)
    def git(*args):return subprocess.check_output(['git',*args],cwd=ROOT,stderr=subprocess.DEVNULL)
    def splitnul(data):return sorted(k for k in data.decode('utf8').split('\0') if k)
    tracked=splitnul(git('diff','--name-only','-z','HEAD','--'));untracked=splitnul(git('ls-files','--others','--exclude-standard','-z'))
    def allowed(n):
        p=pathlib.PurePosixPath(n)
        if p.is_absolute() or '..' in p.parts:return False
        if n in {'README.md','Cargo.toml','Cargo.lock'}:return True
        if n.startswith('scripts/biro_benchmark/evidence/'):return p.suffix in {'.json','.md'} and len(p.parts)==4
        if n.startswith('scripts/biro_benchmark/'):return p.suffix in {'.js','.py','.md'} and len(p.parts)==3
        if n.startswith('scripts/ai_short_acceptance/'):
            return p.suffix in {'.py','.json','.md'} and len(p.parts)==3
        if n.startswith('scripts/test_'):return p.suffix in {'.mjs','.py'} and len(p.parts)==2
        if n.startswith('apps/cinema_web/'):return p.suffix in {'.js','.mjs','.css','.html'}
        if n.startswith('crates/'):return p.suffix in {'.rs','.vpy','.wgsl','.glsl'} or p.name=='Cargo.toml'
        if n.startswith('mobile/'):return p.suffix in {'.kt','.swift','.kts'}
        if n.startswith('docs/'):return p.suffix=='.md'
        return False
    omitted=[n for n in tracked+untracked if not allowed(n)]
    if omitted:raise SystemExit('Unclassified changed files; stop and inspect names: '+repr(omitted))
    patch=git('diff','--no-ext-diff','--no-textconv','--binary','--full-index','HEAD','--',*tracked)
    (dest/'tracked-source.patch').write_bytes(patch);head=git('rev-parse','HEAD').decode().strip()
    m={'created_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'head':head,'tracked_patch_sha256':sha(patch),
       'reported_gate_ok':summary['ok'],'source_fingerprint':live,'tracked':{},'untracked':{},'evidence':{},
       'data_scope':'source changes plus synthetic test results only. No account, database, real media, pack, or device profile.'}
    def workbytes(n):
        f=ROOT/n
        if f.is_symlink() or (f.exists() and f.resolve().parent!=(ROOT/n).parent.resolve()):raise RuntimeError('Unexpected link: '+n)
        return f.read_bytes() if f.is_file() else None
    def nl(data):return data.replace(b'\r\n',b'\n')
    with tempfile.TemporaryDirectory(prefix='biro-checkpoint-replay-') as scratch:
        tree=pathlib.Path(scratch)
        for n in tracked:
            q=tree/n
            try:base=git('show',head+':'+n)
            except subprocess.CalledProcessError:base=None
            if base is not None:q.parent.mkdir(parents=True,exist_ok=True);q.write_bytes(base)
            b=workbytes(n);m['tracked'][n]={'head_sha256':sha(base) if base is not None else None,'worktree_sha256':sha(b) if b is not None else None,
                                           'lf_sha256':sha(nl(b)) if b is not None else None}
        if tracked:
            for args in (['--check'],[]):
                subprocess.run(['git','-c','core.autocrlf=false','apply','--binary','--whitespace=nowarn',*args,str(dest/'tracked-source.patch')],cwd=tree,check=True)
        for n in tracked:
            q=tree/n;restored=q.read_bytes() if q.is_file() else None
            if (sha(nl(restored)) if restored is not None else None)!=m['tracked'][n]['lf_sha256']:raise RuntimeError('Patch replay mismatch: '+n)
    for n in untracked:
        b=workbytes(n)
        if b is None:raise RuntimeError('Disappeared '+n)
        q=dest/'new-source'/n;q.parent.mkdir(parents=True,exist_ok=True);q.write_bytes(b)
        if sha(q.read_bytes())!=sha(b):raise RuntimeError('Byte copy mismatch '+n)
        m['untracked'][n]=sha(b)
    out=dest/'verification';out.mkdir()
    for f in sorted(logdir.iterdir()):
        if not f.is_file() or f.suffix not in {'.log','.json'} or f.stat().st_size>5*1024*1024:continue
        b=f.read_bytes();(out/f.name).write_bytes(b);m['evidence'][f.name]=sha(b)
    b=a.report.read_bytes();(out/'gate-summary.json').write_bytes(b);m['evidence']['gate-summary.json']=sha(b)
    if fingerprint()!=live:raise RuntimeError('Source changed while creating checkpoint; not verified')
    m['replay_verified']=True
    (dest/'manifest.json').write_text(json.dumps(m,indent=2,ensure_ascii=True),encoding='utf8')
    (dest/'RESTORE.txt').write_text('Verified player checkpoint only. Do not overwrite a dirty checkout.\n'
        '1. Use a separate clean copy at the HEAD in manifest.json.\n2. Run git apply --check tracked-source.patch, then git apply tracked-source.patch.\n'
        '3. Copy the contents of new-source/ into that separate copy, preserving paths.\n4. Verify file hashes from manifest.json; text may use OS-native line endings (lf_sha256 is portable).\n'
        'No build, push, production data, credentials, cache, or installed packages are part of the snapshot. See verification/gate-summary.json for nonpassing gates.\n',encoding='utf8')
    print(json.dumps({'checkpoint':str(dest),'tracked':len(tracked),'new':len(untracked),'evidence':len(m['evidence']),'verified':True,'manifest_sha256':sha((dest/'manifest.json').read_bytes())},ensure_ascii=True))
if __name__=='__main__':main()
