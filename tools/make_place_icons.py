# The badges of the RP places baked (`badge_act.rs`): our own drawings and `ui-style-icons`. Needs Edge.
import re,os,subprocess,math
from PIL import Image,ImageDraw,ImageChops
S='scratch'; OUT=r'D:\claude-build\rp-points\src\game\place_icons'
base=r'C:\GTA.6.Recomp-InsaneRamZes\ui-style-icons'
ic={}
for n in 'talk cash wrench hosp house car id bag crest cuff mask'.split():
    ic[n]=open(os.path.join(base,n+'.svg'),encoding='utf-8').read()
def sv(b): return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="black">'+b+'</svg>'
W='fill="white"'
ic.update({
'box':sv(f'<path d="M2 6l10-4 10 4v12l-10 4L2 18z"/><path {W} d="M11.2 10.6v9.6h1.6v-9.6l7-2.8-.6-1.5L12 9.200l-7.200-2.900-.6 1.500z"/>'),
'truck':sv(f'<path d="M1 5h13v12H1zM15 8h4.500L23 12v5h-8z"/><path {W} d="M16.500 9.500h2.300l2.200 2.700h-4.500z"/><circle cx="6" cy="18" r="3.200" {W}/><circle cx="18" cy="18" r="3.200" {W}/><circle cx="6" cy="18" r="2.200"/><circle cx="18" cy="18" r="2.200"/>'),
'bus':sv(f'<path d="M3 3h18v16h-2v3h-3v-3H8v3H5v-3H3z"/><path {W} d="M5 6h14v6H5zM5.500 14.500h3v2h-3zM15.500 14.500h3v2h-3z"/>'),
'bin':sv(f'<path d="M9 2h6v2h6v3H3V4h6zM4.500 8.500h15L18 22H6z"/><path {W} d="M8.500 11h1.600v8H8.900zM11.200 11h1.600v8h-1.600zM13.900 11h1.600l-.4 8h-1.200z"/>'),
'hammer':sv('<path d="M4 3h10l5 4-2 2-4-2v3H9V7H4zM9 11h4v11H9z"/>'),
'bolt':sv('<path d="M14 1L4 14h6l-2 9 12-14h-7z"/>'),
'hook':sv('<path fill="none" stroke="black" stroke-width="3" d="M14 6v9a5 5 0 0 1-10 0v-2"/><path d="M1 14.500L4.500 8 8 14.500z"/><circle cx="14" cy="4" r="3"/><path d="M16 14l7-4v8z"/>'),
'tree':sv('<path d="M12 1l6 7h-3l5 6h-3l4 5h-7v4h-4v-4H3l4-5H4l5-6H6z"/>'),
'wheat':sv('<path d="M11 6h2v17h-2zM12 0l2.500 3.500L12 7 9.500 3.500zM14 11c0-3 2-5 6-5 0 3-2 5-6 5zM10 11c0-3-2-5-6-5 0 3 2 5 6 5zM14 17c0-3 2-5 6-5 0 3-2 5-6 5zM10 17c0-3-2-5-6-5 0 3 2 5 6 5z"/>'),
'plane':sv('<path d="M10.500 2.500a1.500 1.500 0 0 1 3 0V9L23 15v2.500l-9.500-3V19l3 2v2L12 21.700 7.500 23v-2l3-2v-4.500L1 17.500V15l9.500-6z"/>'),
'star':sv('<path d="M12 1l3.200 7.300 7.800.8-5.900 5.200 1.700 7.700L12 18l-6.800 4 1.700-7.700L1 9.100l7.800-.8z"/>'),
'flame':sv(f'<path d="M13 1c1 5 7 7 7 14a8 8 0 0 1-16 0c0-4 2-6 3-8 1 1 1.500 2 1.500 3C11 8 13 5 13 1z"/><path {W} d="M12 13c2 2 3 3 3 5a3 3 0 0 1-6 0c0-2 2-3 3-5z"/>'),
'anchor':sv('<path fill="none" stroke="black" stroke-width="2.800" d="M12 7v14M3 13c0 5 4 8 9 8s9-3 9-8M7 10h10"/><circle cx="12" cy="4" r="2.200" fill="none" stroke="black" stroke-width="2.200"/>'),
'scales':sv('<path d="M11 2h2v2h7v2h-7v13h4v3H7v-3h4V6H4V4h7z"/><path d="M5 6l4 8H1zM19 6l4 8h-8z"/>'),
'doc':sv(f'<path d="M4 1h11l5 5v17H4z"/><path {W} d="M7 9h10v1.800H7zM7 13h10v1.800H7zM7 17h6v1.800H7z"/>'),
'pump':sv(f'<path d="M3 2h11v20H3z"/><path {W} d="M5.500 5h6v5h-6z"/><path fill="none" stroke="black" stroke-width="2" d="M14 12h3v6a2 2 0 0 0 4 0V8l-4-4"/>'),
'cup':sv('<path d="M2 3h20l-8.500 10v6H18v3H6v-3h4.500v-6z"/>'),
'ring':sv('<circle cx="12" cy="15.500" r="6" fill="none" stroke="black" stroke-width="2.800"/><path d="M8 1h8l2.500 3L12 10 5.500 4z"/>'),
'camera':sv(f'<path d="M1 6h14v12H1zM16 10l7-4v12l-7-4z"/><circle cx="8" cy="12" r="3" {W}/>'),
'gun':sv(f'<path d="M1 6h21v5H14l-1 3H9l-2 7H2l2-9H1z"/><path {W} d="M10 11h2.500l-.6 1.700H9.500z"/>'),
'pin':sv(f'<path d="M12 1a8 8 0 0 1 8 8c0 6-8 14-8 14S4 15 4 9a8 8 0 0 1 8-8z"/><circle cx="12" cy="9" r="3.200" {W}/>'),
})
ic['atm']=sv('<path d="M1 3h22v7h-3V7H4v3H1z"/>'
 f'<path d="M6 8.500h12V22H6z"/><path fill="none" stroke="white" stroke-width="1.900" d="M14.900 12.600c-.5-1-1.600-1.300-2.900-1.300-1.600 0-2.900.7-2.900 2s1.300 1.700 2.900 2 2.900.8 2.900 2.100-1.300 2-2.900 2c-1.300 0-2.500-.4-3-1.400M12 9.800v11"/>')
