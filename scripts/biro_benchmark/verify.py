#!/usr/bin/env python3
"""Windows Biro integration runner. Quick by default. --full explicitly enables offline Rust compilation."""
import argparse, hashlib, json, os, pathlib, re, subprocess, sys, tempfile, time
from collections import Counter
sys.dont_write_bytecode=True
from run import configure_bench_storage, ROOT, HERE, NO_WINDOW


def fingerprint():
    # Hash source bytes only. Report no file bodies, private folder names, local settings, or git remotes.
    cmd=['git','ls-files','-z','--cached','--others','--exclude-standard','--','Cargo.toml','Cargo.lock','crates/','apps/cinema_web/','mobile/','scripts/*.mjs','scripts/*.py','scripts/ai_short_acceptance/']
    names=subprocess.check_output(cmd,cwd=ROOT).decode('utf8').split('\0')
    h=hashlib.sha256(); count=0
    for name in sorted(set(names)):
        p=ROOT/name
        if not name or not p.is_file() or name.startswith('scripts/biro_benchmark/'):continue
        if p.suffix.lower() not in {'.toml','.lock','.rs','.js','.mjs','.json','.css','.html','.py','.kt','.swift','.xml','.kts','.gradle','.wgsl','.vert','.frag','.vpy'}:continue
        count+=1;h.update(name.encode('utf8')+b'\0');h.update(hashlib.sha256(p.read_bytes()).digest())
    return {'sha256':h.hexdigest(),'file_count':count}


