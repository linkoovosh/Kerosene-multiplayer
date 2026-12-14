# LinkoArts: writes perks.ini (what the Home menu sells for Mur tokens) from Kerosene's own lists.
#
#   python -I tools/make_perks.py <Kerosene-src>/data perks.ini
#
# [car] / [air]: every model of data/vehicles.txt with a title (its plain version; the police, taxi and
# wrapped versions are presets of these models, not models of their own), minus what cannot be driven
# (trailers, trains, towed farm tools, inflatables, wrecks). Armed military models are written commented
# out: the owner decides. Categories: Kerosene's own Russian names (data/locales/ru-RU.ini).
# [place]: the main places of the map, from data/locations.txt (gtadb.org, CC BY 4.0), with Kerosene's
# Russian names. z = 0: the ground is found on arrival (the positions are approximate).
import re
import sys

data, out = sys.argv[1], sys.argv[2]

# Not drivable or not a vehicle one sits in.
SKIP = {
    'baletrailer', 'graintrailer', 'crane', 'muckspreader', 'sprayer', 'spreader',
    'bus2_dmg', 'bus2_frag', 'inflatableflamingo', 'inflatabletowring', 'kayak',
}
SKIP_CATEGORIES = {'Trailers & Trains', 'Police & Service', 'Special Versions'}
# Armed: written commented out.
ARMED = {'lazer', 'valkyrie', 'rhino', 'apc'}
# Aircraft filed under Emergency & Military (Kerosene's vehicles.cpp, roadVehicle).
PLANES = {'lazer'}
HELIS = {'cargobob', 'crake', 'polmav', 'valkyrie'}
BOATS = {'coastguard'}
CAR_ORDER = ['Super', 'Sports', 'Sports Classics', 'Muscle', 'Coupes & Sedans', 'SUVs & Pickups', 'Off-Road',
             'Motorcycles & Bicycles', 'Vans & Buses', 'Industrial & Utility', 'Emergency & Military', 'Boats']
AIR_ORDER = ['Helicopters', 'Planes']

# id, Kerosene location id, heading (degrees; 0 where the place has none).
PLACES = [
    ('airport', 'L1289', 'Аэропорт Вайс-Сити, взлётная полоса'),
    ('downtown', 'L523', None),
    ('bayside', 'L486', None),
    ('little_cuba', 'L3129', None),
    ('decor', 'L3360', None),
    ('docks', 'L3245', 'Доки Бальсеро'),
    ('casino', 'L2754', None),
    ('stadium', 'L196', None),
    ('vc_marina', 'L567', None),
    ('dock_ring', 'L438', None),
    ('tequesta', 'L630', None),
    ('ocean_beach', 'L3352', 'Оушен-Бич, пляж'),
    ('muscle_sands', 'L1015', None),
    ('vb_marina', 'L120', None),
    ('washington_beach', 'L428', 'Вашингтон-Бич, парк Крэйшоу'),
    ('kalaga', 'L3817', 'Гора Калага, визит-центр'),
    ('ambrosia', 'L926', None),
    ('mud_club', 'L512', None),
    ('port_gellhorn', 'L538', 'Порт-Геллхорн, ж/д станция'),
    ('raceway', 'L281', None),
    ('wild_hog', 'L1554', None),
    ('capri', 'L1606', 'Капри, парк Бикон-Серкл'),
    ('grassrivers', 'L4596', None),
    ('speedway', 'L1570', None),
    ('key_lento', 'L328', None),
    ('edwards_airport', 'L1561', None),
    ('sundown', 'L1566', None),
    ('golf', 'L533', None),
]

ru = {}
for line in open(f'{data}/locales/ru-RU.ini', encoding='utf-8-sig'):
    m = re.match(r'name\.(category|location)\.([^=]+)=(.*)', line.strip())
    if m:
        ru[(m.group(1), m.group(2))] = m.group(3)

cars, air = {}, {}
seen = set()
for line in open(f'{data}/vehicles.txt', encoding='utf-8'):
    line = line.strip()
    if not line or line.startswith('#'):
        continue
    cols = line.split('|')
    category, model = cols[0], cols[1]
    extra = cols[3] if len(cols) > 3 else ''
    title = re.search(r'title=([^;]*)', extra)
    if not title or category in SKIP_CATEGORIES or model in SKIP or model in seen:
        continue
    seen.add(model)
    title = title.group(1).strip()
    if model in PLANES:
        group, into = 'Planes', air
    elif model in HELIS:
        group, into = 'Helicopters', air
    elif model in BOATS:
        group, into = 'Boats', cars
    elif category in AIR_ORDER:
        group, into = category, air
    else:
        group, into = category, cars
    into.setdefault(group, []).append((model, title))

places = {}
for line in open(f'{data}/locations.txt', encoding='utf-8'):
    if line.startswith('#') or not line.strip():
        continue
    f = line.rstrip('\n').split('|')
    places[f[0]] = (float(f[1]), float(f[2]), float(f[3]))


def section(lines, groups, order):
    for group in order:
        for model, title in groups.get(group, []):
            name = ru[('category', group)]
            row = f'{model} = {title} | {name}'
            lines.append(('; ' + row + '   ; вооружён: по решению владельца') if model in ARMED else row)


lines = [
    '; LinkoArts Online: что продаётся в меню Home за Mur-токены (план, «Этап 2 (14.12)»).',
    '; Один файл на мод (mods\\Multi\\perks.ini) и сервер: сервер пропускает buy только с arg из этого списка.',
    '; Написан tools/make_perks.py из списков Kerosene (data/vehicles.txt, data/locations.txt, ru-RU.ini).',
    ';',
    '; [car], [air]:  <модель> = <название> | <категория>',
    '; [place]:       <id> = <название> | x, y, z, курс в градусах   (z = 0: земля ищется на месте)',
    '; Строка с ; в начале не продаётся.',
    '',
    '[car]          ; машины, мотоциклы, лодки — spawn_car',
]
section(lines, cars, CAR_ORDER)
lines += ['', '[air]          ; вертолёты и самолёты — spawn_air']
section(lines, air, AIR_ORDER)
lines += ['', '[place]        ; teleport_place']
for pid, loc, name in PLACES:
    x, y, z = places[loc]
    name = name or ru[('location', loc)]
    lines.append(f'{pid} = {name} | {x:.1f}, {y:.1f}, {z:.1f}, 0')
# The spawn (the owner's decision of 14.12): Jason's house, within 5 m. Free, not sold: Home's
# «Точка появления» sends command=spawn_point, the server answers with a point (welcome.spawn).
x, y, z = places['L266']
lines += ['', '[spawn]        ; точка появления: бесплатно (command=spawn_point), не продаётся',
          '; <id> = <название> | x, y, z (0: земля ищется), курс, радиус в метрах',
          f"jason_house = {ru[('location', 'L266')]} | {x:.1f}, {y:.1f}, {z:.1f}, 0, 5"]
open(out, 'w', encoding='utf-8', newline='\r\n').write('\n'.join(lines) + '\n')
count = lambda groups: sum(1 for g in groups.values() for m, _ in g if m not in ARMED)
print(f'{count(cars)} car, {count(air)} air, {len(PLACES)} places ({len(ARMED)} armed written commented out)')