ic['shop']=sv(f'<path d="M4 2h16l3 6v2.500H1V8zM2.500 12h19v10h-19z"/><path {W} d="M5 14h6v8H5zM13.500 14h5.500v4.500h-5.500z"/><path fill="none" stroke="white" stroke-width="1" d="M8.500 2L7 10.500M12 2v8.500M15.500 2L17 10.500"/>')
ic['info']=sv('<circle cx="12" cy="4" r="2.700"/><rect x="9.700" y="8.700" width="4.600" height="14" rx="2"/>')
names=sorted(ic); C=7; P=512
h='<body style="margin:0;background:#fff;color:#000">'
for i,n in enumerate(names):
    s=re.sub(r'<svg ([^>]*?)(width="24" height="24")',r'<svg \1',ic[n]).replace('<svg ',f'<svg style="position:absolute;left:{i%C*P+32}px;top:{i//C*P+32}px;width:448px;height:448px" ',1)
    h+=s
open(S+'/s.html','w',encoding='utf-8').write(h)
rows=(len(names)+C-1)//C
S2=S.replace('/','\\')
if os.path.exists(S+'/s.png'): os.remove(S+'/s.png')
print(subprocess.run([r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe','--headless=new','--disable-gpu','--force-device-scale-factor=1','--user-data-dir='+S+'/edge2','--hide-scrollbars',f'--window-size={C*P},{rows*P+200}','--screenshot='+S2+'\\s.png','file:///'+S+'/s.html'],timeout=90,capture_output=True,text=True).stderr[-300:])
import time
for _ in range(60):
    if os.path.exists(S+'/s.png'): break
    time.sleep(.5)  # (Edge writes it after it has returned.)
time.sleep(1)
im=Image.open(S+'/s.png').convert('L'); N=512; R=N/2
for i,n in enumerate(names):
    a=im.crop((i%C*P,i//C*P,i%C*P+P,i//C*P+P)).point(lambda v:255-v); b=a.getbbox(); a=a.crop(b); w,h=a.size
    # Half the disc again as large as at first (224 of 512): 336, and clear of the rim.
    px=a.resize((64,64)).load(); far=max(math.hypot(((x+.5)/64-.5)*w,((y+.5)/64-.5)*h) for x in range(64) for y in range(64) if px[x,y]>100)
    k=min(336/448,(R-52)/far); a=a.resize((round(w*k),round(h*k)),Image.LANCZOS)
    o=Image.new('RGBA',(N,N),(17,17,19,0)); d=Image.new('L',(N,N)); ImageDraw.Draw(d).ellipse((8,8,N-8,N-8),fill=205)
    l=Image.new('RGBA',(N,N),(17,17,19,255)); l.putalpha(d); o=Image.alpha_composite(o,l)
    r=Image.new('L',(N,N)); ImageDraw.Draw(r).ellipse((8,8,N-8,N-8),outline=235,width=17)
    r.paste(a,((N-a.width)//2,(N-a.height)//2)); l=Image.new('RGBA',(N,N),(243,240,234,255)); l.putalpha(r); o=Image.alpha_composite(o,l)
    o.resize((96,96),Image.LANCZOS).save(f'{OUT}/{n}.png',optimize=True)
print(len(names),names)
