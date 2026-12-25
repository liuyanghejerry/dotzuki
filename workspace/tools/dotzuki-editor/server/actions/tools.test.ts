// Tool surface tests — exercise the pure impls directly (no AI SDK) against a
// hermetic temp fixture, proving READ tools return project data and PROPOSE tools
// stage diffs + emit proposals WITHOUT ever writing to disk.
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import fs from 'fs'
import os from 'os'
import path from 'path'
import { createProjectContext } from '../context/projectContext'
import { ChangeSet } from './changeSet'
import { proposeToolImpls, readToolImpls } from './tools'
import type { ActionContext } from './types'

let ROOT = ''
function write(rel: string, content: string) {
  const abs = path.join(ROOT, rel)
  fs.mkdirSync(path.dirname(abs), { recursive: true })
  fs.writeFileSync(abs, content, 'utf-8')
}

beforeAll(() => {
  ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-tools-'))
  write('.dotzuki-editor.json', JSON.stringify({
    name: 'F', dataRoot: '.', activities: [
      { id: 'story', type: 'story', config: { storiesDir: 'data/story', scenesDir: 'data/maps', scene: { ext: '.scene' } } },
      { id: 'data', type: 'data', config: { tables: [{ id: 'skills', dir: 'data/skills', idField: 'id' }] } },
      { id: 'map', type: 'map', config: { mapsDir: 'data/maps' } },
    ],
  }))
  write('data/story/characters/hero.json', JSON.stringify({ id: 'hero', name: 'Hero', motivation: 'unknown' }))
  write('data/skills/fireball.json', JSON.stringify({ id: 'fireball', power: 10 }))
  write('data/maps/Town/script.scene', '@storyline("town")\nsetFlag("EVENT_TOWN_DONE")\ngetFlag("EVENT_TOWN_DONE")\n')
  write('data/maps/Town/objects.json', JSON.stringify({ npcs: [], warps: [] }))
  // An authored tilemap (tmx + per-map tileset) so propose_tilemap_delete has
  // something to stage a delete for.
  write('data/maps/Town/map.tmx.json', JSON.stringify({ width: 4, height: 3, layers: [{ name: 'ground', data: [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2] }] }))
  write('data/maps/Town/tileset.png', 'fake-png-bytes')
  write('data/maps/Town/tileset.tiles.json', JSON.stringify({ tiles: [{ id: 0 }, { id: 1 }, { id: 2 }] }))
})
afterAll(() => { try { fs.rmSync(ROOT, { recursive: true, force: true }) } catch { /* ignore */ } })

function makeCtx() {
  const events: Array<{ type: string; payload: any }> = []
  const ctx = {
    actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
    project: createProjectContext(ROOT), emit: (t: any, p: any) => events.push({ type: t, payload: p }),
  } as ActionContext
  return { ctx, events }
}

describe('readToolImpls', () => {
  it('reads characters / records / scenes and errors on misses', async () => {
    const r = readToolImpls(makeCtx().ctx)
    expect(await r.read_character({ id: 'hero' })).toContain('"motivation"')
    expect(await r.read_record({ table: 'skills', id: 'fireball' })).toContain('"power"')
    expect(JSON.parse(await r.list_characters())[0].id).toBe('hero')
    expect(await r.read_character({ id: 'nobody' })).toMatch(/ERROR/)
  })

  it('validate_scene flags a dangling getFlag and passes a clean buffer', async () => {
    const r = readToolImpls(makeCtx().ctx)
    // A flag read but never set anywhere in the project → [warn].
    expect(await r.validate_scene({ content: 'getFlag("EVENT_NEVER")\n' })).toMatch(/EVENT_NEVER.*never set|\[warn\]/)
    // A flag both set and read (Town scene sets+reads EVENT_TOWN_DONE) → OK.
    expect(await r.validate_scene({ content: 'getFlag("EVENT_TOWN_DONE")\n' })).toMatch(/OK/)
  })

  it('compile_gui catches unbalanced braces / empty and passes a valid layout', async () => {
    const r = readToolImpls(makeCtx().ctx)
    expect(await r.compile_gui({ content: '' })).toMatch(/empty/i)
    expect(await r.compile_gui({ content: 'screen X {\n  text("hi") { rect = {tx:1} }\n' })).toMatch(/[Uu]nbalanced/)
    expect(await r.compile_gui({ content: 'screen X {\n  text("hi") {\n    rect = {tx: 1, ty: 1}\n  }\n}\n' })).toMatch(/OK/)
  })
})