def main():
    storage=configure_bench_storage()
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--full',action='store_true',help='also build/test local Rust workspace and run all loopback and browser gates')
    parser.add_argument('--critical',action='store_true',help='build/test Rust and run critical real HTTP/security gates; longer UI/GPU gates explicitly pending')
    parser.add_argument('--target',type=pathlib.Path,help='optional existing cargo cache outside checkout; defaults to system temp/biro-verification-cargo')
    parser.add_argument('--jobs',type=int,default=4)
    parser.add_argument('--out',type=pathlib.Path,help='JSON result; must not exist. Detailed logs saved under system temp.')
    opt=parser.parse_args()
    if opt.out and opt.out.exists():parser.error('Specify new --out')
    if not 1<=opt.jobs<=16:parser.error('Use 1..16 jobs')
    target=(opt.target or storage/'cargo-target').resolve()
    if target==ROOT or ROOT in target.parents or (os.name=='nt' and target.drive.lower()!=ROOT.drive.lower()):parser.error('--target must be outside checkout on the same volume')
    # An installed toolchain is read only. Direct binaries avoid rustup shim state updates.
    rust_bin=os.environ.get('BIRO_RUST_BIN')
    if not rust_bin and os.name=='nt':
        candidates=[z/'bin' for z in (pathlib.Path.home()/'.rustup/toolchains').glob('*-pc-windows-msvc') if (z/'bin/cargo.exe').is_file()]
        if len(candidates)==1:rust_bin=str(candidates[0])
    ext='.exe' if os.name=='nt' else ''
    command=lambda n:str(pathlib.Path(rust_bin)/(n+ext)) if rust_bin and n in ('cargo','rustc','rustdoc') else n
    logs=pathlib.Path(tempfile.mkdtemp(prefix='biro-verification-logs-'))
    report={'schema':1,'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'build_requested':opt.full or opt.critical,'critical_only':bool(opt.critical and not opt.full),
            'source_before':fingerprint(),'steps':[],'tools':{}}
    for name in ['git','node','cargo','rustc']:
        try:report['tools'][name]=subprocess.check_output([command(name),'--version'],cwd=ROOT,creationflags=NO_WINDOW).decode().strip()
        except Exception:report['tools'][name]=None
    report['tools']['python']=sys.version.split()[0]
    def step(label,args,env,timeout):
        print('START '+label,flush=True); started=time.monotonic();log=logs/(label+'.log');item={'name':label}
        try:
            with log.open('wb') as stream:
                code=subprocess.run([str(a) for a in args],cwd=ROOT,env=env,stdout=stream,stderr=subprocess.STDOUT,
                                    creationflags=NO_WINDOW,timeout=timeout).returncode
            item['exit_code']=code
        except (OSError,subprocess.TimeoutExpired) as e:item['error']=type(e).__name__;code=1
        item['seconds']=round(time.monotonic()-started,3)
        raw=log.read_text(encoding='utf8',errors='replace') if log.exists() else ''
        if label=='rust-workspace':
            counts=Counter()
            for ok,fail,skip in re.findall(r'test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;',raw):
                counts.update(passed=int(ok),failed=int(fail),ignored=int(skip))
            item['reported_test_counts']=dict(counts)
        item['log_sha256']=hashlib.sha256(log.read_bytes()).hexdigest() if log.exists() else None
        report['steps'].append(item);print(f"END {label} exit={code}, {item['seconds']} s",flush=True)
        return code==0
    with tempfile.TemporaryDirectory(prefix='biro-verification-profile-') as d:
        env=dict(os.environ,LOCALAPPDATA=d,APPDATA=d,USERPROFILE=d,HOME=d,BIRO_TEST_TEMP=d,BIRO_TEST_TMPDIR=d,NODE_DISABLE_COMPILE_CACHE='1',XDG_DATA_HOME=d,XDG_CONFIG_HOME=d,
                 NO_PROXY='127.0.0.1,localhost',HTTP_PROXY='http://127.0.0.1:1',HTTPS_PROXY='http://127.0.0.1:1',ALL_PROXY='http://127.0.0.1:1',
                 CARGO_TARGET_DIR=str(target),CARGO_HOME=str(storage/'cargo-home'),CARGO_INCREMENTAL='0',CARGO_PROFILE_TEST_DEBUG='0',CARGO_PROFILE_DEV_DEBUG='0',
                 PYTHONDONTWRITEBYTECODE='1',CARGO_NET_OFFLINE='true')
        # Cargo config/cache stays in the existing Rust toolchain. The storage_config unit test
        # requires CINEMA_DATA_DIR to be unset. Subprocess API E2Es set fresh temp dirs themselves.
        env.pop('CINEMA_DATA_DIR',None)
        if rust_bin:env.update(RUSTC=command('rustc'),RUSTDOC=command('rustdoc'))
        if os.name!='nt':
            userhome=pathlib.Path.home()
            env.setdefault('CARGO_HOME',str(userhome/'.cargo'));env.setdefault('RUSTUP_HOME',str(userhome/'.rustup'))
            env['HOME']=d
        step('git-whitespace',['git','diff','--check'],env,30)
        step('fixture-http',[sys.executable,HERE/'run.py','--fixture-only'],env,45)
        for module in sorted((ROOT/'apps/cinema_web').glob('*.js')):
            step('syntax-'+module.stem,['node','--check',module],env,15)
        for module in (HERE/'probe.js', HERE/'gpu_probe.js', HERE/'purify_probe.js'):
            step('syntax-'+module.stem,['node','--check',module],env,15)
        for p in sorted((ROOT/'scripts').glob('test_*.mjs')):
            # Explicit source whitelist: don't run arbitrary new scripts just because the name looks like a test.
            if p.name in {'test_player_quality.mjs','test_platform_runtime.mjs','test_gpu_frame_scheduler.mjs','test_playback_session.mjs','test_player_runtime_ui.mjs','test_ai_short_ui.mjs','test_ai_short_native_nav.mjs','test_search_suggest.mjs','test_player_loading_ui.mjs','test_player_episode_groups.mjs','test_source_evidence_ui.mjs'}:
                step(p.stem,['node',p],env,90)
        vpy=ROOT/'scripts/test_enhancement_vpy.py'
        if vpy.is_file():step('enhancement-vpy-fixture',[sys.executable,vpy],env,30)
        if opt.full:
            edge=pathlib.Path(os.environ.get('ProgramFiles(x86)',''))/'Microsoft/Edge/Application/msedge.exe'
            if edge.is_file():env.setdefault('BIRO_TEST_BROWSER',str(edge))
            for p in ['test_search_suggest_ui_browser.py','test_ai_short_source_ui_browser.py']:
                if (ROOT/'scripts'/p).is_file():step(pathlib.Path(p).stem,[sys.executable,ROOT/'scripts'/p],env,120)
            step('ui-viewport-browser',[sys.executable,ROOT/'scripts/test_player_runtime_ui_browser.py'],env,90)
            step('gpu-browser',[sys.executable,HERE/'gpu_smoke.py','--neural','--purify','--out',logs/'gpu.json'],env,90)
        if opt.full or opt.critical:
            rust_args=[command('cargo'),'test','--workspace','--no-fail-fast','--locked','--offline','-j',str(opt.jobs)]
            # Legacy checkouts may contain tests that read personal upload directories without opt-in.
            # Never run them in an unattended benchmark; known defaults may change between revisions.
            ocr=(ROOT/'crates/cinema-server/src/ocr_purify.rs').read_text(encoding='utf8')
            if '.user_uploaded' in ocr:
                names=['live_winrt_ocr_0839_bright_table_3line_and_0003_clean_license',
                       'live_winrt_ocr_real_gambling_watermark_image','stress_test_16_concurrent_winrt_ocr_requests_and_crop_reverify']
                rust_args.append('--')
                for item in names:rust_args+=['--skip',item]
                report['legacy_personal_fixture_cases_excluded']=names
            step('rust-workspace',rust_args,env,1800)
            built=step('build-cinema-server',[command('cargo'),'build','--locked','--offline','-p','cinema-server','--bin','cinema-server','-j',str(opt.jobs)],env,1800)
            if built:
                binary=target/'debug'/('cinema-server.exe' if os.name=='nt' else 'cinema-server')
                for label,c,timeout in [
                    ('episode-cast-auth-api',[sys.executable,HERE/'api_contract.py',binary,'--out',logs/'api-contract.json'],90),
                    ('range-real-api',[sys.executable,HERE/'run.py','--fixture-only','--server',binary,'--out',logs/'range.json'],90),
                    ('episode-webdav-real-api',[sys.executable,HERE/'dav_episode.py',binary,'--out',logs/'episode-dav.json'],180),
                    ('webdav-real-api',[sys.executable,ROOT/'scripts/test_webdav_favorites.py',binary],150),
                    ('biro-window-real-ui',[sys.executable,HERE/'ui_smoke.py',binary,'--out',logs/'window.json'],90),
                    ('media-boundary',[sys.executable,HERE/'media_boundary.py',binary,'--out',logs/'media-boundary.json'],120),
                    ('playback-transport',[sys.executable,HERE/'playback_transport.py',binary,'--out',logs/'playback-transport.json','--require-source-authorization','--require-hls-classification','--require-timeout','--timeout-budget','20'],150),
                    ('ai-shared-real-browser',[sys.executable,HERE/'ai_shared_catalog_real.py',binary,'--out',logs/'ai-shared.json','--screenshots',logs/'ai-screenshots'],300),
                    ('all-pages-real-browser',[sys.executable,HERE/'all_pages_smoke.py',binary,'--out',logs/'all-pages.json'],260),
                    ('skeleton-delay-real',[sys.executable,HERE/'skeleton_delay_real.py',binary,'--out',logs/'skeleton-delay.json'],260),
                    ('player-loading-real',[sys.executable,ROOT/'scripts/test_player_loading_real.py','--binary',binary,'--out',logs/'player-loading','--slow'],360),
                    ('ai-unified-sources',[sys.executable,HERE/'ai_unified_sources_test.py',binary,'--out',logs/'ai-unified.json'],110),
                    ('ai-source-resilience',[sys.executable,HERE/'ai_source_resilience.py',binary,'--out',logs/'ai-resilience.json'],220),
                    ('resource-core',[sys.executable,HERE/'resource_core_gate.py',binary,'--strict','--out',logs/'resource-core.json'],240),
                    ('resource-adapters',[sys.executable,HERE/'resource_adapter_smoke.py',binary,'--out',logs/'resource-adapters.json'],120),
                    ('aspect-episode-real',[sys.executable,HERE/'aspect_episode_real.py',binary,'--out',logs/'aspect-episode.json','--screenshots',logs/'aspect-episode-screenshots'],360),
                    ('mobile-touch-real',[sys.executable,ROOT/'scripts/test_mobile_player_touch_real.py','--binary',binary,'--out',logs/'mobile-touch-real'],240),
                    ('mobile-source-lines-real',[sys.executable,ROOT/'scripts/test_mobile_source_lines_browser.py','--out',logs/'mobile-source-lines-real'],120),
                    ('source-management-real',[sys.executable,ROOT/'scripts/test_source_management_real.py','--binary',binary,'--out',logs/'source-management-real'],180)
                ]:
                    if opt.critical and not opt.full and label in ('ai-shared-real-browser','all-pages-real-browser','skeleton-delay-real','player-loading-real','aspect-episode-real','mobile-touch-real','mobile-source-lines-real','source-management-real'):continue
                    step(label,c,env,timeout)
    report['source_after']=fingerprint();report['stable_sources']=report['source_before']==report['source_after']
    report['ok']=all(s.get('exit_code')==0 for s in report['steps']) and report['stable_sources']
    out=opt.out or logs/'summary.json'
    with out.open('x',encoding='utf8') as fp:json.dump(report,fp,indent=2)
    print(json.dumps({'report':str(out),'logs':str(logs),'ok':report['ok'],'stable_sources':report['stable_sources']},ensure_ascii=True))
    return 0 if report['ok'] else 1

if __name__=='__main__':raise SystemExit(main())
