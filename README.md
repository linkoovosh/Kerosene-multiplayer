# Kerosene Multi

> **This is LinkoArts' version** of [Satanas1275's Kerosene Multi](https://github.com/Satanas1275/Kerosene-multiplayer)
> (branch `linkoarts`; CC BY-NC-SA 4.0, free, non-commercial). The mod is Satanas1275's: everything
> below [LinkoArts' changes](#linkoarts-changes) is the author's own text, for his 1.1.1.

## LinkoArts' changes

This branch (`linkoarts`) is Satanas1275's Kerosene Multi 1.1.1 with changes by LinkoArts, under the
same licence (CC BY-NC-SA 4.0, non-commercial). `Multi.asi` reports the author's version (1.1.1);
LinkoArts' releases are tagged `v<author's version>-linkoarts.<n>`.

### Next: the employers at the jobs' bases

With server-core's `employers.rs` («РП-работодатели-договор-22.12.md»):
- `hello` says `windows: ["employer"]`; a base's key then sends `employer`, and the answer opens Home's page
  `employer` (`open`, `open_id`) with `[rp_employer]`, `[rp_employer_need]`, `[rp_employer_button]`; a button is
  `rp_employer_do {do, job}`. `[rp] job_hired`, `job_hired_title`; `rp_job_quit`, `rp_job_skip`.
- The taxi park's cab: `job_vehicle` with `preset` (the Stanier in the game's taxi version) and `park` (beside
  the park, never on the road); the window's `rent` and `own`; `taxi_shift` is `[rp] taxi_duty`, `taxi_car`,
  `taxi_rent`, `taxi_company` (a shift ended in the window left `taxi_duty=1` before).
- A city's call for the mechanic has its own car (`breakdown`): at the kerb by the call, locked, the bonnet up and
  smoking; `vehicle_repair {breakdown}` repairs that one alone, a mechanic's truck is never what is repaired.
  It is sent as this player's own spawn, not in the host's street.
- A work vehicle burnt out, sunk or gone is told to the server once (`job_vehicle {lost: true}`).
- Not watched in game.

### next: the prison's guards, handcuffs by hand

- **The game's closed areas** (`src/lawpass.rs`, `game/rp_act.rs`; the server's `law_pass {zones}`): the game makes
  anybody within the state prison's fence wanted, and its towers shoot. For who serves, was just let out or is on
  duty the game's wanted level is off there before a star could come; stars a station, a hospital or a job's hangar
  gives to who works there are taken off. Others are wanted as in the game; stars from outside stay, and after a
  shot or a blow nothing is forgiven for a minute (but to an officer in the prison). The log says where stars came.
- **An officer** (`why: "police"`) has the game's wanted level off everywhere, on duty or not. The game then marks
  nobody for its own officers: `game/world_sync.rs`' `cops` watches those around, and one killed by this player goes to
  the server as `cop_npc_killed {p}`, which gives the stars (`law_stars {stars, reason}`, also for an escape).
  The cap is looked at every pass and set again at once when the game's script or a new body undid it.
- **The police's prisoner** walks (`jail {walk: true}`): not held nor put back by the mod; `[rp]`'s `prisoner`
  (`prisoner`, `escaped` or empty) and `prisoner_left_s`.
- **A service car's own light bar and siren** (`game_siren`, on; 0 turns it off; for a whole server its
  `[parts] siren = false`, `welcome.rp.parts_off`; `game/police_act.rs`): the
  game's calls in place of the mod's lamps, on one's car and on the others' copies (`Ride.sr`, `lb`: the lights alone
  are quiet there too). A car the game lights no bar on keeps the lamps. The calls are ViceNativeELS's
  (`src/main.cpp`, © 2026 paulohenriquekavasouza, MIT licence). `siren_key` (G) now turns the lights alone, then the
  siren, then off.
- **Colleagues on the map** (`game/colleagues_act.rs`; the server's `colleagues {list}`): the police on duty have a mark
  each, put again as they go. `blips_move` (on; 0 turns it off) moves the marks in place, also a call's whose
  caller walks, and flashes a colleague's with the light bar on and a new call's for a minute; when the game does not
  move them they are put again. The calls are VI-CopBlips' (© 2026 IkBrian, MIT licence).
- **The led walk by themselves** (`lead_task`, on; 0 turns it off; `game/convoy_act.rs`): the game's follow task on
  the led player's own body, the walking keys off meanwhile; when they do not walk by it, moved by the mod as before.
- **The key** (`cuff_key`, H; `src/cuffs.rs`, `game/cuffs_act.rs`): held close to a player in front, on foot,
  with no wall between: `cuff` or `uncuff`; let go: `cuff_stop`. The prompt («Снять наручники: …») shows for
  whom the server gave `cuff_right` alone (the police on duty, a ranger in a park); the distance, the time and
  the right are the server's (`police/cuffs.rs`). A bar on both screens (`cuffing`, `cuffing_stopped`); the
  officer turns to them. `/uncuff [name] [reason]`; `rp_uncuff` and `rp_case_release` take `reason`.
  `[rp] cuff_right, cuffing, cuffing_name, cuffing_by, cuffing_pct`.
- **The cuffed on the others' screens**: their doubles have the game's cuffs on (`char_tags`' `cuffed`).
- **An officer who stands and turns round** faces the one he leads: they slid behind his back again before.
- **Not there**: a clip of the cuffs put on (this build starts no clip on its own; none of the 1 424
  scenarios is an arrest's) and a sound (no native that plays one is known). `cuff_task=1` tries the game's
  `TASK_ARREST_PED` on the officer: not seen in the game yet, off.
- Checked: 408 unit tests. In game: to check — all of it.

### linkoarts.31: the RP start, the map's places by the game's own icons and Russian names, the autosave kept safe

The RP after .30's branches, tested on the build's 0.49.x with an RP server (14–21.12):
- **The RP start**: the character editor (sex, base, figure, tattoos and a hairstyle as the heroes'
  wardrobe pieces, one of the base's looks as the clothes, name and save), the backstory and the
  arrival guide; a player with no character yet stands still until one is made; the way in hidden
  and veiled until the place is loaded; nobody left inside the heroes' house; the story kept off.
- **The map**: every place by its own icon from the game's own table (read from `blip_data.zmt`:
  a capsule for a hospital, a building for a hotel, a cash machine, a dollar, a T-shirt, a flame,
  a badge, an anchor, scales, a lorry, a bus, a bin, a bolt, a ring, a book…; a business by its type:
  a pump, a cocktail, a basket, a workshop, a gun), named in Russian on the map when the build gives
  the game its words (`Multi\text_labels.txt`, `LARP_TEXT_LABELS=1`); only the 3 nearest ATMs shown;
  the marks changed one by one, never all again; no place in a style the game's own systems watch.
- **The autosave kept safe**: a held move (a home's door, the server's own move) lands on the ground
  found from the sky and is never let go under the map (back where the player stood if none); the
  player never held frozen while the game saves; the work vehicle and the uniform out of its way.
  On 0.49.7–0.49.9 three autosaves in a row were written with all 282 places on the map.
- **Jobs**: the shift's work vehicle on the road nearest the depot, the uniform put on piece by piece
  from Kerosene's wardrobe (no Modmee), a shift's key from the car within its point; the taxi's
  passenger waits, rides and pays.
- **Homes**: the key at one's home goes in, the rooms kept in memory and waited for, those in other
  homes not drawn.
- Research switches (never set for players): `LINKOARTS_TEST_ORDERS`, `LINKOARTS_BLIP_*`,
  `LINKOARTS_PLACE_BLIPS`.
- Checked: 398 unit tests (+4 +8). In game: the start, the map's icons and names, the autosave.

### linkoarts.30: RP places seen in the world again; refusals said; one's own house; E is the place's

The owner's test of .29's merged RP (16.12, server e2e4029, build 0.48.33):
- **No sign or ring was seen anywhere.** The camera's rotation was read as radians while the game's
  headings are degrees: the way the camera looks is now the reading of the two that has the player ahead
  of it (`places_act::ahead_toward`; the police's searchlight too); the log says once which it is. Signs
  are seen from 150 m (whole to 100 m, larger near), with a column of the place's colour down to the point
  where E works; a wall within 2 m of a sign does not hide it. A sign within 20 m unseen for 3 s says why
  in the log (`places: the sign of … not drawn: behind the camera | off the screen | something between`).
- **The point on the ground**: the server's height when it gives one; else the lowest surface under the
  place (the sky down, surface under surface): a glass awning at 8.7 m is not the street. A place inside a
  building stays there: its coordinates are the server's.
- **Refusals said**: every `error` of a place's key or an F10 order is Home's notice and the game's own
  notification, with the server's text (`answer=` as before).
- **One's own property**: its place offers the owner's page (E: «ваш дом: налог, продажа, гараж»,
  `open=property`, `open_id`); bought, sold or refused `owned`: the list is asked again. (F10 maps
  `open=property` to its page.)
- **E is the place's**: in the ring of a place whose key is E, on foot, the game's enter-a-vehicle
  controls are held off (E broke a car's window there).
- **The prompt** is at the bottom middle, off Home's notices.
- Not the mod's (F10/Home): the rules' numbering and scroll, the appearance step after registration,
  «Купить» pressed twice, the mouse wheel, the date field.
- Checked: 350 unit tests. In game: to check — all of it.

### linkoarts.29: the RP's branches together: police tools and departments, complaints, fire and rangers, EMS, crime, businesses, civil jobs, ranks, the city's life, the state; nitro on a key

Nine RP branches of the mod, each made against its own server branch and contract (the notes'
«РП-*-договор-15.12.md»), merged on .28 into one release, with what none of them did: the police
departments' part (§8 of «РП-департаменты-договор-15.12.md»). F10's orders of all of them go to the
server as they are (`rp_<op>` → `<op>`), in the order police, crime, businesses, civil jobs, then the
panel's lists (`rppanel`: the elections' and the rest, complaints, EMS, departments); what the server
shows comes as `rp_panel` parts, written without the mod knowing them.
- **Police tools** (`src/police.rs`, `game/police_act.rs`): at the wheel of a service's car on duty
  `siren_key` (G) turns the light bar (with the siren, lights only, off), `spot_key` (L) the searchlight
  (aimed where the camera looks), `tablet_key` (B) opens the tablet (`[rp] open=police`); the lights are the
  mod's own (`DRAW_LIGHT_WITH_RANGE`), on one's car and on others' copies (`Ride.lb`, `Ride.sl`; an older mod
  does not see them). `kit` (the kit's weapons given), `radio` (a chat line), `/r`, `/d`; 19 orders
  (`rp_plate_check` … `rp_bodycam`); `[rp] siren, spot, kit_items`.
- **Departments** (`src/depts.rs`; the server's `departments.rs`): 11 orders (`rp_departments`,
  `rp_department`, `rp_dept_fleet`, `rp_dept_car_take`, `rp_dept_car_return`, `rp_division_use`,
  `rp_division_set`, `rp_dept_call_take`, `rp_dept_call_close`, `rp_dept_call_pass`, `rp_case_handover`);
  the parts `zone` and `department` as any (`[rp] zone, dept, …`, `[rp_dept_member]`, `[rp_fleet_car]`,
  `[rp_dept_call]`, …). The map: the officer's department's polygons (`welcome.rp.departments.list[].zones`)
  dotted along their edge (36 small areas: the only area blip known is a circle); its circles are the part's
  marks; `all` is not drawn. A department car (`ok vehicle_spawn` with `dept_car`) is made in
  `dept_car.preset` (the livery; `null`: unmarked) and remembered; `fleet_car {car: null, despawn: true}`
  (the shift over, the car given back, another department) puts the player out of it and deletes it (4 s at
  most). E at `police_parking` / `police_dock` sends `dept_car_take` as any place's key.
- **Complaints**: 9 orders (`rp_complaints` … `rp_complaint_court`); `complaints`, `complaint_stats` answered by
  the list.
- **Fire and rangers** (`src/fire.rs`, `game/fire_act.rs`): the server's fires (`fires {list}`) keep the game's
  flames lit (`START_SCRIPT_FIRE`), put out as they shrink; the fire engine's driver pours water
  (`fire_douse`), a fire the game lit itself is told (`fire_seen`); a place's `reach` (put out from its edge),
  400 places; a service's car in its version (`ok vehicle_spawn`'s `preset` / `preset_n`), a boat on water up to
  60 m away; services `fire`, `ranger`, a call's kind; `[rp] unit, unit_title, season`; orders `rp_unit_set`,
  `rp_fleet_take`, `rp_call_take`, `rp_call_close`, `rp_fire_douse`, `rp_fire_seen`.
- **EMS** (`src/rpems.rs`, `game/ems_act.rs`): hurts told (`hurt {cause, part, pct}`, hits within 250 ms one
  message; `downed` with its cause); `injury` shown (a limp, a blurred view, a shaking aim with a broken arm);
  `hospital_bed`, `ems_treating` (`[rp] ems_treating`); the EMS's orders (`rp_ems_*`).
- **Crime** (`src/crime.rs`, `game/crime_act.rs`): the criminal world's orders; `crime_gear`'s weapons given
  (one that left the list loses its ammo); `/mask`, `/frisk`, `/surrender`, `/gang`; the dealer's and the
  stash's answer opens their page (`open=crime_market|crime_stash`).
- **Businesses** (`src/rpbiz.rs`, `game/biz_act.rs`): places `business` open the page and ask for the card;
  `[rp_biz*]`, `[rp_item]`, `[rp_supply]` and `[rp] business, biz_*, inventory_max, supply_mine`; 29 orders;
  `item_effect` done in the game (health, armour, a repair, a weapon, ammunition); a robbery and its alarm; a
  supply's haul as a shift. F10's order keeps its own `id`, `item`, `uid`, `text` after the order's `id`
  (`control.rs`): a property's `id` goes as its name, a garage car's (`rp_vehicle_*`) and a fine's
  (`rp_fine_pay`) as numbers. **Nitro bought at a workshop** (`item_effect {effect: nitro, vehicle}`) is on
  the garage's car already out at once, its charges full (by `ok vehicle_spawn`'s `id`), or on the one asked
  for and not made yet; before, only from the car's next `vehicle_spawn`.
- **Names over heads** (`game/tags_act.rs`): a white name in any letters, the passport's number small and grey
  beside it; it follows the head's bone, those in one car are a column over its roof. On an RP server seen to
  25 m (fading from 15), off it and for one's own service on duty to 60 m; walls, cars and the own body hide
  it; the wanted stars there are for the police on duty; knocked out: grey, with a help badge; 12 at once.
  «Заключённый» / «В бегах» under the name by `char_tags`' optional `prisoner` (`inside` | `escaped`).
  A microphone after the row while the player's voice is heard: `crate::talking::heard(uid, now)` at each frame.
- **Ranks seen** (`src/rpranks.rs`, `game/ranks_act.rs`): the service's round badge by the name and «Сержант ·
  VCPD · K9» under it for a member on duty, «… · борт 214» over the car they drive; a department car's livery
  (`fleet_car`'s preset, `_APPLY_VEHICLE_PRESET_BY_HASH`) and parts on one's own and on the copies; a
  detective of CIU and an unmarked car show nothing; `[rp] rank_line, rank_board`.
- **The city's life**: 18 orders (news and ads, the bank's loans and savings, events, calls taken by a
  service, the navigator); `ok`, `here` as booleans; ATMs look like banks, events like jobs.
- **The state** (`rppanel::GOV`; the server's `gov/`): 34 orders of the city and its treasury, laws, the court,
  the mayor's documents (`rp_gov*`, `rp_benefit_claim`, `rp_law_*`, `rp_court*`, `rp_doc_*`); its parts `city`,
  `budget`, `docs`, `court`, `court_case` as any. **The newcomer's catalog**: `rp_services` (answered by its
  part), `rp_application_interview`, `rp_application_withdraw`.
- **Calls**: `rp_call service=` takes any service's or faction's name (`mechanic`, `lawyer`, `news`, …); the
  merged server says `bad_service` itself (`phone.rs` `OWN_CALLS`, else `calls.rs`). The fire service's and the
  rangers' calls are its section `rp_service_call`, the police tablet's `rp_call`: written by name as they come.
- **Uniform by department**: the server's `uniform` names its `look` (`police:<dept>:<division>`, …): another
  look of the same job (the division changed) is put on over the first, the player's own look kept to come
  back to; refused by Modmee, the first stays until the duty ends.
- **The car's radio across a character swap** (`src/radio.rs`, `game/radio_act.rs`; solo and online): the game
  turned the radio on (to the new lead's station) when Jason and Lucia swapped in a car; the station held 1.5 s
  before the swap is put back (`_CHANGE_ENTITY_RADIO_STATION`, `OFF` for one off) and kept for 4 s; the volume is
  the game's setting, not touched (`radio:` lines in the log, with the loudness).
- **Nitro on a key** (one system for single player, a lobby and the RP) and **civil jobs deeper**: below.
- **The merge**: `rp_panel` keeps 96 parts (was 40); the places 800 (was 400: the merged server's welcome has
  404, one player's list more), more dropped and said once in the log (`places: … dropped`); a service's call (`call`, `call_mine`, `crash`, `rescue`)
  has one look on the map; `zone`, `police_parking`, `police_dock` the police's. `multiprobe --load`: the RP's
  calls of a fiber's pass on a server's data, 60 a second, and `[rp]` four times a second, a line `probe:
  load: …` every 5 s (the mod's share of the script thread without the game).
- Checked: 346 unit tests (each branch's, on its contract's messages), the release build; every one of the mod's 210
  RP orders is an op of the merged server (LinkoArts-Server `claude/rp-merge-all-32d6cf` 06be57e). Three bots
  with `--load` on that server (310 places, 260 marks, `[rp]` 88 KB): the RP's share of a pass 0.04–0.05 ms, the
  longest 0.5–1.2 ms; `[rp]` 0.6–0.7 ms (once, all three bots at once, a pass of 27 ms and `[rp]` of 53 ms: the
  machine busy; the fiber waits on the RP's lock while `[rp]` is written). In game: to check —
  all of it (the light bar and the beam, the fires and the water, the injuries' look, the black market's
  weapons, the businesses' signs and effects, the ranks over heads and cars, the department car's livery and
  its taking away, the dotted zones).

#### Nitro on a key: one system for single player, a lobby and the RP

`src/nitro.rs` (the tank, the heat, who may have it) and `src/game/nitro_act.rs` (the push, the flame, the
camera, the gauge), the contract «нитро-система-договор-15.12.md». LinkoArts Launcher's VISE script
`linkoarts_nitro.luau` is no longer needed: the mod does it everywhere.
- **Where**: single player and a lobby that is not RP: any car the player drives, level 2. An RP server: only
  the garage's car tuned at a workshop (`nitro {level, charges, boost, recharge_s}`, levels 1–3 for $8 000,
  $18 000, $35 000; kept on the server with the car); no tuning, no nitro (the game's own nitrous of such a car
  is kept empty).
- **The key** `nitro_key` (left Shift by default; `e` is refused: it is the places' key), **held** at the wheel:
  the driver, a car on its wheels, not in the air, not a boat, an aircraft, a train or a bicycle, faster than
  20 km/h. It adds `8 m/s² × boost` along the car up to `60 + 8 × level` m/s (245–302 km/h).
- **A tank** of `charges × 2 s` (4, 6, 8 s by level), filling again 1.5 s after the key is let go, from empty
  to full in `recharge_s` (90, 60, 45 s); a workshop's fill (`item_effect {effect: nitro_fill}`) fills it at
  once. **Heat**: 5 s held without a break overheats it, locked until it cools (about 3 s).
- **Seen**: a blue and orange flame of light at the car's tail, flickering (the mod's own lights, as the police's
  bar); the others see it on their copy (`Ride.nx`, the level while it burns; an older mod ignores it). The
  camera's push-in when it starts (`CamPushInNeutral`), the hand shake while it burns, the pad's rumble
  (`nitro_fx`). The game's own nitrous of that car is kept to the tank (`nitro_native`: its gauge, and its own
  button burns from the same tank).
- **The gauge** (`nitro_hud`: 1 over the minimap, 2 bottom right, 0 none): «НИТРО II», the key, the tank (blue,
  cyan while it burns, green full), the heat under it, «ПЕРЕГРЕВ».
- `settings.ini`: `nitro`, `nitro_key`, `nitro_hud`, `nitro_fx`, `nitro_native`. `[rp]`: `nitro` (`<percent>/100`),
  `nitro_ready_s`, `nitro_level`, `nitro_heat`, `nitro_on`.

#### Civil jobs deeper: the work vehicle, the mechanic, orders, levels, taxi tariffs

The contract «РП-работы-глубже-договор-15.12.md» (server-core rp-civil-jobs: 13 jobs), `src/jobs.rs` and
`src/game/jobcar_act.rs`:
- **`job`'s new fields**: a point with `action: null` (`auto`: a bus stop, a pilot's landing) or `at: "wait"` (a
  mechanic waiting for a call) is drawn with its ring and its `label` on the sign, and offers no key; `hold_ms` up
  to 16 000; `foot: true`: in a car the corner says «Выйдите из машины» and the key does not count; `anim`: while
  the key is held on foot the player plays one of the game's in-place scenarios (Kerosene's list: `parcel` a
  clipboard, `garbage` a dustpan, `build` a hammer, `repair` a drill, `fish` fishing, `harvest` a rake; `chop`,
  `bags`: none fits, nothing), cleared when let go. All 13 jobs' points are the job's colour and map mark.
  `[rp]`: `job_level`, `job_xp`, `job_next_xp`, `job_bonus_pct`, `job_rating`, `job_order`, `job_order_title`,
  `job_fragile`, `job_crashes`, `job_limit_kmh`, `job_carried`, `job_batch`, `job_pending`, `job_route_title`,
  `job_route_stop`, `job_route_stops`, `job_vehicle` (the model), `job_vehicle_name` (as the player reads it; empty with an older server), `job_urgent_left_s` (counts down from `order.left_s`);
  `job_step`, `job_hint` as before (the server's).
- **The work vehicle** (`job_vehicle {job, model, name, plate, pos, trailer, again}`): made as a bought car is
  (the model streamed in, unlocked, without the Key Cloner), at `pos` on the ground found as a place's is (a few
  metres aside when the player stands there; a boat on the water near it), facing the player's way; a `trailer`
  that is a vehicle model of this game is made behind it and hitched (`ATTACH_VEHICLE_TO_TRAILER`, natives.h
  «inferred-high»). `{gone: true}`, a new one, or off the RP server: the old one and its trailer deleted once
  the player is not in it. Others see it as this player's own spawn. **Not done: the plate** — natives.h has no
  `SET_VEHICLE_NUMBER_PLATE_TEXT` (TODO in `jobcar_act`), the game's own plate stays.
- **A repair** (`vehicle_repair {id, pos}`): Kerosene's own (its menu's «repair», `vehicles.cpp`):
  `SET_VEHICLE_FIXED`, engine, body and tank health 1000, no dirt; on the vehicle nearest `pos` within 15 m, else
  the one the player sits in.
- **Lists**: `mech_calls` → `[rp_mech_call]` (`id, kind, title, name, dist_m, age_s, npc, fee, text, vehicle, x,
  y`; gone with the mechanic's shift), `mech` → `[rp_mech]` (`state, id, kind, x, y, client, mechanic,
  mechanic_uid, vehicle_id, vehicle, fee, rate`; `[rp] mech_seq` grows with each), `job_orders` →
  `[rp_job_order]` (with `job`), `[rp_job_contract]`, `[rp_job_route]`; `work` → `[rp_work]` (as F10 0.48.32 reads it: the
  vehicles' names as `vehicle`, `next_vehicle`, their models as `vehicle_model`, `next_vehicle_model`,
  `next_vehicle_level`; a line `kind = id|level|open|title` for each kind of order) and `[rp_work_kind]`
  (`job, id, title, level, open`).
- **Taxi**: `[rp]` `taxi_tariff`, `taxi_tariff_title`, `taxi_npc`, `taxi_to` (with `taxi_to_x`, `taxi_to_y`),
  `taxi_rate`; a ride for the city is the driver's (its `riding`/`done` keep the tariff and the passenger);
  `[rp_taxi_call]` + `tariff`, `tariff_title`, `npc`, `to`, `fare`.
- **F10's orders**: `rp_work` → `work {}`, `rp_job_orders` → `job_orders {}` (answered by the list),
  `rp_job_take kind=|contract=|route=`, `rp_job_vehicle`, `rp_mech_call kind=repair|tow vehicle= text=`,
  `rp_mech_accept id`, `rp_mech_cancel`, `rp_job_rate job=taxi|mechanic id stars tip`, `rp_taxi_call tariff=`;
  checked first (`no_kind`, `no_contract`, `bad_kind`, `no_vehicle`, `no_call`, `bad_stars`, `bad_tip`,
  `bad_tariff`), answered as the other `rp_*`.
- Checked: unit tests on the contract's messages (the bus's `auto` stop, an electrician's 12 s on foot, a
  mechanic waiting, the work vehicle's asks, the lists, the taxi's city ride, the orders). In game: to check (the
  vehicle's place, the trailer's hitch, the scenarios, the repair).

### linkoarts.28: a profession's uniform on a shift; a car's nitro on a key

The contract «РП-форма-нитро-мод-договор-15.12.md», agreed with server-core (rp-places-more 433fd71):
- **Uniform**: the server's `uniform {job, on: true, name, title, modmee: {jason?, lucia?}}` when a shift (courier,
  trucker, taxi) or a duty (police, EMS, lawyer) begins: the look worn is read from Modmee (`current_text`) and kept,
  also in `Multi\uniform_back.txt`, then the uniform's text (a whole Modmee file from the RP pack) is put on
  (`wear_text`). `{job, on: false}` (the end; a knockout or the jail end it too): the look kept is put back. A game
  closed in uniform: the look back 10 s after entering the RP world, unless the server says a shift goes on. No text
  for the player's lead: nothing changes. While it is on, saving the look and putting a saved look on answer
  `uniform_on` (a uniform never becomes the player's look). Others see it as any look. `[rp] uniform`,
  `uniform_title`. The pack's texts are taken in game (a Modmee slot saved, the file whole).
- **Nitro**: `nitro {charges, boost, recharge_s}` on a car in `vehicles` and in `ok vehicle_spawn`: the car made
  next for the garage carries it; at its wheel `nitro_key` (left Shift by default, a new setting; not E) pushes it
  forward for 2 s a charge (a few m/s more a second, up to 70 m/s); a charge comes back every `recharge_s`.
  `[rp] nitro` (`charges/max`), `nitro_ready_s`; `[rp_vehicle] nitro`. Its purchase is the server's (to come).
- Checked: unit tests on server-core 433fd71's messages (the uniform on and off, one lead's text, the pack's empty
  entries), the nitro's charges and their return. In game: to check (Modmee's entry, the push).

### linkoarts.27: no drop every few minutes; Home's lists and the balance kept over a redial

- **The drop**: on the RP server the connection broke every 1–6 minutes with «Указанные данные не могут быть
  расшифрованы» (`SEC_E_DECRYPT_FAILURE`) and was dialled again. The socket was read with a 5 ms read timeout,
  hundreds of times a second; on Windows a receive that times out may lose what arrived at that moment (Winsock:
  «the socket state is indeterminate»; the same cancelled receive is the `ERROR_IO_PENDING` seen under larp), and a
  TLS record missing bytes cannot be decrypted. The socket is now read without blocking and waited on with
  `WSAPoll`; writes stay blocking. A test sends 3000 frames of every size in bursts and halves, read with 1–10 ms
  waits: all whole and in order.
- **Home's «Недвижимость» and «Гараж» after a redial**: the greeting emptied them and nothing asked again (the
  server sends no `char` for a character already chosen). `properties` and `vehicles` are asked for again when the
  character is kept (once, not twice after a dial that failed).
- **Mur tokens**: a sign-in again to the same server as the same account by the server's token (its `auth_ok` has
  `mur_tokens: null` until MurCHAT answers) keeps the last balance known, and a `profile` with `null` does not clear
  it.
- Checked with a bot against server-core 1a98dde and a MurCHAT stand-in: the server stopped and started again under
  the bot: signed in again, `rp properties`, `rp vehicles` asked, `mur_tokens=100` all along; a TLS greeting from the
  RP node read through the new read. The long session over TLS is the game's: to check in game.

### linkoarts.26: no stutter from another player's street; RP places drawn only where they are seen

The owner's test on the RP server (15.12, rp-law 1a98dde, build 0.48.30):
- **The stutter** (`load: … the longest 830.2 ms; the slowest parts: street in 829.7 ms`, then 200–400 ms every
  10 s) was not the RP places: it was the copies of the host's street. The host played 470 m away; each of its
  24 peds and cars was made there, where this game has no world loaded, taken away by the game soon after and
  made again 2 s later, each create holding the mod's pass for its frames. Now the copies of the host's street
  and of the players' spawns are made only within 150 m of the player (taken away past 180 m), one the game
  takes away within 10 s of being made waits 15 s, and this game's own street is quieted only when the host's is
  drawn near. The creates (those copies, their drivers, the other players' doubles) run over the next passes
  instead of waiting frame by frame inside one (`players 231 ms` too).
- **Signs and rings**: the game's projection answers for a point behind the camera or off the screen too,
  pressed to the screen's edge: a sign at the bottom all the time (even in the pause menu), «…а Джейсона» cut at
  the left, a ring's dots over the sky and through houses. A point is now drawn only in front of the rendered
  camera and inside the screen; a sign only within 45 m (whole to 30 m) and with nothing between the camera and
  it (a line-of-sight probe a place every 0.2 s, at most 2 a pass), fading in and out instead of blinking; the
  ring only within 25 m and in sight, with a light of the place's colour on the ground under it (the game's own,
  hidden by walls). Nothing is drawn while the game's clock stands (pause).
- **Reachable points**: a place's point is put on the ground near the player's level (from the server's height
  and from the player's, the one nearest the player); the key works within 3 m of it (the server's radius when
  smaller) and 2.5 m in height; the sign is 1 m over the point. The log says each point found near
  (`places: <name> (x y): the point on the ground at z … (the server's z …)`), for the server's coordinates.
- **Marks on the map**: first put 5 s after the player is in the RP world (the ones put the moment the script
  thread first ran were said «shown» and never seen), looked for every 5 s and put again when the game took them
  away (`rp: N of M marks were gone from the map: put again`). One line for all (`rp: marked on the map: 73 of 73
  places`). A blip's own name is not possible (no native for it on 1.0.2.1).
- **Mur tokens**: after a sign-in by the server's token, MurCHAT's balance comes in a `profile` a moment later;
  when it came while the mod waited for the lobby's answer it was dropped (`[account] mur_tokens=` empty,
  «Mur-токены —» in Home). What comes in that wait (`profile`, `notice`, `places`, `char`, `homes`, `chat`) is now
  handled as the session starts.
- Checked with a bot against server-core 1a98dde and a MurCHAT stand-in: the balance there after 12 of 12 sign-ins
  by the server's token (.25: 4 of 6). The rest is the game's: to check in game.

### linkoarts.25: «Нет входа на сервер» once, and a wait for the launcher's token

- A server that wants a sign-in, with no token at all in this game: «Нет входа на сервер: откройте лаунчер,
  войдите через MurCHAT и нажмите «Играть»» once on the screen and as `[account] auth_message` for F10; the
  mod then dials again only when the settings file changes (the launcher's new token), F10 orders, or after
  10 minutes, not every 30 s.
- The longer waits after `auth_required` and `mod_outdated` work again: the lobby search wraps those words
  («no node knows lobby X (…)»), which the old check missed.
- Checked with a bot against server-core 1a98dde: one dial with no token, then quiet; the token written, it
  signed in at once.

### linkoarts.24: with server-core's law (1a98dde): the car shop, its places, aircraft from the garage

- `car_shop {list}` as `[rp_car]` (F10 0.48.28's «Автосалон»).
- server-core's new places (`exam`, `apply`, `court`, `dealer`) with their marks and colours; its delivery
  points (`step: "deliver"`) only as the shift's own point, not a map full.
- A garage's aircraft (`ok vehicle_spawn {item: "spawn_air", air: true}`) made as a bought one is.
- Checked with a bot against server-core 1a98dde: the places, `property`/`garage`, `[rp_property]`, the election
  started from the console (`election=nominate`, the fee, the time left), the car shop.

### linkoarts.23: no «Задержан» of the game's, the stars to the server, the convoy, the panel

world-sync's contract «РП-полиция-выборы-панель-мод-договор»:
- **The game's arrest off** on an RP server: the law may not arrest the player (`LAW::_SET_CAN_LAW_ARREST_PED`,
  set again every 2 s), an arrest the game begins anyway is reset (`IS_PLAYER_BEING_ARRESTED` →
  `RESET_PLAYER_ARREST_STATE`); the stars stay and go to the server (`wanted {stars}` when they change).
- **The convoy**: `escort {by}` — the cuffed player keeps a step behind the policeman; `seat {in, seat}` —
  in the back of the copy of his car (the cuffs no longer take a player out of it). The police's
  `rp_escort` / `rp_seat` / `rp_unseat` and the chat's `/escort`, `/unescort`, `/seat`, `/unseat`; a
  detainee's `/lawyer` and `/silent`.
- **The panel** (`crate::rppanel`): `rp_panel {part, keys, sections, marks}` — whatever the server shows in
  Home / F10 (elections, the licence test, applications, the arrest, the lawyer's calls, the suspects), with
  `dist_m` from a section's `pos` and marks on the map; a mark with a `radius` is an area (the police's search
  circle, `BLIP_ADD_FOR_RADIUS`). F10 0.48.26–0.48.27's orders go through as they are, without `rp_`.
- **Property and the garage** as server-core's `estate.rs` sends them: `[rp_property]`, `[rp_owned]`,
  `[rp_vehicle]`, `property`, `garage`; a car out of the garage (`ok vehicle_spawn {model}`) put beside the
  player as a bought one is.
- **The car shop** (F10 0.48.28): server-core's `car_shop {list}` as `[rp_car]` (`model`, `name`, `group`, `price`).
- **server-core's places**: `label`, `step`/`hint`, `menu` (`[rp] open` for F10 to open the bank, the city
  hall or the car shop), a refusal `too_far` with the place to go to (the waypoint), `heal {}`.

### linkoarts.22: the RP places in the world: rings, signs, the key to hold, the route

`crate::places`, `game::places_act` (world-sync's contract, «РП-места-таблички-клавиши-мод-договор»):
- **Where from**: `welcome.rp.places` and `places {list}` (`id, kind, name, pos [x, y, z|null], radius, sign,
  action, args, key, hold_ms, prompt`), the shift's point (`job.point`, with the same `action`… when its
  delivery is by a key) and the homes (to rent, and the one rented).
- **The map**: a mark for each, by kind, with the styles and icons Kerosene saw drawing (`blip_taxi`,
  `blip_cash`, `blip_car`, `blip_lock`).
- **The world** (the overlay, like the names over heads): a ring of the place's radius on the ground (within
  45 m) and a sign over it, its name in the kind's colour and what is done there, seen from 80 m, whole to
  50 m, then fading, smaller the farther.
- **The key**: in the ring of a place with an `action`, «Зажмите E — …» in the top right corner with how long
  it is held; held to its end (`hold_ms`, 1 s), the op goes to the server once (`{op: action, payload: {rid,
  id, …args}}`, a refusal said in the chat), then a pause of 2 s and the key let go first.
- **The route**: the shift's point is the game's waypoint (`_SET_NEW_WAYPOINT_AT_COORD`, three plain floats),
  so the game draws the way; arriving is told in the corner. F10's `rp_mark` (`what`, `id`) puts it on any place
  (`ok` or `error:no_place`).
- **status.ini** (F10 0.48.26): `[rp]` `job_step` (`go`, `hold`, `wait`), `job_key`, `job_dist_m`, `job_hint`;
  `[rp_place]` `id`, `kind`, `name`, `sign`, `kind_title`, `key`, `dist_m`, nearest first.

### linkoarts.21: the money on screen, the lobby's places, Home's homes and faction

- **Money**: after each write of the cash the game's own HUD message (RVA 0xB7CA60, `(total, cash, stash,
  bank)`, checked by its first 12 bytes like every other address) is sent with the balances read again, as
  the game's wallet-changed handler (0xB7C840) does; the log says `HUD told true|false`. The wallet's check
  of a page asks the working set first, not VirtualQuery (13–45 ms in the game's large regions).
- **The places** in the bar at the top: the node's `max_players` of `lobby_info` / `lobby_created`
  (LinkoArts' RP server: 100), not the 30 the mod asks a lobby for; `status.ini` says it as `max_players=`.
- **Homes and the faction** (server-core 383d94c sends `homes` and `faction` only when asked): asked for once
  with the character on a server with the city, so `homes_days_max` and the faction's list are there when Home
  opens.
- The log's greeting counts server.toml's `rules` and says an RP server's own come with the pack.

### linkoarts.20: the RP city: taxi, police and EMS, homes, the phone

server-core's `claude/rp-quick` (383d94c), `crate::rpcity`:
- **The map**: a taxi's pick-up for its driver (until the ride begins), the calls to the police, EMS and
  taxi of the last 10 minutes, the rented home, with the job's point (styles Kerosene saw drawing).
- **Handcuffs** (`cuffed`): the game's own flag on (`CUFF_PED`, `SET_ENABLE_HANDCUFFS`), and while on: no
  car (taken out of one), nothing in hand, no attack, aim or jump.
- **Orders** (`command=rp_*`, answered in `[rp] answer` as before): `rp_duty` (`on`), `rp_faction`,
  `rp_faction_invite` / `rp_faction_rank` / `rp_faction_kick`, `rp_cuff` / `rp_uncuff` (`uid`, `name` or the
  nearest), `rp_police_fine` (`amount`, `reason`), `rp_sms` (`to`, `text`), `rp_call` (`service`: police, ems,
  taxi; `text`), `rp_taxi_duty` / `rp_taxi_call` / `rp_taxi_accept` (`id`) / `rp_taxi_end` / `rp_taxi_cancel`,
  `rp_homes`, `rp_rent` (`id`, `days`), `rp_rent_end`, `rp_contacts`, `rp_contact_add` / `rp_contact_remove`.
- **status.ini**, as F10 0.48.24 reads it: in `[rp]` `taxi`, `taxi_duty`, `phone`, `taxi_*` (the ride),
  `faction`, `faction_title`, `rank`, `rank_title`, `on_duty`, `cuffed`, `cuffed_by`, `home_id`, `home_name`,
  `home_left_s`, `homes_days_max`, `sms_seq`, `dispatch_seq`; sections `[rp_taxi_call]`, `[rp_member]`,
  `[rp_home]`, `[rp_contact]`, `[rp_sms]` and `[rp_dispatch]` (the last 20 each). An SMS and a call are said
  in the chat too.
- **The chat** (F10 has no cuffs and no police fine): `/cuff [имя]`, `/uncuff [имя]`,
  `/fine <паспорт> <сумма> <причина>` (the passport from the names over heads; without one, the nearest),
  `/sms <паспорт> <текст>`, `/911 <текст>`, `/ems <текст>`, `/taxi`.

### linkoarts.19: RP jobs, papers, the passport, the chat's commands

- **The courier** (server-core's `jobs.rs`): `command=rp_job_start` (`job=courier`) and `rp_job_stop`; the
  server's `job` puts the delivery point on the game's map (a `blip_style_objective` mark, Kerosene's way of
  adding and removing one) and in `status.ini`'s `[rp]` (`job`, `job_title`, `job_active`, `job_point`,
  `job_x`, `job_y`, `job_pay`, `job_earned`, `job_deliveries`, `job_hour_left`); the end of a shift takes
  the mark away and keeps what it earned. The jobs there are: `[rp_job_kind]` (`id`, `title`). The game has
  no native to set a waypoint or a route: the player sets one on the mark.
- **Papers** (server-core's `papers.rs`): `[rp]` `licenses` and `fines_due`; `[rp_license]` (`kind`,
  `title`, `price`) a licence there is; `[rp_fine]` (`id`, `amount`, `reason`, `by`, `at`, `due_s`) a fine
  unpaid (asked for once when one is owed); `command=rp_license_buy` (`kind`) and `rp_fine_pay` (`id`).
- **The passport**: `command=rp_show_passport` (`uid`, `name`, or the nearest player) shows it; one shown to
  this player goes to the chat and to `[rp_passport_shown]` (`seq` grows with each).
- **The chat's commands** on an RP server: `/s`, `/w`, `/say`, `/me`, `/do`, `/try`, `/b`; `/pass [имя]`,
  `/pay <паспорт> <сумма>`, `/give <сумма>` (to the nearest player) and `/help`. A command refused, at once
  or by the server, is said in the chat.
- **Single player** (LinkoArts Launcher 0.8.22 loads the mod there again, with an empty
  `VICTORY_SAVES_PROFILE`): the mod is there for Home's «Сменить персонажа» (Jason or Lucia, through
  Kerosene) and nothing of the online is done: no server and no lobby, whatever `settings.ini` says; four
  times a second the player's model and car, whether they are in the world, and the swap, nothing else
  (the `load:` line says what that costs, every 10 s); F10's online orders are refused (`solo`);
  `status.ini`'s `[account]` holds only `accounts=off` and the lead's keys.

### linkoarts.18: «Мои облики»

- The account's saved looks (server-core's `looks`: 5, 15 with Mur+) go to `status.ini` for F10's Home:
  `[account] looks_most`, `look_answer`, and a `[look]` section each (`id`, `name`, `lead`, `worn`).
- F10's `command=look_use`, `look=<id>` puts one on for nothing: the server gives the look, and it is put on
  through Modmee's look entry when LinkoArts' build of Modmee has it (`MODMEE_LOOK_API`: the same path as
  Enter in «Сохранённые персонажи»), else the mod's own way, as at the sign-in. Refused at once when the
  player is not in the world, knocked out, jailed or in a vehicle (`look_answer=<id>:error:<code>`).
- A character saved on the server carries Modmee's text of the look worn, its name and the lead, when that
  entry gives them within 5 s. The other players see the clothes, the body, the size and the face's bones
  as before (the skin tone and hair colours are Modmee's own and stay on the player's screen).
- `story_debug` (off by default, never on a server with accounts): script threads with their name hash,
  `exit`, `save`, `savestatus`, `setmoneyraw`, for the research of a server without the story.

### linkoarts.17: a server only on its own saves

- What a server with accounts puts on the player (its money, weapons, place, look, Jason or Lucia) reaches
  the game's saves through the game's own autosave. The build keeps them apart by a saves profile chosen at
  the start (`LARP_SAVES_PROFILE`, which LinkoArts Launcher sets as `VICTORY_SAVES_PROFILE`): `rp` for the
  RP server, `online` for another server with accounts, the single-player saves otherwise. The F10 «Online»
  tab joined another server in the game, so an RP character was written into the official server's saves
  and the other way round, or into the single-player ones.
- F10 now joins the RP server only on the profile `rp`, any other server only on `online`; else it does not
  join and says «Чтобы играть на этом сервере, запустите его из лаунчера (у него свои сохранения)».
- A start with no such variable at all (an older launcher, or the game started without it) is not refused,
  but says once «Обновите лаунчер, иначе онлайн запишется в сюжетные сохранения».

### linkoarts.16: no stutter every second online

- Whether the game's memory may be read is asked of the working set (`QueryWorkingSetEx`, about a
  microsecond), not of `VirtualQuery`: in the game's region of gigabytes that one walks the page tables to
  the region's end, 13 ms (2 GB) to 45 ms (6 GB) a call. The read of the player's own body made 15 of them
  once a second online, 90-185 ms of the game's script thread: a stutter every second. The game's money,
  the copies' bodies and the world's state were read the same way. A page not in the working set is still
  asked of `VirtualQuery`.
- The player's own body is read every 5 s (each second while a look is previewed), not every second.
- A pass of the bodies longer than 5 ms is said in the log (`shape: a slow pass`), and the lobby's
  `load:` line still says the longest pass every 10 s.

### linkoarts.15: Windhawk is not a mod of the game

- A plugin is now what the game loads from ViceHook's folder, from the game's own `mods` and `plugins` folders
  (the runner's and the build's, at any depth) and from larp's `%LOCALAPPDATA%\larp\mods`, plus any `.asi`.
  Before, a file from any folder named `mods` or `plugins` anywhere on the disk was one, so Windhawk's modules
  (`C:\ProgramData\Windhawk\Engine\Mods\...`, put into every process to change Windows' looks) went to the
  server as plugins and it turned the player away (`forbidden_mods`). They are `other` now: checked against
  the server's deny list only. Known trainers and cheat menus are still found by name wherever they are.
- A module whose name is longer than the server takes (120 bytes) is not sent among `other`: such a name
  turned the player away too.

### linkoarts.14: signing in to the RP server

- MurCHAT's pass for the RP server (`mur_token_server=rp`, LinkoArts Launcher 0.8.10) goes to the RP server's
  address (`https://linkoarst-murchat.ru/linkoarts/rp`), as `official` goes to the official one's. Before, it
  went only to a server greeting as `rp`, which the RP server does not, so it was never sent and the server
  turned the player away (`auth_required`) every 30 s. A host's own server calling itself `rp` is not given it.