describe('proposeToolImpls', () => {
  it('stages a story edit (before/after + proposal event) without writing disk', async () => {
    const { ctx, events } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).propose_story_edit({
      kind: 'characters', id: 'hero',
      content: JSON.stringify({ id: 'hero', name: 'Hero', motivation: 'avenge his master' }),
      rationale: 'sharper',
    })
    expect(res).toMatchObject({ ok: true })
    expect(cs.proposals.length).toBe(1)
    const prop = cs.proposals[0]
    expect(prop.before).toContain('unknown')           // current on-disk value
    expect(prop.after).toContain('avenge his master')  // proposed value
    expect(prop.target).toMatchObject({ kind: 'story', storyKind: 'characters', id: 'hero' })
    expect(events.some(e => e.type === 'proposal')).toBe(true)
    // disk is untouched — propose ≠ apply
    expect(JSON.parse(fs.readFileSync(path.join(ROOT, 'data/story/characters/hero.json'), 'utf-8')).motivation).toBe('unknown')
  })

  it('normalizes a singular story kind ("character") to the dir ("characters")', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    // the model often passes the singular mention kind; it must still resolve the
    // existing record (so this is an Edit, not a Create) and target the right dir.
    await proposeToolImpls(ctx, cs).propose_story_edit({
      kind: 'character', id: 'hero', content: JSON.stringify({ id: 'hero', name: 'Hero', motivation: 'x' }),
    })
    expect(cs.proposals[0].before).toContain('unknown')               // found the existing record
    expect(cs.proposals[0].target.storyKind).toBe('characters')        // normalized dir
    expect(cs.proposals[0].title.startsWith('Edit')).toBe(true)
  })

  it('rejects invalid JSON content without staging anything', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).propose_data_edit({ table: 'skills', id: 'fireball', content: '{bad json' })
    expect(String(res)).toMatch(/ERROR/)
    expect(cs.proposals.length).toBe(0)
  })

  it('proposes a brand-new scene file with before=null', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    await proposeToolImpls(ctx, cs).propose_scene_write({ scene: 'NewMap', content: '@storyline("new")\n' })
    expect(cs.proposals[0].before).toBeNull()
    expect(cs.proposals[0].target).toMatchObject({ kind: 'scene', scene: 'NewMap' })
    // …and it targets the clean default path, not a nested one.
    expect(cs.proposals[0].target.path).toBe('data/maps/NewMap/script.scene')
  })

  it('resolves an existing scene to an EDIT in place however the model spells the id', async () => {
    // The model may reuse the list_scenes `path` / a "<stem>/script" / "<stem>.scene"
    // / a dataRoot-relative form instead of the bare stem. All must resolve to the
    // real Town/script.scene as an Edit — never a stray Create at a mangled path.
    for (const scene of ['Town', 'Town/script.scene', 'Town/script', 'Town.scene', 'data/maps/Town/script.scene', 'town']) {
      const { ctx } = makeCtx()
      const cs = new ChangeSet()
      await proposeToolImpls(ctx, cs).propose_scene_write({ scene, content: '@storyline("town")\n// revised\n' })
      const prop = cs.proposals[0]
      expect(prop.before, `scene=${scene}`).toContain('@storyline("town")') // found the existing file
      expect(prop.title.startsWith('Edit'), `scene=${scene}`).toBe(true)
      expect(prop.target.path, `scene=${scene}`).toBe('data/maps/Town/script.scene') // real file, not nested
    }
  })

  it('stages a map objects.json edit (before = current, target kind "map")', async () => {
    const { ctx, events } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).propose_map_edit({
      map: 'Town',
      content: JSON.stringify({ npcs: [{ id: 1, x: 5, y: 5, sprite: 'hero' }], warps: [] }),
      rationale: 'place the story anchor NPC',
    })
    expect(res).toMatchObject({ ok: true })
    const prop = cs.proposals[0]
    expect(prop.before).toContain('"npcs"')                  // current objects.json
    expect(prop.after).toMatch(/"sprite"\s*:\s*"hero"/)      // proposed placement
    expect(prop.target).toMatchObject({ kind: 'map', map: 'Town', path: 'maps/Town/objects.json' })
    expect(events.some(e => e.type === 'proposal')).toBe(true)
    // disk untouched — propose ≠ apply
    expect(JSON.parse(fs.readFileSync(path.join(ROOT, 'data/maps/Town/objects.json'), 'utf-8')).npcs).toEqual([])
  })

  it('rejects a map edit with invalid JSON without staging anything', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).propose_map_edit({ map: 'Town', content: '{bad' })
    expect(String(res)).toMatch(/ERROR/)
    expect(cs.proposals.length).toBe(0)
  })

  it('stages a tilemap delete (op:"delete", before = current tmx) without touching disk', async () => {
    const { ctx, events } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).propose_tilemap_delete({ map: 'Town', rationale: 'bad trace — rebuild from scratch' })
    expect(res).toMatchObject({ ok: true })
    expect(cs.proposals.length).toBe(1)
    const prop = cs.proposals[0]
    expect(prop.target).toMatchObject({ kind: 'map-tilemap', map: 'Town', path: 'data/maps/Town/map.tmx.json' })
    expect(prop.op).toBe('delete')
    expect(prop.before).toContain('"ground"')          // the whole tmx is the before
    expect(prop.after).toBe('')                        // nothing left after the delete
    expect(prop.diff.every(o => o.type === 'del')).toBe(true) // renders fully struck out
    expect(events.some(e => e.type === 'proposal')).toBe(true)
    // disk untouched — propose ≠ apply
    expect(fs.existsSync(path.join(ROOT, 'data/maps/Town/map.tmx.json'))).toBe(true)
  })

  it('propose_tilemap_delete refuses a map with no tilemap or a bad name', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const none = await proposeToolImpls(ctx, cs).propose_tilemap_delete({ map: 'NoSuchMap' })
    expect(String(none)).toMatch(/ERROR.*no tilemap/)
    const bad = await proposeToolImpls(ctx, cs).propose_tilemap_delete({ map: '../evil' })
    expect(String(bad)).toMatch(/ERROR/)
    expect(cs.proposals.length).toBe(0)
  })

  it('buildProposeTools registers propose_tilemap_delete for the chat agent', async () => {
    const { buildProposeTools } = await import('./tools')
    const tools = await buildProposeTools(makeCtx().ctx, new ChangeSet())
    expect(tools.propose_tilemap_delete).toBeDefined()
  })
})

