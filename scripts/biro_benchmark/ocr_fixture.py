#!/usr/bin/env python3
"""Generate original, offline OCR test cards. No screenshots, user uploads, real ads, or URLs."""
import argparse,hashlib,json,os,pathlib,sys
sys.dont_write_bytecode=True
from run import configure_bench_storage

def main():
    store=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--out',type=pathlib.Path,default=store/'synthetic-ocr-fixture',help='new or matching directory under BIRO_BENCH_ROOT')
    p.add_argument('--font',type=pathlib.Path,default=pathlib.Path(os.getenv('WINDIR','C:/Windows'))/'Fonts/msyh.ttc',help='installed CJK font, read only')
    a=p.parse_args();out=a.out.resolve();fontfile=a.font.resolve(strict=True)
    if store not in out.parents:p.error('Write only beneath the same-volume benchmark area')
    from PIL import Image,ImageDraw,ImageFont
    from io import BytesIO
    out.mkdir(parents=True,exist_ok=True)
    font=ImageFont.truetype(str(fontfile),50)
    specs={'ad-block.png':[(92,90,'\u8d5e\u52a9\u64ad\u51fa')],'corner-ad.png':[(812,92,'\u8d5e\u52a9\u64ad\u51fa')],
           'clean-card.png':[(390,155,'\u6625\u65e5\u5c71\u8c37'),(420,258,'TEST CARD')]}
    hashes={}
    for name,lines in specs.items():
        im=Image.new('RGB',(1280,720),(25,40,52));d=ImageDraw.Draw(im)
        for x,y,line in lines:d.text((x,y),line,font=font,fill=(252,252,247))
        mem=BytesIO();im.save(mem,format='PNG');b=mem.getvalue();f=out/name
        if f.exists():
            if f.read_bytes()!=b:raise SystemExit('Existing fixture differs. Specify a new --out, no overwrite.')
        else:
            with f.open('xb') as fp:fp.write(b)
        hashes[name]=hashlib.sha256(b).hexdigest()
    print(json.dumps({'dir':str(out),'sha256':hashes,'content':'synthetic text cards and simple background; no media input'},ensure_ascii=True))
if __name__=='__main__':main()