### linkoarts.13: the RP server, no cheat menus, Jason and Lucia

- **RP servers** (`welcome.mode = "rp"`): a character (name, birth date, sex, passport) is made or chosen
  before any lobby, in the build's window. RP names over heads; a knockout instead of the game's death, with a
  medic, a revive by another player and a hospital for a fee; the admin's jail in the real prison (no jump,
  climb or vehicle, let out at the RP pack's exit or the spawn); RP cash and a bank account on the server
  (deposit, withdraw, give cash, transfer by passport, offers), its money log in Home's «Деньги», read again
  after every change of money; RP chat channels. The windows read `[rp]`, `[rp_log]`, `[rp_near]`,
  `[rp_offer]` in `status.ini`.
- **RP pack**: the server's `welcome.pack` is checked against `rp\pack.json`, said in `hello.pack`.
- **No cheat menus on our servers**: what is loaded in the game goes to the server (`modules`) after its
  greeting, before any lobby and every 2 minutes from then on, the character's window too; ViceHook's console
  and reload keys are off there. A server that refuses the list (`forbidden_mods`) is said to the player, and
  dialled again after a minute. Modmee's live copy of its core is told as `modmee_core.dll`.
- **Looks not taken on our servers**: animals and children (`forbidden_peds.txt`).
- **Money of the game the server does not see** is held at its least on our servers: the stash, and on an RP
  server the bank too.
