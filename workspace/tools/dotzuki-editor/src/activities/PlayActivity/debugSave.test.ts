import { describe, expect, it } from 'vitest'
import {
  normalizeDebugSave,
  serializeDebugSave,
  cloneDebugSave,
  hasDebugSaveEdits,
  mergeDebugSaveEdits,
  applyDebugWarp,
  applyPartyMemberFieldEdit,
  canMutateLiveDebugState,
  canRestoreSaveAgainstBundle,
  resolveLanguageChangeAction,
  verifyRunnerSaveRestoration,
  computeBundlePartyMaxima,
  discoverBundleMaps,
  extractBundleStartingInventory,
} from './debugSave'

function b64(obj: unknown): string {
  return Buffer.from(JSON.stringify(obj), 'utf-8').toString('base64')
}

describe('PlayActivity Debug Drawer save round-trip & party maxima', () => {
  it('converts inventory HashMap <-> UI array and preserves all unrelated GameSave fields', () => {
    const rawRunnerSave = {
      version: 3,
      map: 'Clearing',
      player: { x: 7, y: 9, facing: 'left', level: 2 },
      healPoint: { map: 'Hometown', x: 10, y: 8, facing: 'down', level: 0 },
      flags: { INTRO_DONE: true, TEMP_FLAG: true },
      lang: 'zh',
      party: [
        {
          id: 'aria',
          hp: 42,
          mp: 11,
          status: 'poison',
          level: 4,
          exp: 55,
          equipment: { weapon: 'iron_sword', accessory: 'life_ring' },
        },
      ],
      inventory: { potion: 3, antidote: 1 },
      money: 250,
      partyRoster: ['aria'],
      objectStates: { 'Clearing#2': false },
      vars: { questStep: 2, heroName: 'Aria' },
      playTimeSecs: 385,
    }

    const state = normalizeDebugSave(rawRunnerSave, ['Hometown', 'Clearing'])
    expect(state.inventory).toEqual([
      { id: 'antidote', count: 1 },
      { id: 'potion', count: 3 },
    ])

    // Edit money, delete TEMP_FLAG, and add 2 potions
    state.money = 400
    delete state.flags.TEMP_FLAG
    state.inventory.find(i => i.id === 'potion')!.count = 5

    const roundTripped = JSON.parse(serializeDebugSave(state))
    expect(roundTripped.money).toBe(400)
    expect(roundTripped.flags).toEqual({ INTRO_DONE: true })
    // Inventory MUST serialize as a Record<string, number> map, never an array!
    expect(Array.isArray(roundTripped.inventory)).toBe(false)
    expect(roundTripped.inventory).toEqual({ antidote: 1, potion: 5 })
    // Unrelated fields preserved verbatim!
    expect(roundTripped.player).toEqual({ x: 7, y: 9, facing: 'left', level: 2 })
    expect(roundTripped.healPoint).toEqual(rawRunnerSave.healPoint)
    expect(roundTripped.partyRoster).toEqual(['aria'])
    expect(roundTripped.objectStates).toEqual({ 'Clearing#2': false })
    expect(roundTripped.playTimeSecs).toBe(385)
    expect(roundTripped.lang).toBe('zh')
    expect(roundTripped.party[0].equipment).toEqual({
      weapon: 'iron_sword',
      accessory: 'life_ring',
    })
    expect(roundTripped.party[0].exp).toBe(55)
  })

  it('omits inventory when absent in source save unless edited, and emits {} when all items are removed', () => {
    const freshSave = {
      version: 3,
      map: 'Hometown',
      player: { x: 1, y: 2, facing: 'down' },
      flags: {},
    }
    const state = normalizeDebugSave(freshSave, ['Hometown'])
    expect(state.hasInventory).toBe(false)
    const untouched = JSON.parse(serializeDebugSave(state))
    expect('inventory' in untouched).toBe(false)

    // Once inventory was present and emptied, serialize `{}` so cleared bag persists
    const withBag = normalizeDebugSave({ ...freshSave, inventory: { potion: 1 } }, ['Hometown'])
    withBag.inventory.splice(0, 1)
    withBag.hasInventory = true
    const emptied = JSON.parse(serializeDebugSave(withBag))
    expect(emptied.inventory).toEqual({})

    // When save has no explicit `inventory`, starting items from `battle.items.starting`
    // are pre-populated: untouched edits keep `inventory` omitted, while adding an
    // item materializes `{ ...starting, newItem }` without losing starting supplies!
    const bundleWithStarting = {
      '.dotzuki-editor.json': b64({
        name: 'StartBag',
        battle: { items: { table: 'items', starting: { potion: 3, herb: 2 } } },
      }),
    }
    const starting = extractBundleStartingInventory(bundleWithStarting)
    expect(starting).toEqual({ potion: 3, herb: 2 })
    const unmaterialized = normalizeDebugSave(freshSave, ['Hometown'], starting)
    expect(unmaterialized.inventory).toEqual([
      { id: 'herb', count: 2 },
      { id: 'potion', count: 3 },
    ])
    expect(unmaterialized.hasInventory).toBe(false)
    expect('inventory' in JSON.parse(serializeDebugSave(unmaterialized))).toBe(false)

    unmaterialized.hasInventory = true
    unmaterialized.inventory.push({ id: 'antidote', count: 1 })
    expect(JSON.parse(serializeDebugSave(unmaterialized)).inventory).toEqual({
      herb: 2,
      potion: 3,
      antidote: 1,
    })

    // A genuinely empty saved inventory `{}` is NOT overwritten by starting items!
    const explicitlyEmpty = normalizeDebugSave({ ...freshSave, inventory: {} }, ['Hometown'], starting)
    expect(explicitlyEmpty.inventory).toEqual([])
    expect(explicitlyEmpty.hasInventory).toBe(true)
    expect(JSON.parse(serializeDebugSave(explicitlyEmpty)).inventory).toEqual({})
  })

  it('computes exact level-grown and equipment-adjusted maxima for Full Heal', () => {
    const bundleFiles: Record<string, string> = {
      '.dotzuki-editor.json': b64({
        name: 'HealMaxTest',
        dataRoot: './data',
        activities: [
          {
            id: 'data',
            type: 'data',
            config: {
              tables: [
                { id: 'heroes', dir: 'heroes' },
                { id: 'items', dir: 'items' },
              ],
            },
          },
        ],
        battle: {
          party: { table: 'heroes' },
          items: { table: 'items' },
          stats: { hp: 'hp' },
          resource: 'mp',
          levels: { growth: 0.1 },
        },
      }),
      'data/heroes/aria.json': b64({ id: 'aria', name: 'Aria', hp: 100, mp: 20 }),
      'data/items/life_ring.json': b64({ id: 'life_ring', name: 'Life Ring', hpBonus: 15, mpBonus: 5 }),
    }

    const state = normalizeDebugSave({
      version: 3,
      map: 'Town',
      player: { x: 0, y: 0, facing: 'down' },
      party: [
        {
          id: 'aria',
          hp: 12,
          mp: 3,
          status: 'burn',
          level: 5, // floor(100 * (1 + 0.1 * 4)) = 140, + 15 = 155; MP: floor(20 * 1.4) = 28, + 5 = 33
          equipment: { ring: 'life_ring' },
        },
      ],
    })

    const maxima = computeBundlePartyMaxima(bundleFiles, state.party)
    expect(maxima.get('aria')).toEqual({ maxHp: 155, maxMp: 33 })
  })

  it('discoverBundleMaps resolves custom dataRoot + config.mapsDir and skips unplayable backdrop-only directories', () => {
    const bundleFiles: Record<string, string> = {
      '.dotzuki-editor.json': b64({
        name: 'CustomWorldsTest',
        dataRoot: './content',
        activities: [
          {
            id: 'world-maps',
            type: 'map',
            enabled: true,
            config: { mapsDir: 'worlds' },
          },
        ],
      }),
      'content/worlds/Town/map.tmx.json': b64({ width: 4, height: 4 }),
      'content/worlds/Forest/map.tmx.json': b64({ width: 8, height: 8 }),
      // Backdrop-only directory (no map.tmx.json) must not appear as a playable warp target
      'content/worlds/DraftBackdrop/objects.json': b64({ npcs: [] }),
      // Unrelated directory outside configured mapsDir must be ignored
      'content/maps/Decoy/map.tmx.json': b64({ width: 2, height: 2 }),
    }

    expect(discoverBundleMaps(bundleFiles)).toEqual(['Forest', 'Town'])
  })

  it('mergeDebugSaveEdits merges only dirty drawer fields and preserves concurrent live progress', () => {
    const initialRaw = {
      version: 3,
      map: 'Hometown',
      player: { x: 2, y: 3, facing: 'down' },
      flags: { INTRO_DONE: true, OLD_TEMP: true },
      vars: { questStep: 1, title: 'Novice' },
      money: 100,
      inventory: { potion: 2, herb: 1 },
      party: [
        { id: 'aria', hp: 50, mp: 20, level: 2, exp: 10 },
        { id: 'bryn', hp: 80, mp: 10, level: 2, exp: 10 },
      ],
      playTimeSecs: 10,
    }
    const baseline = normalizeDebugSave(initialRaw, ['Hometown', 'Clearing'])
    const draft = cloneDebugSave(baseline)
    expect(hasDebugSaveEdits(draft, baseline)).toBe(false)

    // User edits ONLY money (100 -> 999) and Aria's HP (50 -> 75) while focused in the drawer
    draft.money = 999
    draft.party[0]!.hp = 75
    expect(hasDebugSaveEdits(draft, baseline)).toBe(true)

    // Meanwhile, live gameplay earned CHEST_OPENED, advanced questStep -> 2,
    // picked up phoenix_feather: 1, used 1 herb, and Aria spent 5 MP & gained EXP!
    const live = normalizeDebugSave({
      version: 3,
      map: 'Clearing',
      player: { x: 8, y: 9, facing: 'right' },
      flags: { INTRO_DONE: true, OLD_TEMP: true, CHEST_OPENED: true },
      vars: { questStep: 2, title: 'Novice', kills: 3 },
      money: 140,
      inventory: { potion: 2, phoenix_feather: 1 },
      party: [
        { id: 'aria', hp: 44, mp: 15, status: 'poison', level: 3, exp: 0 },
        { id: 'bryn', hp: 72, mp: 8, level: 2, exp: 25 },
      ],
      playTimeSecs: 42,
    }, ['Hometown', 'Clearing'])

    mergeDebugSaveEdits(live, draft, baseline)
    const merged = JSON.parse(serializeDebugSave(live))

    // Dirty edits applied:
    expect(merged.money).toBe(999)
    expect(merged.party[0].hp).toBe(75)

    // Concurrent live progress preserved untouched!
    expect(merged.map).toBe('Clearing')
    expect(merged.player).toEqual({ x: 8, y: 9, facing: 'right' })
    expect(merged.playTimeSecs).toBe(42)
    expect(merged.flags).toEqual({ INTRO_DONE: true, OLD_TEMP: true, CHEST_OPENED: true })
    expect(merged.vars).toEqual({ questStep: 2, title: 'Novice', kills: 3 })
    expect(merged.inventory).toEqual({ potion: 2, phoenix_feather: 1 })
    expect(merged.party[0].mp).toBe(15)
    expect(merged.party[0].level).toBe(3)
    expect(merged.party[0].status).toBe('poison')
    expect(merged.party[1]).toEqual({ id: 'bryn', hp: 72, mp: 8, level: 2, exp: 25 })
  })

  it('canRestoreSaveAgainstBundle detects renamed/deleted maps, newer versions, and corrupt JSON before overwriting progress', () => {
    const bundleFiles: Record<string, string> = {
      '.dotzuki-editor.json': b64({
        name: 'RestoreGuard',
        dataRoot: './data',
        activities: [{ id: 'maps', type: 'map', enabled: true, config: { mapsDir: 'maps' } }],
      }),
      'data/maps/Town/map.tmx.json': b64({ width: 4, height: 4 }),
      'data/maps/Cave/map.tmx.json': b64({ width: 4, height: 4 }),
    }

    expect(
      canRestoreSaveAgainstBundle(
        JSON.stringify({ version: 3, map: 'Town', player: { x: 1, y: 2 } }),
        bundleFiles,
      ),
    ).toEqual({ ok: true })

    const missingMap = canRestoreSaveAgainstBundle(
      JSON.stringify({ version: 3, map: 'RenamedForest', player: { x: 1, y: 2 } }),
      bundleFiles,
    )
    expect(missingMap.ok).toBe(false)
    if (!missingMap.ok) expect(missingMap.reason).toContain('RenamedForest')

    expect(
      canRestoreSaveAgainstBundle(
        JSON.stringify({ version: 99, map: 'Town', player: { x: 0, y: 0 } }),
        bundleFiles,
      ).ok,
    ).toBe(false)
    expect(canRestoreSaveAgainstBundle('{not-json', bundleFiles).ok).toBe(false)

    // Dialogue-only bundle (0 maps) allows `map: null`
    const maplessBundle = {
      '.dotzuki-editor.json': b64({ name: 'VisualNovel', dataRoot: './data', activities: [] }),
    }
    expect(
      canRestoreSaveAgainstBundle(
        JSON.stringify({ version: 3, map: null, player: { x: 0, y: 0 }, flags: { SEEN: true } }),
        maplessBundle,
      ),
    ).toEqual({ ok: true })

    // If the project's LAST map ("Town") was deleted so `discoverBundleMaps` is now empty,
    // a save that still references `map: "Town"` MUST be rejected so `persistSave()` is suspended!
    const lastMapDeleted = canRestoreSaveAgainstBundle(
      JSON.stringify({ version: 3, map: 'Town', player: { x: 2, y: 2 }, flags: { KEEP_ME: true } }),
      maplessBundle,
    )
    expect(lastMapDeleted.ok).toBe(false)
    if (!lastMapDeleted.ok) expect(lastMapDeleted.reason).toContain('Town')
  })

  it('computeBundlePartyMaxima matches Rust DEFAULT_GROWTH (0.05) and 0 base MP when battle.resource is omitted', () => {
    // Omitted `battle.levels.growth` (defaults to 0.05, NOT 0.10!) and omitted `battle.resource` (0 base MP, even if record has `mp: 40`)
    const bundleFiles: Record<string, string> = {
      '.dotzuki-editor.json': b64({
        name: 'MaximaDefaults',
        dataRoot: './data',
        activities: [
          {
            id: 'data',
            type: 'data',
            enabled: true,
            config: {
              tables: [
                { id: 'party', dir: 'heroes' },
                { id: 'items', dir: 'items' },
              ],
            },
          },
        ],
        battle: {
          party: { table: 'party' },
          items: { table: 'items' },
          levels: {},
        },
      }),
      'data/heroes/aria.json': b64({ id: 'aria', name: 'Aria', hp: 100, mp: 40 }),
      'data/items/ring.json': b64({ id: 'ring', equipSlot: 'accessory', bonuses: { hp: 10, mp: 5 } }),
    }
    const maxima = computeBundlePartyMaxima(bundleFiles, [
      {
        id: 'aria',
        hp: 10,
        mp: 0,
        level: 3,
        _raw: { equipment: { accessory: 'ring' } },
      },
    ])
    // Lv 3 with DEFAULT_GROWTH 0.05: floor(100 * (1 + 0.05 * 2)) + 10 = 110 + 10 = 120 HP;
    // Omitted `battle.resource` => 0 grown base MP + 5 equipment bonus = 5 MP!
    expect(maxima.get('aria')).toEqual({ maxHp: 120, maxMp: 5 })
  })

  it('preserves explicit level-one recruitment overrides across unrelated edits and emits level 1 when lowered in the drawer', () => {
    // 1. `aria` has no `level` key (legacy/default level 1), while `veteran` has
    //    explicit `"level": 1` from `joinParty("veteran", 1)`!
    const rawSave = {
      version: 3,
      map: 'Town',
      player: { x: 2, y: 3, facing: 'down' },
      flags: { INTRO: true },
      party: [
        { id: 'aria', hp: 50, mp: 10 },
        { id: 'veteran', hp: 60, mp: 15, level: 1 },
      ],
    }

    const parsed = normalizeDebugSave(rawSave, ['Town'])
    expect(parsed.party[0]?.levelExplicit).toBe(false)
    expect(parsed.party[1]?.levelExplicit).toBe(true)

    // Editing an unrelated flag must NOT strip `"level": 1` from `veteran`,
    // while still omitting `"level"` on `aria`!
    parsed.flags.OTHER_FLAG = true
    const roundTripped = JSON.parse(serializeDebugSave(parsed))
    expect(Object.prototype.hasOwnProperty.call(roundTripped.party[0], 'level')).toBe(false)
    expect(roundTripped.party[1].level).toBe(1)

    // 2. Lowering a level-5 member down to level 1 in the Debug Drawer via
    //    `mergeDebugSaveEdits` + `serializeDebugSave` must emit explicit `"level": 1`!
    const highSave = normalizeDebugSave(
      {
        version: 3,
        map: 'Town',
        player: { x: 0, y: 0, facing: 'down' },
        party: [{ id: 'veteran', hp: 60, mp: 15, level: 5 }],
      },
      ['Town'],
    )
    const baseline = cloneDebugSave(highSave)
    const draft = cloneDebugSave(highSave)
    draft.party[0]!.level = 1
    const live = cloneDebugSave(highSave)
    mergeDebugSaveEdits(live, draft, baseline)
    const lowered = JSON.parse(serializeDebugSave(live))
    expect(lowered.party[0].level).toBe(1)
  })

  it('verifyRunnerSaveRestoration detects runtime save rejection on both new and legacy WASM runners', () => {
    const nonTitleBundle = {
      '.dotzuki-editor.json': b64({
        name: 'NoTitleGame',
        dataRoot: './data',
        activities: [{ id: 'maps', type: 'map', enabled: true, config: { mapsDir: 'maps' } }],
        game: { entryMap: 'Town', titleScreen: false },
      }),
      'data/maps/Town/map.tmx.json': b64({ width: 2, height: 2 }),
      'data/maps/BrokenCave/map.tmx.json': b64({ width: 2, height: 2 }),
    }
    const save = JSON.stringify({ version: 3, map: 'BrokenCave', player: { x: 1, y: 1 } })

    expect(
      verifyRunnerSaveRestoration(
        { boot_save_restored: () => false, import_save: () => false },
        save,
        nonTitleBundle,
        false,
      ).ok,
    ).toBe(false)
    expect(
      verifyRunnerSaveRestoration(
        { boot_save_restored: () => true, import_save: () => true },
        save,
        nonTitleBundle,
        false,
      ),
    ).toEqual({ ok: true })
    expect(
      verifyRunnerSaveRestoration(
        { import_save: () => false },
        save,
        nonTitleBundle,
        false,
      ).ok,
    ).toBe(false)
  })

  it('canMutateLiveDebugState blocks mutations during loading, error, suspended saves, missing runner, and transient frames', () => {
    expect(
      canMutateLiveDebugState({
        status: 'running',
        saveSuspended: false,
        hasRunner: true,
        debugTransient: false,
      }),
    ).toBe(true)
    expect(
      canMutateLiveDebugState({
        status: 'error',
        saveSuspended: true,
        hasRunner: false,
        debugTransient: false,
      }),
    ).toBe(false)
    expect(
      canMutateLiveDebugState({
        status: 'loading',
        saveSuspended: false,
        hasRunner: false,
        debugTransient: false,
      }),
    ).toBe(false)
    expect(
      canMutateLiveDebugState({
        status: 'running',
        saveSuspended: true,
        hasRunner: true,
        debugTransient: false,
      }),
    ).toBe(false)
    expect(
      canMutateLiveDebugState({
        status: 'running',
        saveSuspended: false,
        hasRunner: true,
        debugTransient: true,
      }),
    ).toBe(false)
  })

  it('applyPartyMemberFieldEdit updates only the edited stat without rolling back concurrent live level/MP changes', () => {
    const live = normalizeDebugSave(
      {
        version: 3,
        map: 'Town',
        player: { x: 2, y: 2, facing: 'down' },
        party: [{ id: 'aria', level: 4, hp: 28, mp: 3, status: null }],
      },
      ['Town'],
    )
    expect(applyPartyMemberFieldEdit(live, 'aria', 'hp', 60)).toBe(true)
    expect(live.party[0]!.hp).toBe(60)
    expect(live.party[0]!.level).toBe(4)
    expect(live.party[0]!.mp).toBe(3)

    expect(applyPartyMemberFieldEdit(live, 'aria', 'mp', 19)).toBe(true)
    expect(live.party[0]!.mp).toBe(19)
    expect(live.party[0]!.level).toBe(4)
    expect(live.party[0]!.hp).toBe(60)

    expect(applyPartyMemberFieldEdit(live, 'aria', 'level', 1)).toBe(true)
    expect(live.party[0]!.level).toBe(1)
    expect(live.party[0]!.levelExplicit).toBe(true)
    expect(live.party[0]!.hp).toBe(60)
    expect(live.party[0]!.mp).toBe(19)
  })

  it('resolveLanguageChangeAction switches in place when supported and defers mid-step/mid-scene reboots on legacy runners', () => {
    expect(
      resolveLanguageChangeAction({
        hasRunner: true,
        supportsInPlaceSetLang: true,
        exportedSave: null,
        saveSuspended: false,
        hasLiveSession: true,
      }),
    ).toEqual({ kind: 'in-place' })

    // Mid-step on a legacy WASM package (`exportedSave === null` while in a live session):
    // must defer rather than rebooting onto stale localStorage or Title Screen!
    expect(
      resolveLanguageChangeAction({
        hasRunner: true,
        supportsInPlaceSetLang: false,
        exportedSave: null,
        saveSuspended: false,
        hasLiveSession: true,
      }),
    ).toEqual({ kind: 'defer' })

    // Stable overworld frame on a legacy WASM package: persists fresh save and resumes immediately.
    expect(
      resolveLanguageChangeAction({
        hasRunner: true,
        supportsInPlaceSetLang: false,
        exportedSave: '{"version":3}',
        saveSuspended: false,
        hasLiveSession: true,
      }),
    ).toEqual({ kind: 'reboot', save: '{"version":3}', resumeImmediately: true })

    // Still on initial Title Screen (`hasLiveSession === false`): reboots Title Screen cleanly.
    expect(
      resolveLanguageChangeAction({
        hasRunner: true,
        supportsInPlaceSetLang: false,
        exportedSave: null,
        saveSuspended: false,
        hasLiveSession: false,
      }),
    ).toEqual({ kind: 'reboot', save: null, resumeImmediately: false })
  })

  it('applyDebugWarp resets elevation and clears map-specific active overrides when changing maps while retaining scripted overrides', () => {
    const rawSave = {
      version: 3,
      map: 'Clearing',
      player: { x: 8, y: 4, facing: 'up', level: 2 },
      flags: {},
      money: 100,
      scriptedWeather: 'rain',
      scriptedAmbientTint: [10, 20, 30, 40],
      activeWeather: 'snow',
      activeAmbientTint: [50, 60, 70, 80],
      npcStates: [{ id: 1, index: 0, x: 4, y: 2, facing: 'right' }],
    }

    // 1. Warping to different coordinates on the SAME map resets elevation (`player.level`),
    //    while keeping map-specific `activeWeather`, `activeAmbientTint`, and `npcStates`:
    const sameMap = normalizeDebugSave(rawSave)
    applyDebugWarp(sameMap, { map: 'Clearing', x: 2, y: 3, facing: 'down' })
    const sameSerialized = JSON.parse(serializeDebugSave(sameMap))
    expect(sameSerialized.map).toBe('Clearing')
    expect(sameSerialized.player).toEqual({ x: 2, y: 3, facing: 'down' })
    expect(sameSerialized.activeWeather).toBe('snow')
    expect(sameSerialized.activeAmbientTint).toEqual([50, 60, 70, 80])
    expect(sameSerialized.npcStates).toEqual([{ id: 1, index: 0, x: 4, y: 2, facing: 'right' }])
    expect(sameSerialized.scriptedWeather).toBe('rain')
    expect(sameSerialized.scriptedAmbientTint).toEqual([10, 20, 30, 40])

    // 2. Warping to a DIFFERENT map resets elevation AND removes `activeWeather` / `activeAmbientTint` / `npcStates`
    //    so the destination map's defaults apply, while preserving `scriptedWeather` / `scriptedAmbientTint`:
    const crossMap = normalizeDebugSave(rawSave)
    applyDebugWarp(crossMap, { map: 'Hometown', x: 5, y: 6, facing: 'left' })
    const crossSerialized = JSON.parse(serializeDebugSave(crossMap))
    expect(crossSerialized.map).toBe('Hometown')
    expect(crossSerialized.player).toEqual({ x: 5, y: 6, facing: 'left' })
    expect(crossSerialized.activeWeather).toBeUndefined()
    expect(crossSerialized.activeAmbientTint).toBeUndefined()
    expect(crossSerialized.npcStates).toBeUndefined()
    expect(crossSerialized.scriptedWeather).toBe('rain')
    expect(crossSerialized.scriptedAmbientTint).toEqual([10, 20, 30, 40])
  })

  it('discoverBundleMaps matches LoadedProject::maps_dir_rel when the first map activity is disabled or uses root-relative paths', () => {
    const b64 = (obj: unknown) => Buffer.from(JSON.stringify(obj), 'utf-8').toString('base64')
    const bundle: Record<string, string> = {
      '.dotzuki-editor.json': b64({
        name: 'DisabledFirstMapAct',
        dataRoot: '.',
        activities: [
          { id: 'maps_primary', type: 'map', enabled: false, config: { mapsDir: 'world' } },
          { id: 'maps_other', type: 'map', enabled: true, config: { mapsDir: 'unused_maps' } },
        ],
      }),
      'world/Town/map.tmx.json': b64({}),
      'unused_maps/Ghost/map.tmx.json': b64({}),
    }
    expect(discoverBundleMaps(bundle)).toEqual(['Town'])
    const validSave = JSON.stringify({
      version: 3,
      map: 'Town',
      player: { x: 1, y: 1, facing: 'down' },
      flags: {},
    })
    expect(canRestoreSaveAgainstBundle(validSave, bundle)).toEqual({ ok: true })

    // Also verify `mapsDir: ""` (maps directly under `dataRoot`) matches `LoadedProject::maps_dir_rel`:
    const flatBundle: Record<string, string> = {
      '.dotzuki-editor.json': b64({
        name: 'FlatMaps',
        dataRoot: 'data',
        activities: [{ id: 'maps', type: 'map', enabled: true, config: { mapsDir: '' } }],
      }),
      'data/Harbor/map.tmx.json': b64({}),
    }
    expect(discoverBundleMaps(flatBundle)).toEqual(['Harbor'])
  })
})
