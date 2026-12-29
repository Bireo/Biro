#!/usr/bin/env python3
"""Stage only lockfile-declared public crates.io archives+metadata on the project volume. No downloads."""
import argparse,hashlib,json,os,pathlib,shutil,sys,tomllib
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage

def entry(name):
    if len(name)==1:return pathlib.Path('1')/name
    if len(name)==2:return pathlib.Path('2')/name
    if len(name)==3:return pathlib.Path('3')/name[0]/name
    return pathlib.Path(name[:2])/name[2:4]/name

def main():
    storage=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--from-home',type=pathlib.Path,default=pathlib.Path(os.getenv('CARGO_HOME',pathlib.Path.home()/'.cargo')),
                   help='existing Cargo cache to read; no source configs, credentials, binaries, or private registries are copied')
    args=p.parse_args();src=args.from_home.resolve();dest=storage/'cargo-home'
    if src==dest:raise SystemExit('Source and destination caches must be distinct')
    locked=tomllib.loads((ROOT/'Cargo.lock').read_text(encoding='utf8'))['package']
    crates=[v for v in locked if v.get('source')=='registry+https://github.com/rust-lang/crates.io-index']
    index_ids=[d.name for d in (src/'registry/cache').glob('index.crates.io-*') if d.is_dir() and (src/'registry/index'/d.name/'.cache').is_dir()]
    if len(index_ids)!=1:raise SystemExit('Need one matching local official crates.io index+cache')
    idx=index_ids[0];copied=0;size=0;seen=set()
    def stage(f,out,expected=None):
        nonlocal copied,size
        if out in seen:return
        seen.add(out)
        data=f.read_bytes();h=hashlib.sha256(data).hexdigest()
        if expected is not None and h!=expected:raise RuntimeError('Archive checksum does not match Cargo.lock: '+f.name)
        if out.exists():
            if hashlib.sha256(out.read_bytes()).hexdigest()!=h:raise RuntimeError('Existing destination differs; refusing overwrite: '+out.name)
            return
        out.parent.mkdir(parents=True,exist_ok=True)
        with out.open('xb') as fp:fp.write(data)
        copied+=1;size+=len(data)
    stage(src/'registry/index'/idx/'config.json',dest/'registry/index'/idx/'config.json')
    for v in crates:
        n=v['name'];vname=v['version'];key=n+'-'+vname+'.crate'
        stage(src/'registry/cache'/idx/key,dest/'registry/cache'/idx/key,v['checksum'])
        meta=pathlib.Path('registry/index')/idx/'.cache'/entry(n)
        stage(src/meta,dest/meta)
    print(json.dumps({'locked_public_registry_packages':len(crates),'staged_new_files':copied,'staged_bytes':size,
                      'destination':str(dest),'credentials_copied':False,'network_used':False},ensure_ascii=True))
if __name__=='__main__':main()