describe('project-level propose tools', () => {
  it('draft_project_scaffold stages a structured proposal WITHOUT touching disk', async () => {
    const { ctx, events } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).draft_project_scaffold({
      name: 'My Game', dir: 'my-game', templateId: 'dotzuki', summary: 'classic JRPG start',
    })
    expect(res).toMatchObject({ ok: true })
    expect(cs.proposals.length).toBe(1)
    const prop = cs.proposals[0]
    expect(prop.target).toMatchObject({ kind: 'project-scaffold', dir: 'my-game', name: 'My Game' })
    expect(prop.title).toBe('Create project "My Game"')
    expect(prop.before).toBeNull()
    const payload = JSON.parse(prop.after)
    expect(payload).toMatchObject({ name: 'My Game', dir: 'my-game', templateId: 'dotzuki', dataRoot: './data', gfxRoot: './gfx' })
    expect(payload.activities.map((a: any) => a.id)).toEqual([
      'maps', 'story', 'scripts', 'data', 'characters', 'ui',
      'title-screen', 'audio', 'assets', 'tiles', 'play', 'settings',
    ])
    expect(events.some(e => e.type === 'proposal')).toBe(true)
    // propose ≠ apply: nothing was scaffolded on disk
    expect(fs.existsSync(path.join(ROOT, 'my-game'))).toBe(false)
  })

  it('draft_project_scaffold works with NO project (creation mode) and derives the slug', async () => {
    const events: Array<{ type: string; payload: any }> = []
    const ctx = {
      actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
      project: null, emit: (t: any, p: any) => events.push({ type: t, payload: p }),
    } as unknown as ActionContext
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).draft_project_scaffold({ name: 'Wuxia World', templateId: 'wuxia' })
    expect(res).toMatchObject({ ok: true })
    const payload = JSON.parse(cs.proposals[0].after)
    expect(payload.dir).toBe('wuxia-world')
    expect(payload.templateId).toBe('wuxia')
  })

  it('draft_project_scaffold rejects an unknown templateId without staging', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).draft_project_scaffold({ name: 'X', templateId: 'cyberpunk' })
    expect(String(res)).toMatch(/ERROR.*unknown templateId/)
    expect(cs.proposals.length).toBe(0)
  })

  it('propose_map_create stages a create (before=null) and refuses an existing map', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    await proposeToolImpls(ctx, cs).propose_map_create({ name: 'NewMap' })
    expect(cs.proposals[0].target).toMatchObject({ kind: 'map-create', map: 'NewMap' })
    expect(cs.proposals[0].before).toBeNull()

    write('data/maps/Existing/map.json', '{"name":"Existing"}')
    const dup = await proposeToolImpls(ctx, cs).propose_map_create({ name: 'Existing' })
    expect(String(dup)).toMatch(/ERROR.*already exists/)
    expect(cs.proposals.length).toBe(1)
  })

  it('propose_project_config stages the complete new config against the current file', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const current = JSON.parse(fs.readFileSync(path.join(ROOT, '.dotzuki-editor.json'), 'utf-8'))
    const res = await proposeToolImpls(ctx, cs).propose_project_config({
      config: JSON.stringify({ ...current, name: 'Renamed' }),
    })
    expect(res).toMatchObject({ ok: true })
    const prop = cs.proposals[0]
    expect(prop.target).toMatchObject({ kind: 'project-config', path: '.dotzuki-editor.json' })
    expect(prop.before).toContain('"F"')
    expect(prop.after).toContain('"Renamed"')
    // disk untouched — propose ≠ apply
    expect(JSON.parse(fs.readFileSync(path.join(ROOT, '.dotzuki-editor.json'), 'utf-8')).name).toBe('F')
  })

  it('propose_project_config rejects a config without an activities array', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const res = await proposeToolImpls(ctx, cs).propose_project_config({ config: '{"name":"x"}' })
    expect(String(res)).toMatch(/ERROR/)
    expect(cs.proposals.length).toBe(0)
  })

  it('propose_map_create stages optional width/height into the payload', async () => {
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    await proposeToolImpls(ctx, cs).propose_map_create({ name: 'WideMap', width: 40, height: 30 })
    expect(JSON.parse(cs.proposals[0].after)).toMatchObject({ name: 'WideMap', width: 40, height: 30 })
    // no dimensions → the payload stays minimal (legacy shape)
    await proposeToolImpls(ctx, cs).propose_map_create({ name: 'BareMap' })
    expect(JSON.parse(cs.proposals[1].after)).toEqual({ name: 'BareMap' })
  })
})

