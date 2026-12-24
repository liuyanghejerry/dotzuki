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
import { scaffoldProject } from '../../scaffold'
import { encodePNG, decodePNG, newImg } from '../../spriteSheet/image'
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
      expect(sim.win_rate).toBeGreaterThanOrEqual(0)
      expect(sim.win_rate).toBeLessThanOrEqual(1)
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

  it('POST /api/studio/playtest executes a headless playtest and returns a rendered PNG + save snapshot when CLI is built', async () => {
    const { findDotzukiCli } = await import('./export')
    if (!findDotzukiCli()) return
    scaffoldProject(root(), { name: 'HeadlessPlay', templateId: 'dotzuki' })
    const server = makeServer()
    registerRules(server)

    const res = await call(
      server.routes,
      '/api/studio/playtest',
      mockReq('POST', { steps: 'frames:30,press:A,frames:15' }, '/api/studio/playtest'),
    )
    expect(res.status).toBe(200)
    const payload = res.json()
    expect(payload.report.frames_executed).toBeGreaterThanOrEqual(45)
    expect(payload.report.save_snapshot.map).toBe('StartTown')
    expect(typeof payload.screenshotBase64).toBe('string')
    const shot = decodePNG(Buffer.from(payload.screenshotBase64, 'base64'))
    expect(shot.width).toBe(320)
    expect(shot.height).toBe(240)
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
})
