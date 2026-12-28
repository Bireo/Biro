"""Offline browser smoke for the actual player sheets; no server, profile, media or network.

Requires Python playwright and Chromium: BIRO_TEST_BROWSER can name an existing browser
executable. BIRO_TEST_TMPDIR can point to an existing scratch directory on another
volume (used for the isolated driver and browser user data). This checks the UI fixture only, not playback, mpv, or GPU performance.
"""
import os
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / 'apps' / 'cinema_web'
HTML = (WEB / 'index.html').read_text(encoding='utf8')
STYLE = '\n'.join((WEB / name).read_text(encoding='utf8') for name in ('styles.css','mobile.css','hub-ui.css','player-runtime-ui.css'))
MODULE = (WEB / 'player-runtime-ui.js').read_text(encoding='utf8').replace('export function ', 'function ')
def run():
    if scratch := os.getenv('BIRO_TEST_TMPDIR'):
        directory = Path(scratch).resolve(strict=True)
        if not directory.is_dir(): raise ValueError('BIRO_TEST_TMPDIR must be a directory')
        for key in ('TEMP','TMP','TMPDIR'): os.environ[key] = str(directory)
        tempfile.tempdir = str(directory)
    with sync_playwright() as pp:
        for w in (390,1280):
            with tempfile.TemporaryDirectory(prefix='biro-ui-profile-') as work:
                profile=Path(work)
                opts = {
                    'headless':True, 'viewport':{'width':w,'height':830},
                    'service_workers':'block','offline':True,
                    'args':['--disable-background-networking','--disable-component-update',
                            '--no-first-run','--disable-breakpad','--disable-crash-reporter',
                            '--disable-gpu','--disable-gpu-shader-disk-cache',
                            '--disk-cache-dir='+str(profile/'cache'),
                            '--crash-dumps-dir='+str(profile/'crash')],
                }
                if exe:=os.getenv('BIRO_TEST_BROWSER'):
                    opts['executable_path']=exe
                ctx=pp.chromium.launch_persistent_context(str(profile/'userdata'), **opts)
                try:
                    ctx.route('**/*',lambda route:route.abort())
                    page=ctx.pages[0] if ctx.pages else ctx.new_page()
                    page.set_content('<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"></head><body></body></html>')
                    page.add_style_tag(content=STYLE)
                    page.evaluate("""html => {
                      const copy = new DOMParser().parseFromString(html, 'text/html');
                      for(const id of ['popoverAi','popoverTracks','popoverPurify'])
                        document.body.append(copy.getElementById(id));
                    }""", HTML)
                    page.add_script_tag(content=MODULE)
                    page.evaluate("document.getElementById('popoverAi').classList.add('is-open')")
                    page.locator('#runtimeEvidencePanel summary').click()
                    page.evaluate("""() => renderPlaybackEvidence(document,{mode:'native',request:{super_res:'span_onnx'},
                      runtime:{current_vo:'gpu-next',active_vf:[{name:'vapoursynth'}]}})""")
                    assert '实际：未知' in page.locator('#runtimeEvidence-sr').inner_text()
                    assert 'gpu-next' in page.locator('#runtimeEvidence-route').inner_text()
                    page.evaluate("renderPlaybackEvidence(document,{mode:'idle'})")
                    assert '等待本次视频' in page.locator('#runtimeEvidence-route').inner_text()
                    assert '未知' in page.locator('#runtimeEvidence-resolution').inner_text()
                    assert page.locator('#runtimeEvidencePanel').evaluate('(e) => e.scrollWidth <= e.clientWidth + 1')
                    for sheet, control in [('popoverTracks','whisperOnlineConsent'),('popoverPurify','purifyAuthorizedMedia')]:
                        page.evaluate("""id=>{document.querySelector('.is-open')?.classList.remove('is-open');document.getElementById(id).classList.add('is-open')}""",sheet)
                        cb=page.locator('#'+control)
                        assert not cb.is_checked()
                        assert cb.evaluate('(e) => !!e.labels?.length && !!document.getElementById(e.getAttribute("aria-describedby"))')
                        cb.focus()
                        cb.press('Space')
                        assert cb.is_checked()
                        page.evaluate("resetSingleOperationConsent(document)")
                        assert not cb.is_checked()
                    page.evaluate("""() => {
                        document.getElementById('whisperSubStatus').textContent=whisperPresentation({status:'completed',actual_mode:'original',translation_state:'not_authorized',cue_count:3}).status;
                        document.getElementById('purifyExportProgMsg').textContent=purifyExportPresentation({state:'done',output_verified:false}).text;
                    }""")
                    assert '未授权联网' in page.locator('#whisperSubStatus').text_content()
                    assert '未独立核验' in page.locator('#purifyExportProgMsg').text_content()
                    print(f'PASS: {w}px, keyboard consent, truthful native telemetry, no overflow')
                finally: ctx.close()
if __name__=='__main__': run()