- **Jason or Lucia** from Home's «Сменить персонажа», through Kerosene's `switch_lead` (Kerosene's addon API
  1.2, LinkoArts' Kerosene build); the lead is kept on the server with the progress and given back at the next
  sign-in. Not while knocked out, jailed or in a vehicle.
- **The spawn** is on the ground near the height the server gives, not on a house's roof over it.

### linkoarts.12: wanted stars shared again

- Each player's wanted stars were read with the ped instead of the player's index, so every game sent 0 stars
  and the police near a wanted player never came to the others. Now read by the player's index, as Kerosene does.

### linkoarts.11: no shapes stutter, money without a bank item

- The body of one's own character was read with one memory check per body control (171 system calls a
  second, 130-220 ms passes); now one check per list. The search for Modmee's copies (seconds, every 5 s, with
  other players in the lobby) is one check per section.
- A save with no bank item (the shared online start): the wallet holds up to $20 000 and is topped up from the
  server after each spend; the rest stays on the server (`money_game=` beside `money=` in `[account]`).
- Research orders (`story_debug`, `Multi\debug.txt`) are never obeyed on a server with accounts.

### linkoarts.10: no crash when the plugins are reloaded

- Reloading the plugins (ViceHook's reload key, Insert by default, or Kerosene after a language change)
  crashed the game a moment later: a thread of the old `Multi.asi` woke up in the unloaded image. Now
  `Multi.asi` stays pinned in memory; the old copy leaves the lobby, lets the connection go and goes quiet,
  and the new copy takes over (one connection at any moment). The log says «hot reload: copy N …».

### linkoarts.9: LinkoArts Online stage 2 - purchases, chat, progress, admin panel

- **Purchases for Mur tokens** from the build's Home menu: a car, bike or boat (`spawn_car`), a helicopter
  or plane (`spawn_air`), a teleport to a place or the map waypoint, game $ (`money_s/m/l`). The lists are in
  `mods\Multi\perks.ini` (written from the mod's own copy when missing). A bought thing is carried out once per
  the server's `grant`; the waypoint is checked before anything is charged.
- **Progress kept by the server** on a server with accounts: place, heading, health, armor, weapons and $,
  sent every 30 s and on leaving, put back once per entry. The game's $ is the server's (cash up to $10 000,
  the rest in the bank, so the story's $20 000 wallet limit cuts nothing); a first entry starts with
  $1000 and nothing from single player, at the server's spawn point, with the whole map revealed.
- **Lobby chat and notices** (`chat`, `notice`, players joining and leaving), the **admin panel's** side
  (players, reports, warn, mute, kick, ban, go to), `daily_left`, the free spawn point.
- `multiprobe`: `--buy`, `--progress`, `--admin`, `--admin-do`, `--say`, `--near`.

### linkoarts.8: LinkoArts Online servers, passengers, world sync

- **A LinkoArts Online server** greets the player (`welcome`: name, text, rules), signs in by nick and
  password or a MurCHAT token, keeps the character, has a player menu on **Home** (character, shop,
  players, rules, report, settings) and says which Kerosene features it locks (`welcome.locks`, read by
  the LinkoArts edition of Kerosene). Servers of other kinds are as before.
- **Passengers:** F at another player's car takes a free passenger seat; every game shows the
  passenger in that car (`ps {o, s}` instead of a car of one's own).
- **World sync:** cars' doors, sirens and damage, each player's wanted stars, police near a wanted
  player, reloads and grenades on every screen.
- The game's lists are read with one system call per list; the stutter fix of linkoarts.7 is in.

### The release a server sees, and the timing of each part of a pass

From `linkoarts.6` the mod tells the server its LinkoArts release in `hello` (`"linkoarts": 6`, taken
from the tag GitHub Actions builds it from; 0 for a local build). A LinkoArts server started with
`--min-mod <n>` (and the server LinkoArts Launcher runs for a host, at the host's own release) turns
an older one away with the error `mod_outdated`, shown in F10 and the status line; the mod then asks
again only every 30 s. LinkoArts Launcher brings the mod to its newest release at every Play.

The log's `load:` line, every ten seconds, names the three slowest parts of the script pass when one
took 0.1 ms or more (`the slowest parts: street 12.0 ms, ...`): what a stutter of the mod is made of.
The first line says the release: `Kerosene Multi 1.1.1 (LinkoArts release 6) on america`.

### Controlled from LinkoArts' interface, not Kerosene's menu

In this version the mod has **no page in Kerosene's menu** (no Addons > Kerosene Multi, no public
lobby page) and takes **no key for a menu**. It is driven from:

- **LinkoArts build's F10 → Linkomods → «Пати»** (Party): switch on/off, create a private or public
  lobby, join by code, pick a public lobby, leave, refresh the list, see who is in the lobby;
- **LinkoArts Launcher's Mods page**, which edits `Multi/settings.ini` (re-read once a second).

**Players' names above their heads:** each lobby player's name is drawn over their double, smaller
and fainter farther away, none past 150 m (`names=1` in `settings.ini`; F10 → Linkomods → Kerosene
Multi → «Ники над игроками» turns it off).

The mod's own keys are only the status line's `hud_key` (F8 by default) and the player list's
`players_key` (held). It is still a Kerosene addon, but only to receive Kerosene's spawn events (see
below). The author's sections [Playing](#playing) steps 2–4 and
[The menu (Addons > Kerosene Multi)](#the-menu-addons--kerosene-multi) describe his version, not this one.

The files, all in `mods\Multi\` beside `Multi.asi` (plain `key=value` text, UTF-8):

**`command.ini`** — one order, written by F10 (write it to a temporary name and rename it, so it is
never read half-written). The mod looks for it every 250 ms, acts once per new `id`, deletes it, and
ignores a file without an `id` and an `id` equal to the last one it answered. A file older than 30 s
(left behind while the game was not running) is answered `stale` and not obeyed.

```ini
id=1733850000123          ; any text up to 64 characters, new for each order
command=join_room
room=public::abc          ; join_room: the full id from lobbies.ini
node=rs-eu-fr-one         ; join_room: the node from lobbies.ini (may be empty)
```

| `command` | keys | does |
|---|---|---|
| `create_private` | – | leave the lobby, create a private one (a 6-character code) |
| `create_public` | – | leave the lobby, create a public one (listed, no code) |
| `join_code` | `code` | join a private lobby by its 6 letters/digits |
| `join_room` | `room`, `node` | join a listed public lobby |
| `leave` | – | leave and stay out until another order |
| `refresh` | – | fetch the public lobby list once (`lobbies.ini`) |
| `enabled` | `value` = `1`/`0` | switch the mod on or off |

Creating or joining while the mod is off switches it on first. Each order is kept in
`settings.ini` (`enabled`, `lobby_code`, `lobby_public`, `lobby_room`/`lobby_node`; `leave` clears
the lobby), so a restart does the same. The outcome goes into **`status.ini`** as
`command=<id>:ok` (taken; the result of a join shows in `state`, `code`, `room` a moment later) or
`command=<id>:error:<reason>` (`bad code`, `no room`, `full`, `bad value`, `no command`,
`unknown command`, `stale`); the line is `command=` until the first order. All other keys of
`status.ini` are as before.

**`lobbies.ini`** — the public lobby list, written whole (temporary file + rename) each time it is
fetched: when the mod is switched on (startup included) and after `refresh`, never on its own while
you play (at most one fetch every 3 s).

```ini
[list]
state=ok                  ; loading, ok, or error:<reason>
updated=1733850000        ; unix seconds this file was written
count=1
[lobby]                   ; one per listed lobby
room=public::abc          ; give it to join_room as is
node=rs-eu-fr-one
players=3
max=8                     ; 0: unknown
open=1                    ; 0: full
name=abc   3/8   open   crack
class=crack
region=eu-fr
status=open
```

(The `;` notes above are explanation only: the real file has none.) While `state=loading` or
`error:...` the `[lobby]` sections are the last list fetched. In `command.ini` a note after a value
is allowed when a space or tab comes before the `;`.

### Other changes

- **What a player spawns from Kerosene's menu reaches the lobby.** The author's Kerosene addon
  ([`src/addon.rs`](src/addon.rs), addon API 1.1, Kerosene 0.10.0 and later) also subscribes to
  `KEROSENE_EVENT_ENTITY_SPAWNED`. A client sends the peds and vehicles Kerosene made for it that
  still exist (16 nearest within 400 m) on a packet of its own, `{"t":"o","o":[...]}`, as often as
  the street (`ent_hz`); every other player draws them as puppets, one set per player, the way a
  client draws the host's street, and the host leaves them out of its street. The host's own
  spawns already go in its street, so it sends none: a lobby with the author's version still sees
  them as before, and that version ignores the new packet. Without events (a Kerosene before
  addon API 1.1) spawns stay local, and Kerosene's log says so.
- **The other players look as they do in their own game.** The state packet carries the model of
  the player's ped (`"pm"`, hex text like the author's other model keys); the puppet is made of it
  (on foot) and falls back to `ped_model` when this game will not make it within ten seconds.
- **Who is in the lobby, and where they are,** in `Multi/status.ini` for LinkoArts' F10 (its Party list): a
  `[player]` section each, `state` = `playing` (packets come), `lost` (none for 3 s), `connecting` (in the lobby,
  still loading) or `left` (in the last minute), and `me` = this player's name.
- **A public lobby can be shared through MurCHAT:** with no code, `Multi/status.ini` also has its `room`
  and `node_id`, which LinkoArts Launcher turns into an invite friends can join.
- **The status line's key is a setting**, `hud_key` (F8 by default; wherever this README says `F8`, it
  is this key): a LinkoArts build uses F8 for its car camera, and its launcher sets F3.
- The addon is listed in Kerosene as "Kerosene Multi (LinkoArts)", with no page of its own.

LinkoArts' own walking pace for remote players (from two packets apart, aimed ahead) is gone since
the author's 1.1.1: his interpolated puppets and walk tasks (`gait`) do the same job.
Releases are built by GitHub Actions from this branch
([`.github/workflows/release.yml`](.github/workflows/release.yml)), free.

---

Co-op for America on ViceHook: the players of a lobby see each other in free roam.
Built as `Multi.asi`, installed beside `ViceHook.dll`.

This repository is **the mod only**. [Kerosene](https://kerosene.gg), the menu that loads ViceHook and
carries the mod's page, is a separate project: nothing here needs its sources,
and nothing here is part of the emulator.

There is no server of ours. The [ROCKNITE](https://online-services.rocknite-studio.com/nodes.json)
nodes relay each player's packets to the other members of the lobby, which is
what makes it work behind NAT without anyone hosting anything.

Inside a lobby one player is the **host**: the one who created it. Its game also
owns the world the others copy — the clock, the sky and the wanted level — so the
police and the time of day are the same on every screen. Each client stays the
only authority on its own ped; nobody is authoritative on the pedestrians, the
traffic or the story, which each game simulates from its own save.

## Playing

1. `./install.sh` builds and installs `Multi.asi` + `Multi/settings.ini` in the
   prefix's mods folder (`%LOCALAPPDATA%\victory\mods`).
2. In game, open Kerosene's menu, then **Addons > Kerosene Multi >
   Multiplayer**: that is the mod's page. The mod ships **off** (`enabled=0`),
   so nothing is dialed out until that switch is on.
3. Create a **private lobby** from that page: it shows its 6-character code
   (top of the screen, and `ViceHook.log`). Or create a **public** one, which
   has no code and appears in everyone's lobby list.
4. The others join it from the same page — `Join with a code`, or `Public
   lobbies` for the listed ones.

The player who created the lobby is the **host** and says so on the status line;
the others are `client`s and copy its world. A lobby made by two players who both
left the code empty is two lobbies: the code is what puts everyone in the same
one.

Prerequisites: ViceHook.dll already installed in that mods folder (it comes
with Kerosene), a Rust toolchain with the `x86_64-pc-windows-msvc` target, and
an MSVC SDK for `lld-link` — taken from `$KM_MSVC_SYSROOT`, or from the
emulator's `deps/msvc`, two directories up when this checkout sits in its
`apps/` (or beside it, standalone). The prefix is `$WINEPREFIX` or
`--prefix DIR`: for the emulator in `VIctory-xmem-kerosene/`, that is
`--prefix local/prefix`.

No account is needed. A player without one is placed in the node's `crack`
lobby — the protocol's anonymous class — and that is what the mod joins. The
node list carries `america` (the product id this mod asks for; `gta-vi` was the
one it used before), so the id is the plain string.

The game itself has to reach the network. The VIctory launcher starts it in a
network namespace with no interface — nothing it loads can dial out — so a mod
that does fails on every address, IPv4 included. Set `VICTORY_NET=1` in the
emulator's `run.conf` (or run `VICTORY_NET=1 ./run.sh play` once).

`F8` shows and hides the status line (the page's `Status line` row does the
same, and remembers it). It sits at the top centre, in a box of a fixed width,
and says what matters at a glance: the lobby code, how many players are in it,
whether you are the host or a client, and the node. **Hold `players_key`** —
`alt` by default — to list who is there; let go and the list goes away again.
Any key name works (`tab`, `shift`, `f7`, `p`, `0x12`).

## The menu (Addons > Kerosene Multi)

The mod is an **addon**: Kerosene's own menu carries it, under
**Addons > Kerosene Multi > Multiplayer**. The public lobby list is one row
further, on its own page. There is no second menu of the mod's own any more:
the status line and the player list are all it draws in the game.

| Entry | What it does |
|---|---|
| `On` | The switch. Off: nothing is sent, no ped is drawn. It is `enabled=` in the file, so it survives a restart. |
| `Status line` | Hides the line at the top of the screen (the same as `F8`), and remembers it. |
| `Name` | Your name, as the others see it. Changing it disconnects you from the lobby and dials **that same lobby** again under the new name — by its code if it is private, by its id if it is public. If the lobby no longer exists (host gone, last player left, admin deleted it), it does **not** make a new one: you stay offline until you pick a lobby. |
| `Create a private lobby` | A lobby of your own with a 6-character code, shown at the top of the screen. |
| `Create a public lobby` | A lobby of your own, listed for everyone: no code. |
| `Join with a code` | Type a private lobby's 6 characters. |
| `Public lobbies` | A page of its own: id, players, full or open, class. `Refresh` asks the nodes again, and the list keeps itself fresh while Kerosene's menu is open (the service publishes it with a 30 s ttl). Picking a row joins it on the node that hosts it. |
| `Leave` | Leave the lobby and stay out until you pick another. |
| `State`, `Players` | What the mod is doing, and who is in it, live. |

Kerosene keeps the keyboard while its menu is up, so the game does not walk,
drive or fire behind it; the mod itself never takes the keys any more.

## Giving it to someone else

The mod is **one file**: `Multi.asi` — the release build
(`target/x86_64-pc-windows-msvc/release/kerosene_multi.dll`), copied under that
name — plus `Multi/settings.ini` beside it. There is no separate `.dll` to hand
over: the `.dll` and the `.asi` are the same file, and ViceHook loads plugins by
extension.

What they need besides that:

- `ViceHook.dll` in the same `%LOCALAPPDATA%\victory\mods` (it comes with
  Kerosene, and the mod does nothing without it), with the game running through
  the VIctory launcher;
- a game that can dial out: `VICTORY_NET=1` in the emulator's `run.conf` (see
  above; the sandbox has no network interface otherwise);
- your 6-character code in `lobby_code=`.

Nothing to build on their side, and no account.

## Addon, not a patch

The mod used to patch a **Multiplayer** page into Kerosene's own sources
(`Kerosene/src/multi.cpp`). Kerosene 0.10 dropped that page and grew an addon
API, so the mod is a plain addon now: nothing of Kerosene is edited, and a
Kerosene update no longer takes the page away.

The two still share no memory. The page writes `Multi/settings.ini`, which is
re-read here once a second (a change drops the session and redials with it), and
it reads `Multi/status.ini`, which the mod rewrites once a second. Editing
either file by hand does the same thing.

## What it syncs

| | |
|---|---|
| Position, heading | 20 times a second (`sync_hz`), walked frame by frame between the last two packets |
| Health, alive/dead | each packet |
| Remote player | a ped of `ped_model` (the protagonist by default), invincible, drawn along the segment its two last packets describe instead of jumping at each one |
| A player in a car | the car crosses over with them: model, position and heading in the packet, rebuilt and driven on the other side |
| Clock, weather, wanted level | read in the host's game, in every packet, applied by the clients |
| Host / client | the player who created the lobby owns the world; the status line says which one it is |
| Pedestrians and vehicles near the host | its own nearby list, 24 nearest within `ent_radius`, `ent_hz` times a second, rebuilt as puppets |
| Their gait and their drivers | every replicated ped walks its own way with `TASK_GO_STRAIGHT_TO_COORD`, every replicated car holds a driver who drives it with `TASK_VEHICLE_DRIVE_TO_COORD` (`peds_walk`, `drivers`) |
| Not (yet) | weapons, damage, what the peds and the drivers decide on their own, the mission and the story |

The **host's game is the clock, the sky and the police for everybody**: it reads
`GET_CLOCK_HOURS` / `GET_CLOCK_MINUTES`, `GET_NEXT_WEATHER_TYPE_HASH_NAME` and
`GET_PLAYER_WANTED_LEVEL` and puts them in its packets; a client applies them with
`SET_CLOCK_TIME` (when the two drifted more than five game minutes apart),
`SET_WEATHER_TYPE` (when the weather changed) and
`CLEAR_PLAYER_WANTED_LEVEL` + `VI_RAISE_PLAYER_WANTED_LEVEL` (that one only
raises, hence the clear first). The game then sends its own patrols after every
player from the same wanted level, so a chase in one place is a chase on both
screens. The other side of that: a client's own crimes do not raise its stars —
the host's level is the one that counts.

## The host's street

The pedestrians and the vehicles are replicated the same way the clock is: the
host reads the list its own game keeps of what is around it
(`GET_PED_NEARBY_PEDS` / `GET_PED_NEARBY_VEHICLES` — those do not fill the buffer
they are given, they write a pointer to the game's managed array in its first
cell, the layout Kerosene read in game on 2026-12-02), keeps the 24 nearest
within `ent_radius`, and sends them `ent_hz` times a second. A client
`REQUEST_MODEL`s each model, creates a puppet through the game's own async
create — peds and vehicles both, the vehicle cells being Kerosene's — and
deletes it when the host has not had it for three packets.

What moves them is the game, not this mod. A puppet that is only placed every
packet slides: the model has no gait. So a replicated pedestrian is given
`TASK_GO_STRAIGHT_TO_COORD` towards the packet's position, with a move-blend
ratio derived from how fast the host's ped is going (under 1.4 m/s it walks,
above it jogs, above ~4 m/s it runs), and it is re-tasked only when the packet
has moved more than `WALK_STEP` — re-tasking every frame would restart the gait
every frame. A replicated car gets a driver: an ambient ped is spawned, seated
with `SET_PED_INTO_VEHICLE` in the driver's seat, its engine is turned over with
`SET_VEHICLE_ENGINE_ON`, and it is told `TASK_VEHICLE_DRIVE_TO_COORD` to the
packet's next position in the game's own normal driving style. The wheels turn,
the suspension works, the engine sounds, and the seat is not empty.

Both fall back to `SET_ENTITY_COORDS_NO_OFFSET` when the game cannot walk or
drive the error away: a teleport (more than 6 m for a ped, 15 m for a car), a
ped that has made no progress for 1.6 s — behind a wall — or a car stuck for
2.5 s. That placement is also what a lobby with `peds_walk=0` or `drivers=0`
uses for everything, which is the old, carried behaviour.

**The other players are not carried like that.** A remote player's packet gives
a segment — where it was and where it is now, `sync_hz` apart — and the puppet
is placed *inside* that segment on every frame ([`src/glide.rs`](src/glide.rs)):
a peer walking the street is drawn walking at the game's own frame rate, not
moved a packet's worth of ground at a time, which is what read as a teleport
every few seconds. Tasking the ped to walk to the packet itself reads worse: the
task starts when that position is already stale, and a task that never finishes
is only corrected by a placement, which is the jump. A packet lost on the way
does not freeze the puppet either: it is carried a quarter of a segment past the
newest packet, and waits there for the next one.

The ped has a gait too. This build has **no animation task** (`TASK_PLAY_ANIM`
is not among GTA VI 1.0.2.1's natives, as Kerosene's `npc.cpp` found), so the
only walking the engine plays is the one a movement order asks for — and the
orders a given game accepts are not the same: the plain walk order gives a
double legs under VIctory and is refused under larp, whose doubles only walk
behind the follow order a hidden guide is given. `gait` names the way a double
is given legs, `0` (carried, it slides) to `16`, and its default `11` is the
automatic way: it gives the walk order and reads back what the engine reports
(the walk, run and sprint state, and the move blend), and where there is none
after 1.5 s of the peer walking it moves the double down the ladder — the hidden
guide and its follow order, the guide's ped group, the forced locomotion state
— until one shows a walk; the first way that does is kept, and it is judged
only while the double is within 60 m of its player, on its feet and on the
ground. A player who stops has their tasks cleared (`CLEAR_PED_TASKS`) so the
ped idles, and one who leaves the ground has the double placed where it is and
put back on its legs when it lands (`in_air`). `legs_test=1` makes two doubles
of the mod's own walk, run and sprint in front of you with no lobby, trying the
ways in turn and writing what the engine made of each to `Multi\legs-test.log`.

There are no ids on the wire and none are needed: an entity reference means
nothing in another game, and the pool hands a freed slot to whatever is created
next. So a snapshot entry is matched to the nearest puppet of the same model,
within `MATCH_RANGE` ([`src/entities.rs`](src/entities.rs)): a car that drives
keeps its puppet, one that has moved further than that between two packets is
simply a new one.

`local_population=0` (the default) then holds the client's own pedestrians and
traffic at zero while the host's world is actually coming in — the density
natives are per-frame, so the client's city comes back by itself the moment the
host goes quiet, and a player alone in a lobby keeps their own world. Set it to
1 to keep both cities, at the price of seeing the host's cars and peds twice.

## Your own car

When the local ped is sitting in a vehicle (`IS_PED_IN_ANY_VEHICLE` /
`GET_VEHICLE_PED_IS_USING`), the packet says which car it is and where that car
is: `v` carries the game's model key, the position and the heading. The other
side makes that model, seats your puppet in the driver's seat with
`SET_PED_INTO_VEHICLE`, and eases the car onto the packets — aimed at where the
car is going (last packet plus the speed the last two packets imply), not where
it was, so four packets a second do not read as four jumps. Getting out deletes
the car and puts the ped back on its own feet. The pragmatic part: the wheels do
not spin and the engine is not the one you hear, because the car is placed
rather than physically driven — but it is in the right place, on both screens.

This is also why a stolen car used to look like a teleporting pedestrian: only
the ped crossed over, it was tasked to walk after a car doing 30 m/s it could
never catch, and the fallback put it back on the packet every couple of packets.
The host's own car is left out of the nearby list for the same reason: it is
already crossing over as a car, not as one more vehicle of the street.

What is still each player's own: weapons and damage, what a replicated ped or
driver decides on its own (the walk and the drive are ours, not their AI), and
the missions, the jobs and the story progress, which are the save's. A guest
script cannot carry the story machine from one game to another.

The local ped is read with `PLAYER_PED_ID` / `GET_ENTITY_COORDS` /
`GET_ENTITY_HEADING` / `GET_ENTITY_HEALTH`; remote ones are moved with
`SET_ENTITY_COORDS_NO_OFFSET` on the segment, with the velocity that segment
implies — every frame for a double with no legs (`gait=0`), for one that is off
the ground or has strayed from its path, and for the first frames of any way:
the engine's order moves it the rest of the time, or it would slide on its idle
clip. `SET_ENTITY_COORDS` places a ped's *centre*, so the puppets hovered their
own height above the ground, gravity pulling them down between two packets.
Model names become keys with the game's own hash
(MurmurHash3_x64_128, low 64 bits), checked in [`src/model.rs`](src/model.rs)
against the player key Kerosene verified in game. The model is requested and
waited for before the first spawn — a script that spawns a ped whose model is
not streamed in gets nothing — and the ped itself is created through the game's
own async create: ViceHook's `spawnPed` looks for the calling script program on
TLS slot 16, which this build does not use, so every call fails there (Kerosene
hit the same wall and wrote the sequence; [`src/game.rs`](src/game.rs)'s
`create` module is that sequence). ViceHook's `spawnPed` is still tried when
that path is unavailable, so a build where it works needs none of it.

## How it is laid out

| File | |
|---|---|
| [`src/netio.rs`](src/netio.rs) | URLs, `native-tls` streams (SChannel on Windows), one HTTP GET |
| [`src/ws.rs`](src/ws.rs) | WebSocket client that buffers partial frames: the mod polls, it never blocks |
| [`src/net.rs`](src/net.rs) | node list, `hello`, `create_lobby`/`join`, `relay`, ping, reconnect with backoff |
| [`src/proto.rs`](src/proto.rs) | the envelopes and our packet (`{"t":"s","n":…,"p":[…],"h":…,"hp":…,"a":…,"r":"host","w":{"tm":[21,40],"wt":…,"wl":3}}`) |
| [`src/entities.rs`](src/entities.rs) | the host's peds and vehicles on the wire, and matching them to the puppets a client draws |
| [`src/legs.rs`](src/legs.rs) | the ways of giving a double legs (`gait`), the automatic one, and the legs test |
| [`src/share.rs`](src/share.rs) | what the net thread and the script fiber exchange |
| [`src/addon.rs`](src/addon.rs) | Kerosene's addon page (API 1.1): its rows turn into the same `Command`s |
| [`src/live.rs`](src/live.rs) | `Multi/settings.ini` and `Multi/status.ini`, re-read and rewritten while the game runs |
| [`src/game.rs`](src/game.rs) | ViceHook's exports (resolved with `GetProcAddress`), the fiber, the puppets, the HUD |
| [`src/bin/multiprobe.rs`](src/bin/multiprobe.rs) | the network half without the game |

The network thread never calls a native and the script fiber never blocks: the
fiber writes the local ped into `Shared` once a frame and reads the peers back,
the thread does everything else.

## Testing it without the game

```sh
cargo test                        # protocol, framing, hashing, settings
cargo run --bin multiprobe -- --create --seconds 30
cargo run --bin multiprobe -- --join ABC234 --seconds 30
cargo run --bin multiprobe -- --join ABC234 --bot
cargo run --bin synccheck -- --join ABC234

./test-lobby.sh                   # a lobby of its own: it prints the code
./test-lobby.sh ABC234            # or joins the game's lobby as a bot
./install.sh --check ABC234       # what the host's packets hold, and what not
```

`test-lobby.sh` is the one-game test without a command to remember: it builds
`multiprobe` and leaves a lobby up for a day, printing the code to type in the
page under Addons > Kerosene Multi.  A `bot` ped then circles your player once you are
in, and the script prints every packet it receives.

`multiprobe` is the real network code with a fake ped turning in place; it
prints the lobby code, the ping and every peer packet it receives. Two of them
against the live nodes is the end-to-end test (create with one, join with the
code on the other, each prints the other's ped), and it runs both natively
(OpenSSL) and under Wine (SChannel), so the TLS path the game uses is the one
that was tested:

With the game running, `--bot` is the test that needs only one game. It joins
the lobby the game created, reads where the game's player is from the relay,
and walks the ped it stands in for in a slow circle around them, always facing
them — no invented position, nothing sent until a real player has spoken:

```sh
./install.sh --bot ABC234
```

which is the same as `cargo run --bin multiprobe -- --join ABC234 --bot` with a
day-long deadline. The node sees an ordinary player called `bot`, the mod spawns
it like any other, and the terminal shows every packet it receives — the first
place to look when no ped appears.

**`synccheck` is the check that answers "is the sync right?"**, not "is anything
coming?". It joins the lobby as an ordinary player, watches for the window it is
given, and prints a report on what the host sends: whether exactly one player
calls itself host, how often its packets come and how long the worst gap is,
whether its position is a position, whether the clock, the weather and the
wanted level ride in every packet and stay sane, how many pedestrians and cars
it replicates and how often, whether any of them is outside `ent_radius` or
listed twice in one packet. Green lines are what holds, `warn` is something to
look at, `FAIL` is a bug; it exits 1 if there is one, so it can be run in a loop
or pasted into a report.

```sh
./install.sh --check ABC234
cargo run --bin synccheck -- --join ABC234 --seconds 120
```

It sends its own ped, too, standing in a slow circle three metres round the
host — so the host's game draws a player while the audit runs, which covers the
other direction: if that ped appears, both halves of the relay work.

The same probe as the Windows binary the mod ships as:

```sh
target/x86_64-pc-windows-msvc/release/multiprobe.exe --create --seconds 30
```

## Limits

- A lobby is local to one node: everyone must be on the same node, which the
  node list handles by picking the quietest one. `node_id=` pins one.
- A private lobby's code is a secret of six characters, and only the creator
  needs to share it. A public one has no code: the service lists it
  (`GET /v1/online/lobbies`) and it is joined by its id, on the node the list
  names. The list is a few seconds behind: a lobby made now appears shortly.
- The menu takes the keyboard while it is open: the game does not walk, drive
  or fire on the keys it reads, and it keeps them until the keys that closed it
  are released. Kerosene's own menu blocks input the same way.
- The status line and the player list are drawn by ViceHook, over Kerosene's
  menu when it is open, which is harmless.
- The default `game_id` is `america`, the product the node list carries for this
  mod. A node that still only knows `gta-vi` will not take it.
- A play run inside an isolated network namespace cannot reach the nodes; run it
  on the real network.

## Verification note

- this mod was made by Satanas1275 (me)
- my discord is satanas1275
- my fluxer is Satanas1275#1589
  
## Licence

The mod's own code is under the Creative Commons
[Attribution-NonCommercial-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-nc-sa/4.0/)
licence (`LICENSE`): play it, change it, pass it on — with credit, without
selling it, and under the same terms.

What it links against keeps its own terms: ViceHook is MIT, and the natives it
exposes (`sdk/inc/natives.h`) are CC BY 4.0. The RP voice's codec,
[opus-pure](https://github.com/stephenberry/opus-pure) (Opus in pure Rust), is
BSD-3-Clause: its copyright notice and licence go with every build that has it.
The emulator and the game are not this repository's, and neither is their licence.


## Third-party (THIRD_PARTY.md)

What was learned from other projects. The code is our own; the numbers (hashes, offsets, layouts) come from them.

- **Deep Pockets** (https://github.com/tv7/DeepPockets, MIT, Copyright (c) 2026 Deep Pockets contributors): how the
  game's inventory tree is walked, the request that uses a thing up and the list of the story's items
  (`src/pockets.rs`, `src/game/pockets_act.rs`).
- **Kerosene** (https://github.com/ACDevkit/Kerosene, MIT): the inventory's records and the tables Deep Pockets' lists
  were made from.
- **Real Garages VI** (https://github.com/korpsicle/real-garages-vi, MIT): the mark of a car registered to the heroes
  (`src/story.rs`).

### The MIT licence

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
