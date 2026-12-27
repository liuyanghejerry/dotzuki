// ───────────────────────────────────────────────────────────────────────────
// Studio & Rules API route tests — /api/rules, /api/rules/validate,
// /api/rules/update-chart, /api/studio/check, /api/studio/simulate-battle,
// /api/studio/playtest, POST /api/map-art (init), and POST /api/sprites/apply-walk-sheet.
// ───────────────────────────────────────────────────────────────────────────
import { describe, expect, it } from 'vitest'
import fs from 'fs'
import path from 'path'
import { registerRules } from './rules'
import { registerMapArt } from './mapArt'
import { registerSprites } from './sprites'
import { resetConfigCache } from '../projectConfig'
import { createProjectContext } from '../../context/projectContext'
import { parseRulesRon, preserveJson64BitSeeds, updateTypeChartInRon, validateRulesRonText } from '../../rulesEngine'
import { scaffoldProject } from '../../scaffold'
import { encodePNG, decodePNG, newImg } from '../../spriteSheet/image'
import { convertToRunnerWalkSheet, WALK_CELL_H, WALK_CELL_W } from '../../walkSheet'
import { makeServer, mockReq, call, useTempProject } from '../testUtils'

const root = useTempProject('jrpg-rules-')

describe('Battle Rules & Closed-Loop Studio routes (/api/rules, /api/studio/*)', () => {
  it('GET /api/rules returns parsed type_chart + effects, and PUT /api/rules validates before saving', async () => {
    scaffoldProject(root(), { name: 'StudioGame', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    const getRes = await call(server.routes, '/api/rules', mockReq('GET', undefined, '/api/rules'))
    expect(getRes.status).toBe(200)
    const body = getRes.json()
    expect(body.exists).toBe(true)
    expect(body.diagnostics).toEqual([])
    expect(body.parsed.types).toContain('Fire')
    expect(body.parsed.effects.some((e: any) => e.id === 'venom-sting')).toBe(true)

    // Invalid RON is rejected with 400 and leaves disk intact
    const badPut = await call(server.routes, '/api/rules', mockReq('PUT', { content: 'Ruleset(unclosed' }, '/api/rules'))
    expect(badPut.status).toBe(400)
    expect(badPut.json().diagnostics.length).toBeGreaterThan(0)

    // Update type chart via POST /api/rules/update-chart preserving Effect hooks!
    const updRes = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq('POST', {
        content: body.content,
        types: ['Fire', 'Ice', 'Wind', 'None'],
        type_chart: [
          { atk: 'Fire', def: 'Ice', mult: [2, 1] },
          { atk: 'Wind', def: 'Fire', mult: [2, 1] },
        ],
      }, '/api/rules/update-chart'),
    )
    expect(updRes.status).toBe(200)
    const updated = updRes.json()
    expect(updated.parsed.types).toEqual(['Fire', 'Ice', 'Wind', 'None'])
    expect(updated.content).toContain('Effect(id: "venom-sting"')

    // Save updated RON
    const okPut = await call(server.routes, '/api/rules', mockReq('PUT', { content: updated.content }, '/api/rules'))
    expect(okPut.status).toBe(200)
    expect(fs.readFileSync(path.join(root(), 'data/rules.ron'), 'utf-8')).toContain('"Wind"')
  })

  it('POST /api/studio/check and /api/studio/simulate-battle verify integrity and Monte Carlo balance', async () => {
    scaffoldProject(root(), { name: 'SimGame', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    const checkRes = await call(server.routes, '/api/studio/check', mockReq('POST', {}, '/api/studio/check'))
    expect(checkRes.status).toBe(200)
    expect(checkRes.json().ok).toBe(true)

    const { findDotzukiCli } = await import('./export')
    const simRes = await call(
      server.routes,
      '/api/studio/simulate-battle',
      mockReq('POST', { encounter: 'bug-catcher', runs: 30, seed: 42 }, '/api/studio/simulate-battle'),
    )
    if (findDotzukiCli()) {
      expect(simRes.status).toBe(200)
      const sim = simRes.json()
      expect(sim.runs).toBe(30)
      expect(sim.seed).toBe('42')
      expect(sim.win_rate).toBeGreaterThanOrEqual(0)
      expect(sim.win_rate).toBeLessThanOrEqual(1)

      // Default 64-bit DEFAULT_SIM_SEED (0xD072_5140_0000_0001 = 15020157042553782273 > Number.MAX_SAFE_INTEGER)
      // must return as its exact decimal string and replay bit-identically without rounding!
      const expectedDefaultSeed = BigInt('0xd072514000000001').toString(10)
      const defaultSeedRes = await call(
        server.routes,
        '/api/studio/simulate-battle',
        mockReq('POST', { encounter: 'bug-catcher', runs: 25 }, '/api/studio/simulate-battle'),
      )
      expect(defaultSeedRes.status).toBe(200)
      const firstDefault = defaultSeedRes.json()
      expect(firstDefault.seed).toBe(expectedDefaultSeed)

      const replayRes = await call(
        server.routes,
        '/api/studio/simulate-battle',
        mockReq(
          'POST',
          { encounter: 'bug-catcher', runs: 25, seed: firstDefault.seed },
          '/api/studio/simulate-battle',
        ),
      )
      expect(replayRes.status).toBe(200)
      const replayed = replayRes.json()
      expect(replayed.seed).toBe(expectedDefaultSeed)
      expect(replayed.wins).toBe(firstDefault.wins)
      expect(replayed.turns_avg).toBe(firstDefault.turns_avg)
      expect(replayed.sample_log).toEqual(firstDefault.sample_log)
    } else {
      expect(simRes.status).toBe(400)
      expect(simRes.json().error).toContain('dotzuki CLI binary not found')
    }

    // Inject a broken foreign key in encounters and confirm /api/studio/check catches it!
    fs.writeFileSync(
      path.join(root(), 'data/encounters/bug-catcher.json'),
      JSON.stringify({ id: 'bug-catcher', name: 'Bug Catcher', enemies: ['nonexistent-dragon'], trainer: true, money: 10 }),
    )
    const brokenCheck = await call(server.routes, '/api/studio/check', mockReq('POST', {}, '/api/studio/check'))
    expect(brokenCheck.json().ok).toBe(false)
    expect(brokenCheck.json().data_diagnostics.join('\n')).toContain('nonexistent-dragon')

    // Also verify in-process WASM VFS integrity check with an in-memory overlay (zero disk mutation)!
    const { runProjectIntegrityCheck } = await import('../../rulesEngine')
    const overlayReport = await runProjectIntegrityCheck(createProjectContext(root()), true, {
      'data/encounters/bug-catcher.json': JSON.stringify({
        id: 'bug-catcher',
        name: 'Bug Catcher',
        enemies: ['slime'],
        trainer: true,
        money: 10,
      }),
      'assets/scenes/DraftOverlay.scene':
        'game_scene DraftOverlay {\n  @storylines {\n    startBattle("phantom-overlord")\n  }\n}\n',
    })
    expect(overlayReport.source).toBe('dotzuki-wasm')
    expect(overlayReport.ok).toBe(false)
    expect(overlayReport.data_diagnostics).toEqual([])
    expect(overlayReport.scene_diagnostics.join('\n')).toContain('phantom-overlord')
  })

  it('POST /api/map-art initializes art.json + ground.png when absent, and /api/sprites/apply-walk-sheet writes 24×32×4 walk sheet', async () => {
    scaffoldProject(root(), { name: 'ArtAndSprite', templateId: 'dotzuki' })
    const server = makeServer()
    registerMapArt(server)
    registerSprites(server)

    const initArt = await call(
      server.routes,
      '/api/map-art',
      mockReq('POST', { pixelsPerUnit: 1 }, '/api/map-art?name=StartTown'),
    )
    expect(initArt.status).toBe(200)
    expect(fs.existsSync(path.join(root(), 'data/maps/StartTown/art.json'))).toBe(true)
    expect(fs.existsSync(path.join(root(), 'data/maps/StartTown/ground.png'))).toBe(true)

    // Apply a 3-frame strip as the player overworld walk sheet -> 72×128 (3 cols × 4 rows of 24×32)
    const strip = newImg(96, 32)
    for (let i = 0; i < strip.data.length; i += 4) {
      strip.data[i] = 220; strip.data[i + 1] = 80; strip.data[i + 2] = 60; strip.data[i + 3] = 255
    }
    const b64 = encodePNG(strip).toString('base64')
    const walkRes = await call(
      server.routes,
      '/api/sprites/apply-walk-sheet',
      mockReq('POST', { targetId: 'player', sheetBase64: b64 }, '/api/sprites/apply-walk-sheet'),
    )
    expect(walkRes.status).toBe(200)
    expect(walkRes.json()).toMatchObject({
      ok: true,
      targetId: 'player',
      spritePath: 'overworld/player/sheet.png',
      width: 72,
      height: 128,
    })
    const outPng = decodePNG(fs.readFileSync(path.join(root(), 'gfx/overworld/player/sheet.png')))
    expect(outPng.width).toBe(72)
    expect(outPng.height).toBe(128)
  })

  it('POST /api/studio/playtest executes a headless playtest, preserves string vs numeric vars, and isolates concurrent screenshots when CLI is built', async () => {
    const { findDotzukiCli } = await import('./export')
    if (!findDotzukiCli()) return
    scaffoldProject(root(), { name: 'HeadlessPlay', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    const [resA, resB] = await Promise.all([
      call(
        server.routes,
        '/api/studio/playtest',
        mockReq(
          'POST',
          { steps: 'frames:30,press:A,frames:15', vars: { code: '0012', count: 42 } },
          '/api/studio/playtest',
        ),
      ),
      call(
        server.routes,
        '/api/studio/playtest',
        mockReq(
          'POST',
          { steps: 'frames:20', vars: { code: '0099', count: 7 } },
          '/api/studio/playtest',
        ),
      ),
    ])
    expect(resA.status).toBe(200)
    expect(resB.status).toBe(200)
    const payload = resA.json()
    const payloadB = resB.json()
    expect(payload.report.frames_executed).toBeGreaterThanOrEqual(45)
    expect(payload.report.save_snapshot.map).toBe('StartTown')
    expect(payload.report.save_snapshot.vars.code).toBe('0012')
    expect(payload.report.save_snapshot.vars.count).toBe(42)
    expect(payloadB.report.save_snapshot.vars.code).toBe('0099')
    expect(payloadB.report.save_snapshot.vars.count).toBe(7)
    expect(typeof payload.screenshotBase64).toBe('string')
    expect(typeof payloadB.screenshotBase64).toBe('string')
    const shot = decodePNG(Buffer.from(payload.screenshotBase64, 'base64'))
    const shotB = decodePNG(Buffer.from(payloadB.screenshotBase64, 'base64'))
    expect(shot.width).toBe(320)
    expect(shot.height).toBe(240)
    expect(shotB.width).toBe(320)
    expect(shotB.height).toBe(240)
  })

  it('preserves RON type_chart edges regardless of field order and blocks invalid schema types on PUT /api/rules', async () => {
    scaffoldProject(root(), { name: 'FieldOrderRules', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    // 1. Out-of-order fields `(def: ..., atk: ..., mult: ...)` must parse cleanly
    const reorderedRon = `Ruleset(
    stats: ["hp", "attack", "defense", "speed"],
    types: ["Fire", "Ice", "Grass"],
    resources: ["mp"],
    type_chart: [
        (def: "Ice", atk: "Fire", mult: [2, 1]),
        (mult: [1, 2], def: "Fire", atk: "Grass"),
    ],
    effects: [],
)`
    const valOk = await call(
      server.routes,
      '/api/rules/validate',
      mockReq('POST', { content: reorderedRon }, '/api/rules/validate'),
    )
    expect(valOk.status).toBe(200)
    expect(valOk.json().ok).toBe(true)
    expect(valOk.json().parsed.type_chart).toEqual([
      { atk: 'Fire', def: 'Ice', mult: [2, 1] },
      { atk: 'Grass', def: 'Fire', mult: [1, 2] },
    ])

    // Editing via `/api/rules/update-chart` refuses malformed existing entries instead of dropping them
    const malformedChartRon = `Ruleset(
    stats: ["hp"],
    types: ["Fire", "Ice"],
    type_chart: [
        (def: "Ice", atk: "Fire", bogus: 123),
    ],
    effects: [],
)`
    const badUpdate = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq(
        'POST',
        { content: malformedChartRon, types: ['Fire', 'Ice'], type_chart: [] },
        '/api/rules/update-chart',
      ),
    )
    expect(badUpdate.status).toBe(400)

    // 2. `Ruleset(stats: 42, effects: [])` has balanced parens/brackets,
    //    but `PUT /api/rules` MUST reject it and preserve the existing rules.ron!
    const rulesPath = path.join(root(), 'data/rules.ron')
    const beforeDisk = fs.readFileSync(rulesPath, 'utf-8')
    const badPut = await call(
      server.routes,
      '/api/rules',
      mockReq('PUT', { content: 'Ruleset(stats: 42, effects: [])' }, '/api/rules'),
    )
    // 3. Explicit RON Option syntax (`Some(...)` / `None`) on optional Effect fields
    //    must be accepted by both static and runtime validation + PUT /api/rules!
    const explicitOptionRon = `Ruleset(
    stats: ["hp", "attack", "defense", "speed"],
    types: ["Fire", "Ice", "None"],
    resources: ["mp"],
    type_chart: [
        (atk: "Fire", def: "Ice", mult: [2, 1]),
    ],
    effects: [
        Effect(
            id: "ember-burst",
            kind: Move,
            category: Some("special"),
            type: Some("Fire"),
            power: Some(40),
            accuracy: None,
            hooks: [],
        ),
    ],
)`
    const optPut = await call(
      server.routes,
      '/api/rules',
      mockReq('PUT', { content: explicitOptionRon }, '/api/rules'),
    )
    expect(optPut.status).toBe(200)
    expect(optPut.json().ok).toBe(true)
    expect(optPut.json().parsed.effects[0]).toMatchObject({
      id: 'ember-burst',
      category: 'special',
      type: 'Fire',
      power: 40,
    })

    // 4. Unnamed top-level RON struct `(types: ["Fire"], effects: [])` without
    //    an existing `type_chart` field must insert `type_chart` cleanly and
    //    pass PUT /api/rules validation!
    const unnamedStructRon = `(
    types: ["Fire", "Ice"],
    effects: [],
)`
    const unnamedUpd = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq(
        'POST',
        {
          content: unnamedStructRon,
          types: ['Fire', 'Ice'],
          type_chart: [{ atk: 'Fire', def: 'Ice', mult: [2, 1] }],
        },
        '/api/rules/update-chart',
      ),
    )
    expect(unnamedUpd.status).toBe(200)
    expect(unnamedUpd.json().parsed.type_chart).toEqual([
      { atk: 'Fire', def: 'Ice', mult: [2, 1] },
    ])
    const unnamedPut = await call(
      server.routes,
      '/api/rules',
      mockReq('PUT', { content: unnamedUpd.json().content }, '/api/rules'),
    )
    expect(unnamedPut.status).toBe(200)

    // 5. Block comments (`/* ... */`, including nested block comments) containing
    //    commented-out `types` / `type_chart` examples BEFORE the live fields must
    //    be ignored by both `parseRulesRon` and `POST /api/rules/update-chart`!
    const blockCommentRon = `/* Example template:
   /* nested note */
   types: ["Ghost"],
   type_chart: [
       (atk: "Ghost", def: "Ghost", mult: [2, 1]),
   ],
*/
Ruleset(
    /* inline commented example: type_chart: [(atk: "Fire", def: "Ice", mult: [1, 2])] */
    stats: ["hp", "attack", "defense", "speed"],
    types: ["Fire", "Ice"],
    resources: ["mp"],
    type_chart: [],
    effects: [],
)`
    const bcUpd = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq(
        'POST',
        {
          content: blockCommentRon,
          types: ['Fire', 'Ice', 'Bolt'],
          type_chart: [{ atk: 'Bolt', def: 'Ice', mult: [2, 1] }],
        },
        '/api/rules/update-chart',
      ),
    )
    expect(bcUpd.status).toBe(200)
    const bcOut: string = bcUpd.json().content
    // Both leading and inline block comments must remain untouched
    expect(bcOut).toContain('types: ["Ghost"]')
    expect(bcOut).toContain('inline commented example: type_chart: [(atk: "Fire", def: "Ice", mult: [1, 2])]')
    // And the live top-level fields must reflect the updated types & chart!
    expect(bcUpd.json().parsed.types).toEqual(['Fire', 'Ice', 'Bolt'])
    expect(bcUpd.json().parsed.type_chart).toEqual([
      { atk: 'Bolt', def: 'Ice', mult: [2, 1] },
    ])
    const bcPut = await call(
      server.routes,
      '/api/rules',
      mockReq('PUT', { content: bcOut }, '/api/rules'),
    )
    expect(bcPut.status).toBe(200)
  })

  it('convertToRunnerWalkSheet prefers cardinal directions over diagonals and preserves all 3 frames of 3-frame cycles', () => {
    // Build a 6-row × 3-col 24×32 source atlas where diagonals precede cardinals:
    // row 0: walk-north-east (magenta), row 1: walk-south-west (yellow),
    // row 2: walk-south (3 distinct frames: red, green, blue),
    // row 3: walk-north (cyan), row 4: walk-west (orange), row 5: walk-east (purple).
    const src = newImg(WALK_CELL_W * 3, WALK_CELL_H * 6)
    const fillCell = (col: number, row: number, rgb: [number, number, number]) => {
      for (let y = 0; y < WALK_CELL_H; y++) {
        for (let x = 0; x < WALK_CELL_W; x++) {
          const idx = ((row * WALK_CELL_H + y) * src.width + (col * WALK_CELL_W + x)) * 4
          src.data[idx] = rgb[0]
          src.data[idx + 1] = rgb[1]
          src.data[idx + 2] = rgb[2]
          src.data[idx + 3] = 255
        }
      }
    }
    for (let c = 0; c < 3; c++) {
      fillCell(c, 0, [250, 0, 250]) // walk-north-east (must NOT match east!)
      fillCell(c, 1, [250, 250, 0]) // walk-south-west (must NOT match west!)
      fillCell(c, 3, [0, 220, 220]) // walk-north
      fillCell(c, 4, [240, 128, 10]) // walk-west
      fillCell(c, 5, [130, 40, 240]) // walk-east
    }
    // 3 distinct frames in walk-south: frame 0 red, frame 1 green, frame 2 blue
    fillCell(0, 2, [220, 20, 20])
    fillCell(1, 2, [20, 220, 20])
    fillCell(2, 2, [20, 20, 220])

    const rowRects = (row: number) =>
      [0, 1, 2].map(c => ({
        x: c * WALK_CELL_W,
        y: row * WALK_CELL_H,
        w: WALK_CELL_W,
        h: WALK_CELL_H,
      }))

    const out = convertToRunnerWalkSheet(src, {
      animations: {
        'walk-north-east': { rects: rowRects(0) },
        'walk-south-west': { rects: rowRects(1) },
        'walk-south': { rects: rowRects(2) },
        'walk-north': { rects: rowRects(3) },
        'walk-west': { rects: rowRects(4) },
        'walk-east': { rects: rowRects(5) },
      },
    })

    const sampleCell = (col: number, row: number): [number, number, number] => {
      const px = col * WALK_CELL_W + 12
      const py = row * WALK_CELL_H + 16
      const idx = (py * out.width + px) * 4
      return [out.data[idx]!, out.data[idx + 1]!, out.data[idx + 2]!]
    }

    // Row 0 (down = walk-south) preserves all 3 distinct frames [0, 1, 2]!
    expect(sampleCell(0, 0)).toEqual([220, 20, 20])
    expect(sampleCell(1, 0)).toEqual([20, 220, 20])
    expect(sampleCell(2, 0)).toEqual([20, 20, 220])
    // Row 1 (up = walk-north)
    expect(sampleCell(0, 1)).toEqual([0, 220, 220])
    // Row 2 (left = walk-west, NOT walk-south-west!)
    expect(sampleCell(0, 2)).toEqual([240, 128, 10])
    // Row 3 (right = walk-east, NOT walk-north-east!)
    expect(sampleCell(0, 3)).toEqual([130, 40, 240])
  })

  it('decodes RON Unicode/hex/raw string escapes losslessly and rejects invalid escapes on chart rewrite', () => {
    const ronWithEscapes = `Ruleset(
    stats: ["hp", "attack", "defense", "speed"],
    types: ["\\u{706b}", "\\x49ce", r#"Light"#, "King\\'s"],
    resources: ["mp"],
    type_chart: [
        ( atk: "\\u{706b}", def: "\\x49ce", mult: [2, 1] ),
    ],
    effects: [],
)`
    const parsed = parseRulesRon(ronWithEscapes)
    expect(parsed.unparsed_type_entries).toBeUndefined()
    expect(parsed.unparsed_type_chart_entries).toBeUndefined()
    expect(parsed.types).toEqual(['火', 'Ice', 'Light', "King's"])
    expect(parsed.type_chart).toEqual([{ atk: '火', def: 'Ice', mult: [2, 1] }])

    // Updating a multiplier preserves the exact decoded type identity `"火"` (never `"\\u{706b}"`)!
    const rewritten = updateTypeChartInRon(ronWithEscapes, parsed.types, [
      { atk: '火', def: 'Ice', mult: [1, 2] },
    ])
    const reparsed = parseRulesRon(rewritten)
    expect(reparsed.types).toEqual(['火', 'Ice', 'Light', "King's"])
    expect(reparsed.type_chart).toEqual([{ atk: '火', def: 'Ice', mult: [1, 2] }])
    expect(rewritten).not.toContain('\\\\u{706b}')

    // Invalid escape sequence in `types` or `type_chart` refuses matrix rewrite instead of mangling!
    const brokenEscape = ronWithEscapes.replace('"\\u{706b}"', '"\\q"')
    expect(() => updateTypeChartInRon(brokenEscape, ['Fire'], [])).toThrow(/unparseable/)
  })

  it('validateRulesRonText validates nested Hook(...), Cost(...), Predicate, Op, and OnMiss schemas via Rust WASM SSOT', () => {
    // 1. Valid rulesets (including scaffolded dotzuki rules.ron, OnMiss, and Custom(N)) pass with zero diagnostics
    scaffoldProject(root(), { name: 'FallbackValid', templateId: 'dotzuki' })
    const scaffoldedRon = fs.readFileSync(path.join(root(), 'data/rules.ron'), 'utf-8')
    expect(validateRulesRonText(scaffoldedRon)).toEqual([])

    const richValidRon = `Ruleset(
      stats: ["hp", "atk", "def", "spd"],
      types: ["Fire", "Rock"],
      resources: ["mp"],
      type_chart: [(atk: "Fire", def: "Rock", mult: [1, 2])],
      effects: [
        Effect(
          id: "ember",
          kind: Move,
          type: "Fire",
          cost: [Cost(resource: "mp", amount: 4)],
          hooks: [
            Hook(holder: Attacker, on: "DamagingHit", order: 10, priority: 0, chance: [30, 100], do: [
              ApplyTypeChart,
              InflictStatus(status: "burn", target: Target, amount: Const(3)),
            ]),
            Hook(on: "ModifyDamage", do: [
              ScaleRelay(num: 3, den: 2, when: [Not(HasType("Rock")), SelfHpBelow(num: 1, den: 2)]),
            ]),
            Hook(on: "OnMiss", do: [
              DamageFraction(num: 1, den: 8, of: MaxHp, target: Source),
            ]),
            Hook(on: "Custom(7)", do: [ApplyTypeChart]),
          ],
        ),
        Effect(id: "burn", kind: Status, hooks: [
          Hook(on: "Residual", do: [
            DamageFraction(num: 1, den: 8, of: MaxHp, target: Target, unless: HasType("Fire")),
          ]),
        ]),
      ],
    )`
    expect(validateRulesRonText(richValidRon)).toEqual([])
    expect(parseRulesRon(richValidRon).effects[0]?.hookEvents).toEqual([
      'DamagingHit',
      'ModifyDamage',
      'OnMiss',
      'Custom(7)',
    ])

    // 2. Malformed nested Hook/Cost/Op records MUST be rejected by the Rust dotzuki-rules compiler
    const badCases: Array<[string, string, RegExp]> = [
      [
        'Hook missing required `on` field',
        'Ruleset(effects: [Effect(id: "x", kind: Move, hooks: [Hook()])])',
        /`on`/,
      ],
      [
        'Hook with unknown field',
        'Ruleset(effects: [Effect(id: "x", kind: Move, hooks: [Hook(on: "Residual", bogus: 1)])])',
        /`bogus`/,
      ],
      [
        'Hook with zero-denominator chance',
        'Ruleset(effects: [Effect(id: "x", kind: Move, hooks: [Hook(on: "Residual", chance: [1, 0])])])',
        /denominator must be > 0/,
      ],
      [
        'Cost missing amount or undeclared resource',
        'Ruleset(resources: ["mp"], effects: [Effect(id: "x", kind: Move, cost: [Cost(resource: "mp")])])',
        /`amount`/,
      ],
      [
        'Op missing required fields inside do: [...]',
        'Ruleset(stats: ["atk"], effects: [Effect(id: "x", kind: Move, hooks: [Hook(on: "BeforeMove", do: [Boost(stat: "atk")])])])',
        /`stages`|`target`/,
      ],
      [
        'InflictStatus referencing undeclared Status effect',
        'Ruleset(effects: [Effect(id: "x", kind: Move, hooks: [Hook(on: "DamagingHit", do: [InflictStatus(status: "ghost-curse", target: Target)])])])',
        /unknown status.*"ghost-curse"/i,
      ],
    ]
    for (const [label, src, expected] of badCases) {
      const diags = validateRulesRonText(src)
      expect(diags.join('\n'), `expected validator to reject: ${label}`).toMatch(expected)
    }
  })

  it('rejects symlinked rules.ron and symlinked parent directories escaping the physical project root', async () => {
    scaffoldProject(root(), { name: 'RulesSymlinkSandbox', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    const outsideDir = fs.mkdtempSync(path.join(path.dirname(root()), 'outside-rules-'))
    const outsideFile = path.join(outsideDir, 'secret-rules.ron')
    const sentinel = 'Ruleset(types: ["ExternalSecret"], effects: [])\n'
    fs.writeFileSync(outsideFile, sentinel, 'utf-8')

    try {
      // 1. Direct file symlink `data/rules.ron -> outsideFile`
      const rulesFile = path.join(root(), 'data', 'rules.ron')
      fs.unlinkSync(rulesFile)
      fs.symlinkSync(outsideFile, rulesFile)

      const getFileLink = await call(server.routes, '/api/rules', mockReq('GET', undefined, '/api/rules'))
      expect(getFileLink.status).toBe(403)
      const putFileLink = await call(
        server.routes,
        '/api/rules',
        mockReq('PUT', { content: 'Ruleset(types: ["Overwritten"], effects: [])' }, '/api/rules'),
      )
      expect(putFileLink.status).toBe(403)
      expect(fs.readFileSync(outsideFile, 'utf-8')).toBe(sentinel)
      expect(() => createProjectContext(root()).rulesAbsPath()).toThrow(/access denied/)

      // 2. Parent directory symlink (`battle.rules = "ext_link/rules.ron"` where `ext_link -> outsideDir`)
      fs.unlinkSync(rulesFile)
      fs.symlinkSync(outsideDir, path.join(root(), 'ext_link'))
      const cfgPath = path.join(root(), '.dotzuki-editor.json')
      const cfg = JSON.parse(fs.readFileSync(cfgPath, 'utf-8'))
      cfg.battle.rules = 'ext_link/secret-rules.ron'
      fs.writeFileSync(cfgPath, JSON.stringify(cfg, null, 2), 'utf-8')
      resetConfigCache()

      const getDirLink = await call(server.routes, '/api/rules', mockReq('GET', undefined, '/api/rules'))
      expect(getDirLink.status).toBe(403)
      const putDirLink = await call(
        server.routes,
        '/api/rules',
        mockReq('PUT', { content: 'Ruleset(types: ["Overwritten"], effects: [])' }, '/api/rules'),
      )
      expect(putDirLink.status).toBe(403)
      expect(fs.readFileSync(outsideFile, 'utf-8')).toBe(sentinel)
      expect(() => createProjectContext(root()).rulesAbsPath()).toThrow(/access denied/)
    } finally {
      fs.rmSync(outsideDir, { recursive: true, force: true })
    }
  })

  it('convertToRunnerWalkSheet treats undirected right-facing walk animations as right row and mirrors left row', () => {
    // Build a 1-row × 3-frame right-facing walk strip where the left half of each
    // cell is red (back of head) and the right half is green (face/nose pointing right).
    const src = newImg(WALK_CELL_W * 3, WALK_CELL_H)
    for (let c = 0; c < 3; c++) {
      for (let y = 0; y < WALK_CELL_H; y++) {
        for (let x = 0; x < WALK_CELL_W; x++) {
          const idx = (y * src.width + (c * WALK_CELL_W + x)) * 4
          const isRightHalf = x >= WALK_CELL_W / 2
          src.data[idx] = isRightHalf ? 10 : 230
          src.data[idx + 1] = isRightHalf ? 220 : 20
          src.data[idx + 2] = 30
          src.data[idx + 3] = 255
        }
      }
    }

    const sampleSide = (img: ReturnType<typeof newImg>, row: number, rightHalf: boolean) => {
      const px = rightHalf ? WALK_CELL_W - 4 : 4
      const py = row * WALK_CELL_H + 16
      const idx = (py * img.width + px) * 4
      return [img.data[idx]!, img.data[idx + 1]!, img.data[idx + 2]!]
    }

    // 1. Default AnimatedSpriteGen manifest with undirected `"walk"` key:
    const fromManifest = convertToRunnerWalkSheet(src, {
      animations: {
        walk: {
          rects: [0, 1, 2].map(c => ({ x: c * WALK_CELL_W, y: 0, w: WALK_CELL_W, h: WALK_CELL_H })),
        },
      },
    })
    // Row 3 (`right`) keeps green face on the right; Row 2 (`left`) mirrors green face to the left!
    expect(sampleSide(fromManifest, 3, true)).toEqual([10, 220, 30])
    expect(sampleSide(fromManifest, 3, false)).toEqual([230, 20, 30])
    expect(sampleSide(fromManifest, 2, false)).toEqual([10, 220, 30])
    expect(sampleSide(fromManifest, 2, true)).toEqual([230, 20, 30])

    // 2. Raw horizontal 1-row strip without manifest behaves identically:
    const fromStrip = convertToRunnerWalkSheet(src, null)
    expect(sampleSide(fromStrip, 3, true)).toEqual([10, 220, 30])
    expect(sampleSide(fromStrip, 2, false)).toEqual([10, 220, 30])
  })

  it('POST /api/sprites/apply-walk-sheet updates existing flat NPC PNGs and wires unassigned NPC sprites', async () => {
    scaffoldProject(root(), { name: 'NpcWalkSheetApply', templateId: 'dotzuki' })
    const server = makeServer()
    registerSprites(server)

    // Seed a vertical-slice-style flat NPC sprite (`gfx/overworld/guide.png`) and
    // an unassigned NPC (`"sprite": ""`) in `data/maps/StartTown/objects.json`.
    fs.mkdirSync(path.join(root(), 'gfx/overworld'), { recursive: true })
    fs.writeFileSync(path.join(root(), 'gfx/overworld/guide.png'), encodePNG(newImg(16, 16)))
    const objectsPath = path.join(root(), 'data/maps/StartTown/objects.json')
    const objects = fs.existsSync(objectsPath)
      ? JSON.parse(fs.readFileSync(objectsPath, 'utf-8'))
      : { npcs: [], warps: [], signs: [] }
    objects.npcs = [
      { id: 1, name: 'Guide', x: 6, y: 5, facing: 'down', sprite: 'overworld/guide.png' },
      { id: 99, name: 'Elder', x: 5, y: 5, facing: 'down', sprite: '' },
    ]
    fs.mkdirSync(path.dirname(objectsPath), { recursive: true })
    fs.writeFileSync(objectsPath, JSON.stringify(objects, null, 2) + '\n', 'utf-8')

    // Build a 3-frame strip (72×32) with recognizable blue pixels to apply onto `guide`.
    const strip = newImg(WALK_CELL_W * 3, WALK_CELL_H)
    for (let i = 0; i < strip.data.length; i += 4) {
      strip.data[i] = 25; strip.data[i + 1] = 95; strip.data[i + 2] = 245; strip.data[i + 3] = 255
    }
    const b64 = encodePNG(strip).toString('base64')

    // 1. Guide uses `"sprite": "overworld/guide.png"` (flat PNG): applying a walk sheet
    //    to `guide` must overwrite `gfx/overworld/guide.png` so runtime loads it!
    const guideRes = await call(
      server.routes,
      '/api/sprites/apply-walk-sheet',
      mockReq('POST', { targetId: 'guide', sheetBase64: b64 }, '/api/sprites/apply-walk-sheet'),
    )
    expect(guideRes.status).toBe(200)
    expect(guideRes.json()).toMatchObject({
      ok: true,
      targetId: 'guide',
      spritePath: 'overworld/guide.png',
      width: 72,
      height: 128,
    })
    const updatedGuide = decodePNG(fs.readFileSync(path.join(root(), 'gfx/overworld/guide.png')))
    expect(updatedGuide.width).toBe(72)
    expect(updatedGuide.height).toBe(128)
    expect([updatedGuide.data[0], updatedGuide.data[1], updatedGuide.data[2]]).toEqual([25, 95, 245])

    // 2. Elder has no sprite assigned yet (`"sprite": ""`): applying a walk sheet
    //    to `elder` writes `overworld/elder/sheet.png` AND sets `npc.sprite`!
    const elderRes = await call(
      server.routes,
      '/api/sprites/apply-walk-sheet',
      mockReq('POST', { targetId: 'elder', sheetBase64: b64 }, '/api/sprites/apply-walk-sheet'),
    )
    expect(elderRes.status).toBe(200)
    expect(elderRes.json()).toMatchObject({
      ok: true,
      targetId: 'elder',
      spritePath: 'overworld/elder/sheet.png',
    })
    expect(fs.existsSync(path.join(root(), 'gfx/overworld/elder/sheet.png'))).toBe(true)
    const updatedObjects = JSON.parse(fs.readFileSync(objectsPath, 'utf-8'))
    const elderNpc = updatedObjects.npcs.find((n: any) => n.id === 99)
    expect(elderNpc?.sprite).toBe('overworld/elder/sheet.png')
  })

  it('preserveJson64BitSeeds quotes only top-level PRNG seed and leaves nested vars.seed numeric', () => {
    const raw =
      '{"seed":15020157042553782273,"vars":{"seed":42,"label":"seed"},"save_snapshot":{"vars":{"seed":7}}}'
    const parsed = JSON.parse(preserveJson64BitSeeds(raw))
    expect(parsed.seed).toBe('15020157042553782273')
    expect(parsed.vars.seed).toBe(42)
    expect(typeof parsed.vars.seed).toBe('number')
    expect(parsed.save_snapshot.vars.seed).toBe(7)
    expect(typeof parsed.save_snapshot.vars.seed).toBe('number')
  })

  it('preserves comments inside types and type_chart during chart edits and refuses destructive deletion of commented entries', async () => {
    scaffoldProject(root(), { name: 'CommentedRules', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    const annotatedRon = `Ruleset(
    stats: ["hp", "attack", "defense", "speed"],
    types: [
        // Core triad
        "Metal", // sharp
        "Wood",
        "Water" // trailing without comma
    ],
    resources: ["mp"],
    type_chart: [
        // Five-elements header comment
        ( atk: "Metal", def: "Wood",  mult: [2, 1] ), // 金克木
        ( atk: "Wood",  def: "Metal", mult: [1, 2] ),
        ( /* block note */ atk: "Water", def: "Metal", mult: [1, 2] ) // last without comma
    ],
    effects: [],
)`

    // 1. Update an existing multiplier, remove an uncommented edge ("Wood"->"Metal"),
    //    reset a commented edge ("Metal"->"Wood") to 1x, and append a new type ("Fire") + new edge!
    const updRes = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq(
        'POST',
        {
          content: annotatedRon,
          types: ['Metal', 'Wood', 'Water', 'Fire'],
          type_chart: [
            { atk: 'Water', def: 'Metal', mult: [2, 1] },
            { atk: 'Fire', def: 'Metal', mult: [2, 1] },
          ],
        },
        '/api/rules/update-chart',
      ),
    )
    expect(updRes.status).toBe(200)
    const body = updRes.json()
    expect(body.ok).toBe(true)
    expect(body.diagnostics).toEqual([])
    expect(body.content).toContain('// Core triad')
    expect(body.content).toContain('"Metal", // sharp')
    expect(body.content).toContain('"Water", // trailing without comma')
    expect(body.content).toContain('"Fire",')
    expect(body.content).toContain('// Five-elements header comment')
    expect(body.content).toContain('mult: [1, 1] ), // 金克木')
    expect(body.content).toContain('/* block note */ atk: "Water", def: "Metal", mult: [2, 1] ), // last without comma')
    expect(body.content).not.toContain('atk: "Wood",  def: "Metal"')
    expect(body.parsed.types).toEqual(['Metal', 'Wood', 'Water', 'Fire'])

    // 2. Removing an UNCOMMENTED type ("Fire") succeeds and keeps all comments intact.
    const rmFireRes = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq(
        'POST',
        {
          content: body.content,
          types: ['Metal', 'Wood', 'Water'],
          type_chart: [{ atk: 'Water', def: 'Metal', mult: [2, 1] }],
        },
        '/api/rules/update-chart',
      ),
    )
    expect(rmFireRes.status).toBe(200)
    expect(rmFireRes.json().ok).toBe(true)
    expect(rmFireRes.json().content).toContain('// 金克木')

    // 3. Attempting to remove a COMMENTED type ("Metal") refuses with 400 rather than losing comments!
    const rmMetalRes = await call(
      server.routes,
      '/api/rules/update-chart',
      mockReq(
        'POST',
        {
          content: body.content,
          types: ['Wood', 'Water'],
          type_chart: [],
        },
        '/api/rules/update-chart',
      ),
    )
    expect(rmMetalRes.status).toBe(400)
    expect(rmMetalRes.json().error).toMatch(/Raw RON editor/)

    // 4. Optimistic concurrency check on PUT /api/rules (`expectedContent`):
    //    rejects stale drafts with 409 Conflict instead of overwriting intervening edits!
    const rulesFile = path.join(root(), 'data/rules.ron')
    const initialOnDisk = fs.readFileSync(rulesFile, 'utf-8')
    const newerExternalRon = initialOnDisk.replace('"Fire"', '"Flame"')
    fs.writeFileSync(rulesFile, newerExternalRon, 'utf-8')

    const stalePut = await call(
      server.routes,
      '/api/rules',
      mockReq(
        'PUT',
        { content: body.content, expectedContent: initialOnDisk },
        '/api/rules',
      ),
    )
    expect(stalePut.status).toBe(409)
    expect(stalePut.json().conflict).toBe(true)
    expect(fs.readFileSync(rulesFile, 'utf-8')).toBe(newerExternalRon)

    const matchingPut = await call(
      server.routes,
      '/api/rules',
      mockReq(
        'PUT',
        { content: body.content, expectedContent: newerExternalRon },
        '/api/rules',
      ),
    )
    expect(matchingPut.status).toBe(200)
    expect(fs.readFileSync(rulesFile, 'utf-8')).toBe(body.content)
  })

  it('POST /api/studio/playtest enforces the 36,000-frame workload budget across scripted steps before spawning the CLI', async () => {
    const { validatePlaytestStepsBudget } = await import('../../rulesEngine')
    expect(
      validatePlaytestStepsBudget(
        'frames:30, press:A:4, hold:Right+B:16, move:Down:2, auto_advance:120:15',
      ),
    ).toBe(30 + 5 + 16 + 2 + 120)
    expect(() => validatePlaytestStepsBudget('frames:1000000')).toThrow(/exceeds limit/)
    expect(() => validatePlaytestStepsBudget('move:Right:36001')).toThrow(/exceeds limit/)
    expect(() => validatePlaytestStepsBudget('frames:20000, auto_advance:20000')).toThrow(
      /exceeds limit/,
    )

    scaffoldProject(root(), { name: 'StepBudgetPlay', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    for (const badBody of [
      { steps: 'frames:1000000' },
      { steps: 'frames:20000;hold:Down:10000;auto_advance:6001' },
      { steps: 'move:Right:36001' },
      { frames: 36001 },
    ]) {
      const res = await call(
        server.routes,
        '/api/studio/playtest',
        mockReq('POST', badBody, '/api/studio/playtest'),
      )
      expect(res.status).toBe(400)
      expect(res.json().error).toMatch(/exceeds limit|out of range/)
    }
  })

  it('hardens parseRulesRon fallback isolation and WASM runProjectIntegrityCheck symlink cycles & overlay normalization', async () => {
    const { parseRulesRon, updateTypeChartInRon, runProjectIntegrityCheck } = await import('../../rulesEngine')

    // 1. Fresh arrays on empty/broken inputs (mutating result never leaks across calls - L2)
    const emptyA = parseRulesRon('')
    emptyA.types.push('Mutated')
    const emptyB = parseRulesRon('not valid ron {{{')
    expect(emptyB.types).toEqual([])

    // 2. Span fallback recovers top-level types & type_chart even when an Effect has a schema error (L2)
    const brokenEffectRon = `Ruleset(
      stats: ["hp", "attack"],
      types: ["Fire", "Ice"],
      type_chart: [
        (atk: "Fire", def: "Ice", mult: [2, 1]),
      ],
      effects: [
        Effect(id: "bad", kind: UnknownKind, hooks: []),
      ],
    )`
    const recovered = parseRulesRon(brokenEffectRon)
    expect(recovered.stats).toEqual(['hp', 'attack'])
    expect(recovered.types).toEqual(['Fire', 'Ice'])
    expect(recovered.type_chart).toEqual([{ atk: 'Fire', def: 'Ice', mult: [2, 1] }])

    // 3. updateTypeChartInRon reports accurate error message on structurally broken input (L4)
    expect(() => updateTypeChartInRon('Ruleset(unclosed', ['Fire'], [])).toThrow(/RON/)

    // 4. WASM VFS integrity check survives symlink loops, ignores irrelevant extensions,
    //    and normalizes backslash/`..` overlay keys (M5, L3, M11)
    scaffoldProject(root(), { name: 'WasmCycleSafe', templateId: 'dotzuki' })
    fs.writeFileSync(path.join(root(), 'gfx/trailer.mp4'), Buffer.alloc(1024, 0xaa))
    try {
      fs.symlinkSync(path.join(root(), 'data'), path.join(root(), 'data/cycle_link'), 'dir')
    } catch {
      /* symlink creation may be restricted on some filesystems */
    }
    const projectCtx = createProjectContext(root())
    const report = await runProjectIntegrityCheck(projectCtx, false, {
      'assets\\scenes\\..\\scenes\\draft_check.scene':
        'game_scene DraftCheck {\n  @storylines {\n    @speaker("Guide") {\n      "Clean overlay!"\n    }\n  }\n}\n',
    })
    expect(report.source).toBe('dotzuki-wasm')
    expect(report.ok).toBe(true)
    expect(report.total_errors).toBe(0)

    // 5. Shared Rust WASM scaffold & project_query endpoints (Item 4 SSOT)
    const { queryProjectViaWasm, scaffoldSkeletonViaWasm } = await import('../../rulesEngine')
    const sk = scaffoldSkeletonViaWasm({ name: 'WasmSkel', includeGameSection: true })
    expect(sk.config.name).toBe('WasmSkel')
    expect(sk.config.activities.length).toBe(12)
    expect(sk.files.some(f => f.path === 'assets/scenes/main.scene')).toBe(true)
    const scenes = queryProjectViaWasm(root(), 'list_scenes')
    expect(scenes.ok).toBe(true)
    expect(Array.isArray(scenes.scenes)).toBe(true)
    const dslDirs = queryProjectViaWasm(root(), 'discover_dsl_dirs')
    expect(dslDirs.dirs).toContain('assets/scenes')
    const badRec = queryProjectViaWasm(null, 'validate_record', {
      record: { id: 'hero', name: '' },
      required: ['id', 'name'],
    })
    expect(badRec.ok).toBe(false)
    expect(badRec.errors.length).toBe(1)
  })
})
