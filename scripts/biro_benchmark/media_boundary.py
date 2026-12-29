#!/usr/bin/env python3
"""Benign security-boundary checks on a disposable Biro instance and generated local files."""
import argparse,io,json,pathlib,sys,tempfile,urllib.error,urllib.parse
sys.dont_write_bytecode=True
from run import configure_bench_storage,generate,serve,isolated_server,readurl,digest
from api_contract import require

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path);a=p.parse_args();exe=a.server.resolve(strict=True)
    report={'server_sha256':digest(exe.read_bytes()),'checks':[],'ok':False}
    with tempfile.TemporaryDirectory(prefix='biro-boundary-') as d:
        root=pathlib.Path(d);clip,_=generate(root);library=root/'own-media';library.mkdir()
        video=library/'Owned_Synthetic_2026.mp4';video.write_bytes(clip)
        unscanned=root/'unscanned-private-test.mp4';unscanned.write_bytes(clip)
        from PIL import Image
        b=io.BytesIO();Image.new('RGB',(32,32),(23,49,76)).save(b,format='PNG')
        ts=b'OWNED-SYNTHETIC-SEGMENT';key=bytes(range(16))
        m=b'#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-KEY:METHOD=AES-128,URI="fixture.key"\n#EXTINF:2.0,\nsegment.ts\n#EXT-X-ENDLIST\n'
        ds={'/clip.mp4':('video/mp4',clip),'/manifest.m3u8':('application/vnd.apple.mpegurl',m),'/segment.ts':('video/mp2t',ts),
            '/fixture.key':('application/octet-stream',key),'/unlisted.txt':('text/plain',b'BENIGN UNLISTED TEST TEXT'),
            '/picture.png':('image/png',b.getvalue()),'/invalid.png':('image/png',b'This is not a raster image.')}
        with serve(ds) as (_,origin),serve({'/other-segment.ts':('video/mp2t',b'OTHER OWNED SYNTHETIC SEG')}) as (_,other),isolated_server(exe,root/'profile') as base:
            ds['/cross.m3u8']=('application/vnd.apple.mpegurl',('#EXTM3U\n#EXTINF:2,\n'+other+'/other-segment.ts\n#EXT-X-ENDLIST\n').encode())
            def j(path,body=None):return json.loads(readurl(base+path,body=body)[2])
            def register(url):return j('/api/play/register',{'url':url,'headers':{},'raw':True})
            def http_code(path):
                try:return readurl(base+path)[0]
                except urllib.error.HTTPError as e:return e.code
            try:
                require(not register(origin+'/clip.mp4').get('ok'),'arbitrary unconfigured LAN origin accepted')
                require(http_code('/api/img?'+urllib.parse.urlencode({'url':origin+'/picture.png'}))==403,'unconfigured local image origin accepted')
                report['checks'].append('unconfigured loopback media and image rejected')
                require(not register(str(unscanned)).get('ok'),'unscanned local media was accepted')
                require(not register(str(video)).get('ok'),'file was accepted before scanning authorized fixture folder')
                scan=j('/api/sources/scan-local',{'path':str(library),'is_smb':False})
                require(scan.get('ok') and scan.get('count',0)>=1,'authorized synthetic local scan failed')
                indexed=next((item.get('local_path') for item in scan.get('items',[]) if item.get('local_path')),str(video))
                require(pathlib.Path(indexed).resolve()==video.resolve(),'scan returned unexpected path')
                local=register(indexed);require(local.get('ok'),'indexed exact synthetic media path rejected')
                status,_,body=readurl(base+local['proxy_url'],{'Range':'bytes=0-31'})
                require(status==206 and body==clip[:32],'authorized local asset bytes mismatched')
                require(not register(str(unscanned)).get('ok'),'scanning one folder authorized a separate unscanned asset')
                report['checks'].append('only indexed exact owned file allowed; real byte Range')
                source=j('/api/vod/sources/add',{'name':'Owned boundary fixture','api_url':origin+'/fixture-api','ad_free':True})
                require(source.get('ok'),'could not configure owned loopback origin')
                h=register(origin+'/manifest.m3u8');require(h.get('ok') and h['proxy_url'].startswith('/api/media/'),'trusted HLS not scoped via token')
                unauthorized=h['proxy_url']+'?'+urllib.parse.urlencode({'sub':origin+'/unlisted.txt'})
                require(http_code(unauthorized)==403,'unlisted synthetic child unexpectedly accessible before list')
                st,_,raw=readurl(base+h['proxy_url']);text=raw.decode('utf8')
                require(st==200 and '#EXT-X-KEY:' in text and 'METHOD=AES-128' in text,'HLS raw/key metadata lost')
                child_urls=[]
                for line in text.splitlines():
                    if 'URI="' in line:child_urls.append(line.split('URI="',1)[1].split('"',1)[0])
                    elif line and not line.startswith('#'):child_urls.append(line.strip())
                require(len(child_urls)==2 and all(x.startswith('/api/media/') and '?sub=' in x for x in child_urls),'HLS child not remapped into scoped token URLs')
                actual=[readurl(base+u)[2] for u in child_urls]
                require(key in actual and ts in actual,'listed HLS synthetic key/segment did not return original bytes')
                require(http_code(unauthorized)==403,'reading manifest added unrelated child authority')
                cross=register(origin+'/cross.m3u8');require(cross.get('ok'),'cross-source synthetic manifest could not be read')
                cross_manifest_status=http_code(cross['proxy_url'])
                require(cross_manifest_status in (200,400,403,502),'unexpected cross-origin manifest response')
                require(http_code(cross['proxy_url']+'?'+urllib.parse.urlencode({'sub':other+'/other-segment.ts'}))==403,'cross-private-origin child was authorized by manifest')
                report['checks'].append('trusted raw HLS preserves key declaration, only listed key/segment readable; unrelated and cross-private-origin child forbidden')
                st,headers,body=readurl(base+'/api/img?'+urllib.parse.urlencode({'url':origin+'/picture.png','raw':'true','w':160}))
                headers={k.lower():v for k,v in headers.items()}
                require(st==200 and headers.get('content-type','').startswith('image/') and headers.get('x-content-type-options','').lower()=='nosniff','valid raster not delivered safely')
                badcode=http_code('/api/img?'+urllib.parse.urlencode({'url':origin+'/invalid.png','raw':'true','w':160}))
                require(badcode!=200,'invalid raster body with image MIME was accepted')
                report['checks'].append('configured raster allowed with nosniff; fake raster rejected')
                report['ok']=True
            except Exception as e:report['failure']=str(e)[:650]
    if a.out:
        with a.out.open('x',encoding='utf8') as fp:json.dump(report,fp,indent=2,ensure_ascii=False)
    print(json.dumps(report,ensure_ascii=True));return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
