#!/usr/bin/env python3
"""Package a new isolated Windows test installer from a verified release binary; never execute it."""
import argparse,hashlib,json,os,pathlib,re,shutil,subprocess,sys,time
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest,NO_WINDOW

def main():
    # Find the existing installed NSIS executable BEFORE configure_bench_storage redirects the
    # process's APPDATA; only its program binary is read/executed, no C: new build caches.
    original_local=pathlib.Path(os.environ.get('LOCALAPPDATA',''))
    defaults=[original_local/'tauri/NSIS/makensis.exe',pathlib.Path(os.environ.get('ProgramFiles(x86)',''))/'NSIS/makensis.exe',
              pathlib.Path(os.environ.get('ProgramFiles',''))/'NSIS/makensis.exe']
    storage=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--binary',required=True,type=pathlib.Path)
    p.add_argument('--out',required=True,type=pathlib.Path);p.add_argument('--makensis',type=pathlib.Path);p.add_argument('--version')
    args=p.parse_args();binary=args.binary.resolve(strict=True);out=args.out.resolve()
    if storage.parent not in out.parents or not out.name.startswith('windows-candidate-'):p.error('Use a unique windows-candidate-* under E:\\Biro-Verification')
    if os.name!='nt' or binary.drive.upper()!=ROOT.drive.upper():p.error('Expected actual same-volume Windows binary')
    exe=args.makensis.resolve(strict=True) if args.makensis else next((x.resolve() for x in defaults if x.is_file()),None)
    if not exe or not exe.is_file():p.error('Existing NSIS executable required')
    version=args.version or re.search(r'(?m)^version\s*=\s*"([^"]+)"',(ROOT/'Cargo.toml').read_text('utf8')).group(1)
    if not re.fullmatch(r'\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?',version):p.error('Invalid version label')
    out.mkdir(exist_ok=False);stage=out/'payload';stage.mkdir()
    name='Biro_'+version+'_x64-isolated-candidate-setup.exe';installer=out/name
    copied={}
    def copy(src,rel):
        dst=stage/rel;dst.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(src,dst);copied[str(rel).replace('\\','/')]=digest(dst.read_bytes())
    copy(binary,pathlib.Path('Biro.exe'))
    webnames=subprocess.check_output(['git','ls-files','-z','--cached','--others','--exclude-standard','--','apps/cinema_web/'],cwd=ROOT).decode().split('\0')
    good={'.js','.mjs','.css','.html','.json','.svg','.png','.jpg','.webp','.jpeg','.ico','.woff','.woff2','.ttf','.txt','.map'}
    for n in sorted(set(webnames)):
        if not n:continue
        s=ROOT/n;rel=pathlib.PurePosixPath(n).relative_to('apps/cinema_web')
        if s.is_file() and not s.is_symlink() and s.suffix.lower() in good:copy(s,pathlib.Path('web')/rel)
    for f in sorted((ROOT/'assets/shaders').glob('*.glsl')):
        if f.is_file() and not f.is_symlink():copy(f,pathlib.Path('assets/shaders')/f.name)
    icon=ROOT/'assets/icons/biro.ico'
    # Candidate installer intentionally installs to a dedicated path, creates no global
    # shortcuts/registry, does not purge user caches, never taskkills other executables,
    # and offers no auto-launch. It is not an upgrade/uninstall test.
    install_default=str(ROOT.anchor)+'Biro-Candidate-'+version
    nsi=out/'candidate.nsi';src=str(stage)
    lines=['Unicode true','!include "MUI2.nsh"',f'Name "Biro {version} isolated candidate"',f'OutFile "{installer}"',
           f'InstallDir "{install_default}"','RequestExecutionLevel user','SetCompressor /SOLID lzma','ShowInstDetails show']
    if icon.is_file():lines+=['!define MUI_ICON "'+str(icon)+'"']
    lines+=['!insertmacro MUI_PAGE_WELCOME','!insertmacro MUI_PAGE_DIRECTORY','!insertmacro MUI_PAGE_INSTFILES','!insertmacro MUI_PAGE_FINISH',
            '!insertmacro MUI_LANGUAGE "SimpChinese"','Section "Biro isolated candidate"',
            'IfFileExists "$INSTDIR\\Biro.exe" 0 +3',
            'MessageBox MB_OK "This candidate will not overwrite an existing Biro installation. Choose a new directory."',
            'Abort','SetOutPath "$INSTDIR"',f'File /r "{src}\\*.*"','SectionEnd']
    nsi.write_text('\n'.join(lines)+'\n',encoding='utf-8-sig')
    with (out/'makensis.log').open('wb') as log:
        subprocess.run([str(exe),'/V3',str(nsi)],cwd=out,stdout=log,stderr=subprocess.STDOUT,check=True,creationflags=NO_WINDOW,timeout=240)
    if not installer.is_file() or installer.stat().st_size<500000:raise RuntimeError('No valid installer artifact')
    # No signing secret is accessed. This only queries the executable signature.
    ps=['powershell.exe','-NoProfile','-NonInteractive','-Command',
        'param($p) (Get-AuthenticodeSignature -LiteralPath $p).Status.ToString()']
    # PowerShell -Command param positional arguments can vary by version, report on failure rather than claiming signed.
    try:
        escaped=str(installer).replace("'","''")
        sign=subprocess.check_output(['powershell.exe','-NoProfile','-NonInteractive','-Command',
             "(Get-AuthenticodeSignature -LiteralPath '"+escaped+"').Status.ToString()"],creationflags=NO_WINDOW,timeout=15).decode(errors='replace').strip()
    except Exception:sign='unknown'
    seven=[pathlib.Path(os.environ.get('ProgramFiles',''))/'7-Zip/7z.exe',pathlib.Path(os.environ.get('ProgramFiles(x86)',''))/'7-Zip/7z.exe']
    archive_check='not available (no installed NSIS-capable 7-Zip; packaging log and staged payload hashes retained)'
    for sevenz in seven:
        if sevenz.is_file():
            t=subprocess.run([str(sevenz),'t',str(installer)],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,creationflags=NO_WINDOW,timeout=90)
            (out/'archive-test.log').write_bytes(t.stdout);archive_check='archive test passed' if t.returncode==0 else 'archive validation failed'
            if t.returncode:raise RuntimeError('Installer archive verification failed')
            break
    manifest={'version':version,'installer':name,'bytes':installer.stat().st_size,'sha256':digest(installer.read_bytes()),
              'source_server_desktop_binary_sha256':copied['Biro.exe'],'authenticode':sign,'payload_files':copied,'archive_check':archive_check,
              'install_test':'not executed; no existing application/process/registry/shortcut/user-data touched',
              'candidate_not_release':True}
    (out/'manifest.json').write_text(json.dumps(manifest,indent=2),encoding='utf8')
    print(json.dumps({k:v for k,v in manifest.items() if k!='payload_files'},ensure_ascii=True))
if __name__=='__main__':main()