describe('story-tool gating (no story activity configured)', () => {
  let bareRoot = ''
  beforeAll(() => {
    bareRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-tools-nostory-'))
    const bareWrite = (rel: string, content: string) => {
      const abs = path.join(bareRoot, rel)
      fs.mkdirSync(path.dirname(abs), { recursive: true })
      fs.writeFileSync(abs, content, 'utf-8')
    }
    // Same shape as a scaffolded wuxia/dotzuki template project: data tables and
    // maps, but NO story activity — story tools must not be registered.
    bareWrite('.dotzuki-editor.json', JSON.stringify({
      name: 'B', dataRoot: '.', activities: [
        { id: 'data', type: 'data', config: { tables: [{ id: 'characters', dir: 'data/characters', idField: 'id' }] } },
        { id: 'map', type: 'map', config: { mapsDir: 'data/maps' } },
      ],
    }))
  })
  afterAll(() => { try { fs.rmSync(bareRoot, { recursive: true, force: true }) } catch { /* ignore */ } })

  function makeBareCtx() {
    return {
      actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
      project: createProjectContext(bareRoot), emit: () => {},
    } as ActionContext
  }

  it('buildReadTools drops character/quest tools without a story activity', async () => {
    const { buildReadTools } = await import('./tools')
    const tools = await buildReadTools(makeBareCtx())
    expect(tools.list_characters).toBeUndefined()
    expect(tools.read_character).toBeUndefined()
    expect(tools.list_quests).toBeUndefined()
    expect(tools.read_quest).toBeUndefined()
    expect(tools.list_tables).toBeDefined()
    expect(tools.list_scenes).toBeDefined()
  })

  it('buildProposeTools drops propose_story_edit without a story activity', async () => {
    const { buildProposeTools } = await import('./tools')
    const tools = await buildProposeTools(makeBareCtx(), new ChangeSet())
    expect(tools.propose_story_edit).toBeUndefined()
    expect(tools.propose_data_edit).toBeDefined()
  })

  it('buildReadTools/buildProposeTools keep story tools when a story activity exists', async () => {
    const { buildReadTools, buildProposeTools } = await import('./tools')
    const { ctx } = makeCtx()
    const read = await buildReadTools(ctx)
    expect(read.list_characters).toBeDefined()
    const propose = await buildProposeTools(ctx, new ChangeSet())
    expect(propose.propose_story_edit).toBeDefined()
  })
})

