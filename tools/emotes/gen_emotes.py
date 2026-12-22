# One list for both sides: the server's (id, kind, section) and the mod's (id, Russian name, section, scenario hash, sex).
import re,sys,importlib.util
SCR=sys.argv[1]; SERVER=sys.argv[2]; MOD=sys.argv[3]
spec=importlib.util.spec_from_file_location('c',SCR+'/catalog_src.py'); c=importlib.util.module_from_spec(spec); spec.loader.exec_module(c)
rows={}
for l in open(SCR+'/scen.txt',encoding='utf-8'):
    g,h,n=l.rstrip('\n').split('\t'); rows[(g,n)]=h
def sex_of(n):
    s=n.split(' #')[0]
    return 'f' if s.endswith('(Female)') else 'm' if s.endswith('(Male)') else ''
items=[]  # (id, ru, section, kind, hash|None, sex, play)
for sec,(sid,lst) in c.SECTIONS:
    for i,ru,src,grp in lst:
        if src.startswith('native:'): items.append((i,ru,sid,'hands' if i=='hands_up' else 'solo',None,'',src[7:])); continue
        if src.startswith('check:'): items.append((i,ru,sid,src[6:],None,'','')); continue
        h=rows[(grp or 'Stand',src)]; items.append((i,ru,sid,'dance' if i.startswith('dance') else 'solo',h,sex_of(src),''))
# dances
STY={'techno':'техно','hiphop':'хип-хоп','latin':'латина','rock':'рок'}
LV={'low':'спокойно','med':'','high':'бодро','max':'вовсю'}
seen=set()
for (g,n),h in sorted(rows.items(), key=lambda x:x[0][1]):
    if g!='Dance' or not n.startswith('Stand Dance'): continue
    base=n.split(' (')[0][len('Stand Dance '):].lower(); num=re.search(r'#(\d)',n)
    words=base.replace('hands in air','hands').replace('with prop','prop').split()
    i='dance_'+'_'.join(words)+('_'+num.group(1) if num else '')
    assert i not in seen,i; seen.add(i)
    ru_words=[]
    for w in words:
        ru_words.append({'techno':'техно','hiphop':'хип-хоп','latin':'латина','rock':'рок','sexy':'страстно','hands':'руки вверх','drink':'с бокалом','smoke':'с сигаретой','cellphone':'с телефоном','prop':'с предметом','cringe':'неуклюже','drunk':'пьяный','twerk':'тверк','waiting':'в ожидании','dancer':'танцовщица','low':'спокойно','med':'','high':'бодро','max':'вовсю'}.get(w,w))
    ru='Танец: '+' '.join(x for x in ru_words if x)+(' '+num.group(1) if num else '')
    items.append((i,ru,'dance','dance',h,sex_of(n),''))
for p in c.PAIRS: items.append(p)
ids=[x[0] for x in items]; assert len(ids)==len(set(ids))
SECS=[(sid,ru) for ru,(sid,_) in c.SECTIONS]+[('dance','Танцы'),('pair','Вдвоём'),('mine','Мои')]
# server
s=['// GENERATED from Kerosene\'s scenario list (MIT, `animations_data.inc`) by the mod\'s `tools/gen_emotes.py`:',
   '// the RP\'s emotes the server lets play. Do not edit by hand.',
   'pub const LIST: &[(&str, Kind)] = &[']
K={'solo':'Kind::Solo','hands':'Kind::HandsUp','dance':'Kind::Dance','pair':'Kind::Pair','gesture':'Kind::Solo'}
for i,ru,sec,kind,h,sex,play in items: s.append(f'    ("{i}", {K[kind]}),')
s.append('];')
open(SERVER,'w',encoding='utf-8',newline='\n').write('\n'.join(s)+'\n')
m=['// GENERATED from Kerosene\'s scenario list (MIT, `animations_data.inc`) by `tools/gen_emotes.py`:',
   '// each emote with its name, wheel section, the game\'s scenario that plays it (none: found in game later)',
   '// and the sex it exists for (`""`: both). Do not edit by hand.',
   'pub const SECTIONS: &[(&str, &str)] = &[']
for sid,ru in SECS: m.append(f'    ("{sid}", "{ru}"),')
m.append('];')
m.append('pub const LIST: &[Emote] = &[')
for i,ru,sec,kind,h,sex,play in items:
    hh=f'Some(0x{h[:4]}_{h[4:]})' if h else 'None'
    m.append(f'    Emote {{ id: "{i}", name: "{ru}", section: "{sec}", kind: Kind::{ {"solo":"Solo","hands":"HandsUp","dance":"Dance","pair":"Pair","gesture":"Solo"}[kind]}, scenario: {hh}, sex: "{sex}" }},')
m.append('];')
open(MOD,'w',encoding='utf-8',newline='\n').write('\n'.join(m)+'\n')
from collections import Counter
print(len(items), Counter(x[2] for x in items))