describe('actToolImpls (map/reference-image skills)', () => {
  it('buildActTools registers all six skills including generate_walk_sprite', async () => {
    const { buildActTools } = await import('./tools')
    const tools = await buildActTools(makeCtx().ctx)
    for (const n of [
      'list_image_providers', 'generate_map_backdrop', 'edit_map_backdrop',
      'trace_backdrop_to_map', 'generate_title_backdrop', 'generate_walk_sprite',
    ]) {
      expect(tools[n], n).toBeDefined()
    }
  })

  it('list_image_providers returns a status string (never throws)', async () => {
    const { actToolImpls } = await import('./tools')
    const r = actToolImpls(makeCtx().ctx)
    expect(typeof await r.list_image_providers()).toBe('string')
  })

  it('image skills error clearly when no credentialed image provider is available', async () => {
    const { actToolImpls } = await import('./tools')
    const r = actToolImpls(makeCtx().ctx) // ctx has no imageProviders
    expect(await r.generate_map_backdrop({ map: 'Town', prompt: 'forest' })).toMatch(/ERROR.*image provider/i)
    expect(await r.edit_map_backdrop({ map: 'Town', prompt: 'add a river' })).toMatch(/ERROR.*image provider/i)
    expect(await r.generate_title_backdrop({ prompt: 'epic title' })).toMatch(/ERROR.*image provider/i)
  })

  it('trace_backdrop_to_map errors without a source.png (fixture has no tiles activity either)', async () => {
    const { actToolImpls } = await import('./tools')
    const r = actToolImpls(makeCtx().ctx)
    // source.png check fires first in the fixture project
    expect(await r.trace_backdrop_to_map({ map: 'Town' })).toMatch(/ERROR.*source\.png/i)
  })

  it('trace_backdrop_to_map errors without a tiles activity when a source.png exists', async () => {
    const { actToolImpls } = await import('./tools')
    const { encodePNG, newImg } = await import('../spriteSheet/image')
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-tools-act-'))
    try {
      const cfg = JSON.stringify({
        name: 'A', dataRoot: '.', activities: [
          { id: 'map', type: 'map', config: { mapsDir: 'data/maps' } },
        ],
      })
      fs.mkdirSync(path.join(root, 'data/maps/Town'), { recursive: true })
      fs.writeFileSync(path.join(root, '.dotzuki-editor.json'), cfg, 'utf-8')
      fs.writeFileSync(path.join(root, 'data/maps/Town/source.png'), encodePNG(newImg(16, 16)))
      const ctx = {
        actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
        project: createProjectContext(root), emit: () => {},
      } as ActionContext
      const r = actToolImpls(ctx)
      expect(await r.trace_backdrop_to_map({ map: 'Town' })).toMatch(/ERROR.*tiles activity/i)
    } finally { try { fs.rmSync(root, { recursive: true, force: true }) } catch { /* ignore */ } }
  })

  it('trace_backdrop_to_map supports overwrite: true on an existing tilemap', async () => {
    const { actToolImpls } = await import('./tools')
    const { encodePNG, newImg } = await import('../spriteSheet/image')
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-tools-overwrite-'))
    try {
      fs.writeFileSync(path.join(root, '.dotzuki-editor.json'), JSON.stringify({
        name: 'O', dataRoot: './data', activities: [
          { id: 'map', type: 'map', config: { mapsDir: 'maps', tileSize: 16 } },
          { id: 'tiles', type: 'tiles', config: { tilesDir: 'tiles', tileSize: 16 } },
        ],
      }), 'utf-8')
      fs.mkdirSync(path.join(root, 'data/maps/Town'), { recursive: true })
      fs.mkdirSync(path.join(root, 'data/tiles'), { recursive: true })
      const img = newImg(32, 16)
      // Make pixels opaque so trace finds non-empty cells
      for (let i = 0; i < img.data.length; i += 4) {
        img.data[i] = 40; img.data[i + 1] = 160; img.data[i + 2] = 80; img.data[i + 3] = 255
      }
      fs.writeFileSync(path.join(root, 'data/maps/Town/source.png'), encodePNG(img))
      fs.writeFileSync(path.join(root, 'data/maps/Town/map.tmx.json'), JSON.stringify({ width: 1, height: 1, layers: [] }))

      const ctx = {
        actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
        project: createProjectContext(root), emit: () => {},
      } as ActionContext
      const r = actToolImpls(ctx)
      // Refuses without overwrite
      expect(await r.trace_backdrop_to_map({ map: 'Town' })).toMatch(/ERROR.*already has.*tilemap/i)
      // Succeeds with overwrite: true
      const ok = await r.trace_backdrop_to_map({ map: 'Town', overwrite: true })
      expect(String(ok)).toMatch(/OK: traced Town into a 2x1 tilemap/)
    } finally { try { fs.rmSync(root, { recursive: true, force: true }) } catch { /* ignore */ } }
  })

  it('generate_walk_sprite errors cleanly when no image provider is configured', async () => {
    const { actToolImpls } = await import('./tools')
    const r = actToolImpls(makeCtx().ctx)
    expect(await r.generate_walk_sprite({ targetId: 'player', description: 'blue armor hero' })).toMatch(/ERROR.*image provider/i)
  })
})

describe('closed-loop AI studio tools (rules, inspect_map, map-tiles, audio, check & simulate, mentions & RAG)', () => {
  it('read_rules + propose_rules_write validate RON vocabulary and round-trip via applyChange', async () => {
    const { applyChange } = await import('./apply')
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const propose = proposeToolImpls(ctx, cs)
    const read = readToolImpls(ctx)

    // Invalid hook op is rejected before staging
    const bad = await propose.propose_rules_write({
      content: 'Ruleset(stats:["hp"], types:["Fire"], resources:[], type_chart:[], effects:[Effect(id:"m", kind:Move, hooks:[Hook(on:"ModifyMove", do:[NotARealOp])])])',
    })
    expect(String(bad)).toMatch(/ERROR[\s\S]*unknown hook op/)
    expect(cs.proposals).toHaveLength(0)

    const validRon = [
      'Ruleset(',
      '    stats: ["hp", "attack", "defense", "speed"],',
      '    types: ["Fire", "Ice"],',
      '    resources: ["mp"],',
      '    type_chart: [ ( atk: "Fire", def: "Ice", mult: [2, 1] ) ],',
      '    effects: [],',
      ')',
    ].join('\n')
    const staged = await propose.propose_rules_write({ content: validRon, rationale: 'add Fire>Ice' })
    expect(staged).toMatchObject({ ok: true })
    expect(cs.proposals[0].target.kind).toBe('rules')

    const applied = applyChange(ctx.project, { target: cs.proposals[0].target, after: cs.proposals[0].after })
    expect(applied.ok).toBe(true)

    const readBack = JSON.parse(await read.read_rules())
    expect(readBack.valid).toBe(true)
    expect(readBack.summary.types).toEqual(['Fire', 'Ice'])
  })

  it('inspect_map renders ASCII walkability grid and propose_map_tiles_edit edits layers + collision', async () => {
    const { applyChange } = await import('./apply')
    const { ctx } = makeCtx()
    const read = readToolImpls(ctx)
    const cs = new ChangeSet()
    const propose = proposeToolImpls(ctx, cs)

    const info = JSON.parse(await read.inspect_map({ map: 'Town' }))
    expect(info.hasTmx).toBe(true)
    expect(info.width).toBe(4)
    expect(info.height).toBe(3)
    expect(info.asciiGrid).toContain('00 |')

    const res = await propose.propose_map_tiles_edit({
      map: 'Town',
      operations: [
        { op: 'paint_collision_rect', x: 0, y: 0, w: 4, h: 3, solid: true },
        { op: 'draw_path', points: [{ x: 0, y: 1 }, { x: 3, y: 1 }], gid: 2, clearCollision: true },
        { op: 'fill_rect', layer: 'deco', x: 1, y: 0, w: 2, h: 1, gid: 1 },
      ],
      rationale: 'carve walkable road through Town',
    })
    expect(res).toMatchObject({ ok: true })
    const prop = cs.proposals[0]
    expect(prop.target.kind).toBe('map-tiles')

    applyChange(ctx.project, { target: prop.target, after: prop.after })
    const afterInfo = JSON.parse(await read.inspect_map({ map: 'Town' }))
    // Row 0 blocked ('#'), row 1 carved walkable ('.')!
    const lines = String(afterInfo.asciiGrid).split('\n')
    expect(lines[0]).toContain('####')
    expect(lines[1]).toContain('....')
  })

  it('propose_audio_write validates TrackDef JSON and round-trips with list_audio / read_audio', async () => {
    const { applyChange } = await import('./apply')
    const { ctx } = makeCtx()
    const cs = new ChangeSet()
    const propose = proposeToolImpls(ctx, cs)
    const read = readToolImpls(ctx)

    const bad = await propose.propose_audio_write({ file: 'music/Bad.json', content: '{"id":"bad"}' })
    expect(String(bad)).toMatch(/ERROR/)
    const badChannel = await propose.propose_audio_write({
      file: 'music/Bad.json',
      content: '{"id":"bad","kind":"music","channels":[{}]}',
    })
    expect(String(badChannel)).toMatch(/ERROR.*hw/)

    const track = JSON.stringify({ id: 'TownTheme', kind: 'music', tempo: 120, channels: [] }, null, 2)
    const ok = await propose.propose_audio_write({ file: 'music/TownTheme.json', content: track })
    expect(ok).toMatchObject({ ok: true })
    applyChange(ctx.project, { target: cs.proposals[0].target, after: cs.proposals[0].after })

    const list = JSON.parse(await read.list_audio())
    expect(list.some((t: any) => t.id === 'TownTheme')).toBe(true)
    expect(JSON.parse(await read.read_audio({ file: 'TownTheme' })).tempo).toBe(120)
  })

  it('indexes rules.ron, .theme/.style, map objects.json, and audio in @mentions and RAG corpus', async () => {
    const { buildCorpus } = await import('../retrieval')
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-rag-'))
    try {
      const { scaffoldProject } = await import('../scaffold')
      scaffoldProject(root, { name: 'RagDemo', templateId: 'dotzuki' })
      fs.mkdirSync(path.join(root, 'assets/ui'), { recursive: true })
      fs.writeFileSync(path.join(root, 'assets/ui/main.theme'), '@theme dark {\n  ink = "#ffffff"\n}')
      fs.mkdirSync(path.join(root, 'data/audio/music'), { recursive: true })
      fs.writeFileSync(path.join(root, 'data/audio/music/overworld.json'), JSON.stringify({ id: 'overworld', kind: 'music', channels: [] }))

      const p = createProjectContext(root)
      const mentions = p.mentionIndex()
      expect(mentions.some(m => m.kind === 'rules' && m.id === 'rules.ron')).toBe(true)
      expect(mentions.some(m => m.kind === 'gui' && m.id === 'main.theme')).toBe(true)
      expect(mentions.some(m => m.kind === 'map' && m.id === 'StartTown')).toBe(true)
      expect(mentions.some(m => m.kind === 'audio' && (m.id === 'music/overworld.json' || m.label === 'overworld'))).toBe(true)

      const docs = buildCorpus(p)
      expect(docs.some(d => d.kind === 'rules' && d.id === 'rules:data/rules.ron')).toBe(true)
      expect(docs.some(d => d.kind === 'theme' && d.id === 'theme:main.theme')).toBe(true)
      expect(docs.some(d => d.kind === 'map' && d.id === 'map:StartTown:objects.json')).toBe(true)
      expect(docs.some(d => d.kind === 'audio' && d.id === 'audio:music/overworld.json')).toBe(true)

      // Also exercise check_project_integrity and simulate_battle_balance on the real scaffolded project!
      const actCtx = {
        actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
        project: p, emit: () => {},
      } as ActionContext
      const r = readToolImpls(actCtx)
      const checkRes = JSON.parse(await r.check_project_integrity({}))
      expect(checkRes).toMatchObject({ ok: true })

      const rawSim = await r.simulate_battle_balance({ encounter: 'bug-catcher', runs: 25, seed: 7 })
      if (rawSim.startsWith('ERROR:')) {
        expect(rawSim).toContain('dotzuki CLI binary not found')
      } else {
        const simRes = JSON.parse(rawSim)
        expect(simRes.runs).toBe(25)
        expect(typeof simRes.win_rate).toBe('number')
      }
    } finally {
      try { fs.rmSync(root, { recursive: true, force: true }) } catch { /* ignore */ }
    }
  })

  it('uses runtime collision1 layer names, resolves real prepared component cells in stamp_group, clips tile ops, and applies propose_map_edit cleanly on map.json-only maps', async () => {
    const { applyChange } = await import('./apply')
    const { prepareComponents } = await import('../componentAtlas')
    const { setProjectRootDir, resetConfigCache } = await import('../api/projectConfig')
    const { createMap } = await import('../api/mapCreate')
    const { PNG } = await import('pngjs')
    const prevRoot = process.env.DOTZUKI_PROJECT_ROOT
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-round42-tools-'))
    try {
      const { scaffoldProject } = await import('../scaffold')
      scaffoldProject(root, { name: 'TileAndMapTools', templateId: 'dotzuki' })
      setProjectRootDir(root)
      resetConfigCache()
      const p = createProjectContext(root)
      const actCtx = {
        actionId: 'assistant', input: {}, profile: {} as any, apiKey: 'k',
        project: p, emit: () => {},
      } as ActionContext

      // 1. Legacy/new map with ONLY `map.json` (just created by `createMap`):
      //    `inspect_map` reads effective `map.json`, while `propose_map_edit` + `applyChange`
      //    with `expect: prop.before` creates `objects.json` with ZERO false conflict!
      createMap(p, { name: 'FreshMeadow' })
      expect(fs.existsSync(path.join(root, 'data/maps/FreshMeadow/map.json'))).toBe(true)
      expect(fs.existsSync(path.join(root, 'data/maps/FreshMeadow/objects.json'))).toBe(false)

      const csMap = new ChangeSet()
      const propMapTools = proposeToolImpls(actCtx, csMap)
      const mapEditRes = await propMapTools.propose_map_edit({
        map: 'FreshMeadow',
        content: { npcs: [{ id: 1, name: 'Scout', x: 2, y: 2 }], warps: [], signs: [] },
        rationale: 'place Scout on FreshMeadow',
      })
      expect(mapEditRes).toMatchObject({ ok: true })
      const mapProp = csMap.proposals[0]!
      expect(mapProp.before).toBeNull()
      const appliedMap = applyChange(p, {
        target: mapProp.target,
        after: mapProp.after,
        expect: mapProp.before,
      })
      expect(appliedMap.ok).toBe(true)
      expect(appliedMap.conflict).toBeUndefined()
      expect(fs.existsSync(path.join(root, 'data/maps/FreshMeadow/objects.json'))).toBe(true)

      // 2. Save a 2×1 component group `g0001` where cell (0,0) is opaque red and cell (1,0) is transparent!
      const groupsDir = path.join(root, 'data/tiles/groups')
      fs.mkdirSync(groupsDir, { recursive: true })
      const mapTmxPath = p.mapTmxPath('StartTown')
      const baseTmx = JSON.parse(fs.readFileSync(mapTmxPath, 'utf-8'))
      const tileSize = Number(baseTmx.tilewidth) || 16
      // Seed an existing elevated `collision1` layer on StartTown so we verify `level: 1` mutates `collision1`!
      baseTmx.layers.push({
        id: 99,
        name: 'collision1',
        type: 'tilelayer',
        width: baseTmx.width,
        height: baseTmx.height,
        opacity: 1,
        visible: false,
        x: 0,
        y: 0,
        data: new Array<number>(baseTmx.width * baseTmx.height).fill(0),
      })
      fs.writeFileSync(mapTmxPath, JSON.stringify(baseTmx, null, 2), 'utf-8')

      const grpPng = new PNG({ width: tileSize * 2, height: tileSize })
      for (let y = 0; y < tileSize; y++) {
        for (let x = 0; x < tileSize; x++) {
          const idx = (y * grpPng.width + x) * 4
          grpPng.data[idx] = 220
          grpPng.data[idx + 1] = 40
          grpPng.data[idx + 2] = 40
          grpPng.data[idx + 3] = 255
        }
      }
      // Right half `(tileSize..2*tileSize)` stays alpha=0 transparent!
      fs.writeFileSync(path.join(groupsDir, 'g0001.png'), PNG.sync.write(grpPng))
      fs.writeFileSync(
        path.join(groupsDir, 'groups.json'),
        JSON.stringify({ groups: [{ id: 'g0001', name: 'RedArch', w: 2, h: 1, cells: ['', ''] }] }, null, 2),
        'utf-8',
      )

      // Before `prepareComponents`, stamping `g0001` MUST reject rather than substituting `fallbackGid`!
      const csUnprep = new ChangeSet()
      const unprepRes = await proposeToolImpls(actCtx, csUnprep).propose_map_tiles_edit({
        map: 'StartTown',
        operations: [{ op: 'stamp_group', groupId: 'g0001', x: 1, y: 1 }],
      })
      expect(String(unprepRes)).toMatch(/ERROR[\s\S]*not prepared/)

      // Prepare `g0001` into StartTown's atlas via `prepareComponents`!
      const prep = prepareComponents('StartTown', ['g0001'])
      const expectedOpaqueGid = prep.components[0]!.cells[0]!
      expect(expectedOpaqueGid).toBeGreaterThan(0)
      expect(prep.components[0]!.cells[1]).toBe(0)

      // Now stamp `g0001`, paint elevated `collision1` (`level: 1`), and test clipped off-map `fill_rect` & `draw_path`!
      const csTiles = new ChangeSet()
      const okTiles = await proposeToolImpls(actCtx, csTiles).propose_map_tiles_edit({
        map: 'StartTown',
        operations: [
          { op: 'fill_rect', layer: 'ground', x: -100, y: -100, w: 4096, h: 4096, gid: 1 },
          { op: 'stamp_group', layer: 'ground', groupId: 'g0001', x: 2, y: 2 },
          { op: 'paint_collision_rect', x: 1, y: 1, w: 2, h: 2, solid: true, level: 1 },
          { op: 'draw_path', points: [{ x: -2000, y: -2000 }, { x: -1000, y: -1000 }], width: 8, gid: 2 },
        ],
      })
      expect(okTiles).toMatchObject({ ok: true })
      const nextTmx = JSON.parse(csTiles.proposals[0]!.after)
      expect(nextTmx.layers.some((l: any) => l.name === 'collision_1')).toBe(false)
      const col1 = nextTmx.layers.find((l: any) => l.name === 'collision1')
      expect(col1.data[1 * nextTmx.width + 1]).toBe(1)

      const ground = nextTmx.layers.find((l: any) => l.name === 'ground')
      const col0 = nextTmx.layers.find((l: any) => l.name === 'collision')
      // Cell (2, 2) got the real prepared GID and solid collision; transparent cell (3, 2) kept underlying ground GID 1 and walkable collision 0!
      expect(ground.data[2 * nextTmx.width + 2]).toBe(expectedOpaqueGid)
      expect(ground.data[2 * nextTmx.width + 3]).toBe(1)
      expect(col0.data[2 * nextTmx.width + 2]).toBe(1)
      expect(col0.data[2 * nextTmx.width + 3]).toBe(0)

      // Out-of-range coordinates (`1e9`) reject cleanly in O(1)
      const badBounds = await proposeToolImpls(actCtx, new ChangeSet()).propose_map_tiles_edit({
        map: 'StartTown',
        operations: [{ op: 'fill_rect', x: 0, y: 0, w: 1_000_000_000, h: 1_000_000_000, gid: 1 }],
      })
      expect(String(badBounds)).toMatch(/ERROR[\s\S]*between 1 and 4096/)
    } finally {
      if (prevRoot) setProjectRootDir(prevRoot)
      resetConfigCache()
      try { fs.rmSync(root, { recursive: true, force: true }) } catch { /* ignore */ }
    }
  })
})
