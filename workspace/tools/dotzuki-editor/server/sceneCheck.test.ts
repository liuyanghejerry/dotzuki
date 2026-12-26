// checkScene tests — the draft verification loop. Covers the WASM compile layer
// (default: real pkg-node compile, pass/fail, lint layered on top), the lint-only
// fallback when the WASM pkg is unavailable, and the real-command path
// (a portable shell command that fails when the draft contains a FAILMARK),
// proving both pass/fail branches and that the project's files are never touched.
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import fs from 'fs'
import os from 'os'
import path from 'path'
import { fileURLToPath } from 'url'
import { createProjectContext } from './context/projectContext'
import { checkScene, _resetWasmCompilerForTests } from './sceneCheck'
import { runSceneCheck } from './api/routes/jobs'

/** True when the dotzuki-web WASM nodejs pkg (dotzuki_web.js) is present on disk. */
function isWasmPkgAvailable(): boolean {
  const editorRoot = path.resolve(fileURLToPath(import.meta.url), '..', '..')
  const wasmRoot = process.env.DOTZUKI_WASM_NODE_ROOT
    ? path.resolve(process.env.DOTZUKI_WASM_NODE_ROOT)
    : path.resolve(editorRoot, '../../crates/dotzuki-web/pkg-node')
  return fs.existsSync(path.join(wasmRoot, 'dotzuki_web.js'))
}

let ROOT = ''
function writeConfig(sceneBlock: Record<string, unknown>) {
  fs.writeFileSync(path.join(ROOT, '.dotzuki-editor.json'), JSON.stringify({
    name: 'F', dataRoot: '.', activities: [
      { id: 'story', type: 'story', config: { storiesDir: 'data/story', scenesDir: 'data/maps', scene: sceneBlock } },
    ],
  }), 'utf-8')
}

beforeAll(() => {
  ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-scenecheck-t-'))
  fs.mkdirSync(path.join(ROOT, 'data/maps/Town'), { recursive: true })
  fs.writeFileSync(path.join(ROOT, 'data/maps/Town/script.scene'), 'setFlag("EVENT_TOWN_DONE")\ngetFlag("EVENT_TOWN_DONE")\n', 'utf-8')
})
afterAll(() => { try { fs.rmSync(ROOT, { recursive: true, force: true }) } catch { /* ignore */ } })

// The WASM compiler singleton + DOTZUKI_WASM_NODE_ROOT are process-global; reset
// both after every test so a failure-mocking test can't leak into the next.
const SAVED_WASM_ROOT = process.env.DOTZUKI_WASM_NODE_ROOT
afterEach(() => {
  if (SAVED_WASM_ROOT === undefined) delete process.env.DOTZUKI_WASM_NODE_ROOT
  else process.env.DOTZUKI_WASM_NODE_ROOT = SAVED_WASM_ROOT
  _resetWasmCompilerForTests()
})

/** A scene that compiles cleanly; the body is parameterized. */
function validScene(body: string): string {
  return `game_scene Town {\n    @storyline("s") {\n        @trigger(map = "Town", npc = 1)\n${body}\n    }\n}\n`
}

// These 3 tests require the dotzuki-web WASM nodejs pkg (built by `pnpm build:wasm`);
// skip them when unavailable so CI doesn't fail on a fresh checkout.
const wasmOk = isWasmPkgAvailable()

describe('checkScene — WASM compile layer (default)', () => {
  it.runIf(wasmOk)('fails with source=compile on a syntax error, reporting the position', async () => {
    writeConfig({ ext: '.scene' })
    const p = createProjectContext(ROOT)
    const r = await checkScene(p, 'Town', 'this is not dsl %%\n')
    expect(r.source).toBe('compile')
    expect(r.ok).toBe(false)
    expect(r.output).toMatch(/compile FAIL at \d+:\d+/)
    expect(r.output).toContain('Unexpected character')
  })

  it.runIf(wasmOk)('passes a valid scene whose lint is clean', async () => {
    writeConfig({ ext: '.scene' })
    const p = createProjectContext(ROOT)
    // Reads EVENT_TOWN_DONE, which the project's Town scene sets → lint clean.
    const body = '        @if (getFlag("EVENT_TOWN_DONE")) {\n            @speaker("Narrator") {\n                "Done."\n            }\n        }'
    const r = await checkScene(p, 'Town', validScene(body))
    expect(r.source).toBe('compile')
    expect(r.ok).toBe(true)
    expect(r.output).toContain('compile PASS')
  })

  it.runIf(wasmOk)('compiles OK but fails on a lint warn, keeping the compile PASS note', async () => {
    writeConfig({ ext: '.scene' })
    const p = createProjectContext(ROOT)
    // EVENT_NEVER is read but never set anywhere → lint warn.
    const body = '        @if (getFlag("EVENT_NEVER")) {\n            @speaker("Narrator") {\n                "Hm."\n            }\n        }'
    const r = await checkScene(p, 'Town', validScene(body))
    expect(r.source).toBe('compile')
    expect(r.ok).toBe(false)
    expect(r.output).toContain('compile PASS')
    expect(r.output).toContain('EVENT_NEVER')
  })
})

describe('checkScene — lint fallback (WASM pkg unavailable)', () => {
  it('degrades to lint when the WASM pkg cannot be loaded, and labels it', async () => {
    process.env.DOTZUKI_WASM_NODE_ROOT = path.join(os.tmpdir(), 'jrpg-no-such-wasm-pkg')
    _resetWasmCompilerForTests()
    writeConfig({ ext: '.scene' })
    const p = createProjectContext(ROOT)
    // A flag read but never set → lint FAIL.
    const bad = await checkScene(p, 'Town', 'getFlag("EVENT_NEVER")\n')
    expect(bad.source).toBe('lint')
    expect(bad.ok).toBe(false)
    expect(bad.output).toMatch(/lint only/)
    // A clean buffer (reads a flag the project sets) → lint PASS.
    const good = await checkScene(p, 'Town', 'getFlag("EVENT_TOWN_DONE")\n')
    expect(good.ok).toBe(true)
  })
})

describe('checkScene — scene.checkCmd (project compiler, priority over WASM)', () => {
  it('runs a configured scene.checkCmd against the draft (real compile path)', async () => {
    // Point the WASM loader at a bogus root: if checkCmd did not take priority,
    // the check would degrade to lint and the assertions below would fail.
    process.env.DOTZUKI_WASM_NODE_ROOT = path.join(os.tmpdir(), 'jrpg-no-such-wasm-pkg')
    _resetWasmCompilerForTests()
    // Portable stand-in for a compiler: fail iff the draft contains FAILMARK.
    writeConfig({ ext: '.scene', checkCmd: "sh -c '! grep -q FAILMARK {file}'" })
    const p = createProjectContext(ROOT)

    const pass = await checkScene(p, 'Town', '@storyline("ok")\n')
    expect(pass.source).toBe('compile')
    expect(pass.ok).toBe(true)

    const fail = await checkScene(p, 'Town', '@storyline("bad")\nFAILMARK\n')
    expect(fail.source).toBe('compile')
    expect(fail.ok).toBe(false)
  })

  it('never writes the draft into the project', async () => {
    writeConfig({ ext: '.scene', checkCmd: "sh -c 'true'" })
    const p = createProjectContext(ROOT)
    const before = fs.readFileSync(path.join(ROOT, 'data/maps/Town/script.scene'), 'utf-8')
    await checkScene(p, 'Town', '@storyline("draft only")\n// should never hit disk\n')
    expect(fs.readFileSync(path.join(ROOT, 'data/maps/Town/script.scene'), 'utf-8')).toBe(before)
  })

  it('passes project scene sources and target path to compile_scene_in_project for @import resolution', async () => {
    const mockWasmDir = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-mock-wasm-import-'))
    try {
      fs.writeFileSync(
        path.join(mockWasmDir, 'dotzuki_web.js'),
        `module.exports = {
          compile_scene() {
            return JSON.stringify({ ok: false, error: 'legacy compile_scene called without imports', raw: '1:0: err', line: 1, col: 0 });
          },
          compile_scene_in_project(source, filePath, sourcesJson) {
            const map = JSON.parse(sourcesJson);
            if (filePath === 'data/maps/Town/script.scene' && map['data/maps/Town/common.scene'] && source.includes('@import "common.scene"')) {
              return JSON.stringify({ ok: true, js: '// compiled with import' });
            }
            return JSON.stringify({ ok: false, error: 'missing import context: ' + filePath, raw: '1:0: missing', line: 1, col: 0 });
          }
        };\n`,
        'utf-8',
      )
      fs.writeFileSync(
        path.join(ROOT, 'data/maps/Town/common.scene'),
        'game_scene Common {\n  @storyline("shared_inn") { setFlag("EVENT_TOWN_DONE") }\n}\n',
        'utf-8',
      )
      fs.mkdirSync(path.join(ROOT, 'scratch'), { recursive: true })
      fs.writeFileSync(
        path.join(ROOT, 'scratch/untracked.scene'),
        'game_scene Untracked {\n  @storyline("bad") { setFlag("EVENT_TOWN_DONE") }\n}\n',
        'utf-8',
      )
      process.env.DOTZUKI_WASM_NODE_ROOT = mockWasmDir
      _resetWasmCompilerForTests()
      writeConfig({ ext: '.scene' })
      const p = createProjectContext(ROOT)
      const draft = '@import "common.scene"\n\ngame_scene Town {\n  @storyline("s") {\n    shared_inn()\n  }\n}\n'
      const res = await checkScene(p, 'Town', draft)
      expect(res.source).toBe('compile')
      expect(res.ok).toBe(true)
      expect(res.output).toContain('compile PASS')
    } finally {
      fs.rmSync(mockWasmDir, { recursive: true, force: true })
    }
  })

  it('excludes .scene files outside configured project DSL directories from WASM import sources', async () => {
    const mockWasmDir = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-mock-wasm-roots-'))
    try {
      fs.writeFileSync(
        path.join(mockWasmDir, 'dotzuki_web.js'),
        `module.exports = {
          compile_scene() {
            return JSON.stringify({ ok: false, error: 'unexpected compile_scene', raw: '1:0: err', line: 1, col: 0 });
          },
          compile_scene_in_project(_source, _filePath, sourcesJson) {
            const map = JSON.parse(sourcesJson);
            if (map['scratch/untracked.scene']) {
              return JSON.stringify({ ok: false, error: 'leaked unconfigured scratch/untracked.scene', raw: '1:0: leak', line: 1, col: 0 });
            }
            if (map['data/maps/Town/common.scene']) {
              return JSON.stringify({ ok: true, js: '// ok' });
            }
            return JSON.stringify({ ok: false, error: 'missing configured data/maps/Town/common.scene', raw: '1:0: miss', line: 1, col: 0 });
          }
        };\n`,
        'utf-8',
      )
      fs.mkdirSync(path.join(ROOT, 'data/maps/Town'), { recursive: true })
      fs.writeFileSync(
        path.join(ROOT, 'data/maps/Town/common.scene'),
        'game_scene Common {\n  @storyline("shared_inn") { setFlag("EVENT_TOWN_DONE") }\n}\n',
        'utf-8',
      )
      fs.mkdirSync(path.join(ROOT, 'scratch'), { recursive: true })
      fs.writeFileSync(
        path.join(ROOT, 'scratch/untracked.scene'),
        'game_scene Untracked {}\n',
        'utf-8',
      )
      process.env.DOTZUKI_WASM_NODE_ROOT = mockWasmDir
      _resetWasmCompilerForTests()
      writeConfig({ ext: '.scene' })
      const p = createProjectContext(ROOT)
      const res = await checkScene(p, 'Town', 'game_scene Town {\n  @storyline("s") { setFlag("EVENT_TOWN_DONE") }\n}\n')
      expect(res.source).toBe('compile')
      expect(res.ok).toBe(true)
    } finally {
      fs.rmSync(mockWasmDir, { recursive: true, force: true })
    }
  })

  it('prefers configured story scene path over colliding assets/scenes suffix while keeping unambiguous suffix fallback', async () => {
    const mockWasmDir = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-mock-wasm-collision-'))
    const shadowDir = path.join(ROOT, 'assets/scenes/Town')
    const helperPath = path.join(ROOT, 'assets/scenes/shared/helper.scene')
    try {
      const seenPaths: string[] = []
      ;(globalThis as Record<string, unknown>).__seenScenePaths = seenPaths
      fs.writeFileSync(
        path.join(mockWasmDir, 'dotzuki_web.js'),
        `module.exports = {
          compile_scene() {
            return JSON.stringify({ ok: false, error: 'unexpected compile_scene', raw: '1:0: err', line: 1, col: 0 });
          },
          compile_scene_in_project(_source, filePath, _sourcesJson) {
            if (Array.isArray(globalThis.__seenScenePaths)) globalThis.__seenScenePaths.push(filePath);
            return JSON.stringify({ ok: true, js: '// ok ' + filePath });
          }
        };\n`,
        'utf-8',
      )
      fs.mkdirSync(shadowDir, { recursive: true })
      fs.writeFileSync(
        path.join(shadowDir, 'script.scene'),
        'game_scene ShadowTown {\n  @storyline("shadow") { setFlag("EVENT_TOWN_DONE") }\n}\n',
        'utf-8',
      )
      fs.mkdirSync(path.dirname(helperPath), { recursive: true })
      fs.writeFileSync(
        helperPath,
        'game_scene Helper {\n  @storyline("assist") { setFlag("EVENT_TOWN_DONE") }\n}\n',
        'utf-8',
      )

      process.env.DOTZUKI_WASM_NODE_ROOT = mockWasmDir
      _resetWasmCompilerForTests()
      writeConfig({ ext: '.scene' })
      const p = createProjectContext(ROOT)
      const draft = 'game_scene Town {\n  @storyline("s") { setFlag("EVENT_TOWN_DONE") }\n}\n'

      const r1 = await checkScene(p, 'Town/script.scene', draft)
      expect(r1.ok).toBe(true)
      const r2 = await checkScene(p, '0:Town/script.scene', draft)
      expect(r2.ok).toBe(true)
      const r3 = await checkScene(p, 'Town', draft)
      expect(r3.ok).toBe(true)
      const r4 = await checkScene(p, 'assets/scenes/Town/script.scene', draft)
      expect(r4.ok).toBe(true)
      const r5 = await checkScene(p, 'helper.scene', draft)
      expect(r5.ok).toBe(true)

      expect(seenPaths).toEqual([
        'data/maps/Town/script.scene',
        'data/maps/Town/script.scene',
        'data/maps/Town/script.scene',
        'assets/scenes/Town/script.scene',
        'assets/scenes/shared/helper.scene',
      ])
    } finally {
      delete (globalThis as Record<string, unknown>).__seenScenePaths
      fs.rmSync(path.join(ROOT, 'assets'), { recursive: true, force: true })
      fs.rmSync(mockWasmDir, { recursive: true, force: true })
    }
  })

  it('handles in-project directory symlink cycles and reuses one source snapshot across batch runSceneCheck', async () => {
    const batchRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-scenecheck-batch-'))
    const mockWasmDir = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-mock-wasm-batch-'))
    try {
      fs.writeFileSync(
        path.join(batchRoot, '.dotzuki-editor.json'),
        JSON.stringify({
          name: 'BatchCheckGame',
          dataRoot: '.',
          activities: [
            { id: 'story', type: 'story', config: { storiesDir: 'data/story', scenesDir: 'data/maps', scene: { ext: '.scene' } } },
          ],
        }),
        'utf-8',
      )

      // Create 8 valid map scenes + an in-project directory symlink cycle `data/maps/Sub/again -> data/maps/Sub`
      // and `assets/scenes/sub/again -> assets/scenes/sub`.
      for (let i = 1; i <= 8; i++) {
        const dir = path.join(batchRoot, `data/maps/Map${i}`)
        fs.mkdirSync(dir, { recursive: true })
        fs.writeFileSync(
          path.join(dir, 'script.scene'),
          `game_scene Map${i} {\n  @storyline("s") {\n    setFlag("EVENT_BATCH_OK")\n    getFlag("EVENT_BATCH_OK")\n  }\n}\n`,
          'utf-8',
        )
      }
      const subMapDir = path.join(batchRoot, 'data/maps/Sub')
      fs.mkdirSync(subMapDir, { recursive: true })
      fs.writeFileSync(
        path.join(subMapDir, 'script.scene'),
        'game_scene Sub {\n  @storyline("s") {\n    setFlag("EVENT_BATCH_OK")\n    getFlag("EVENT_BATCH_OK")\n  }\n}\n',
        'utf-8',
      )
      fs.symlinkSync(subMapDir, path.join(subMapDir, 'again'), 'dir')

      const assetsSubDir = path.join(batchRoot, 'assets/scenes/sub')
      fs.mkdirSync(assetsSubDir, { recursive: true })
      fs.writeFileSync(
        path.join(assetsSubDir, 'extra.scene'),
        'game_scene Extra {\n  @storyline("s") { setFlag("EVENT_BATCH_OK") }\n}\n',
        'utf-8',
      )
      fs.symlinkSync(assetsSubDir, path.join(assetsSubDir, 'again'), 'dir')

      const seenPayloads: string[] = []
      ;(globalThis as Record<string, unknown>).__batchPayloads = seenPayloads
      fs.writeFileSync(
        path.join(mockWasmDir, 'dotzuki_web.js'),
        `module.exports = {
          compile_scene() {
            return JSON.stringify({ ok: false, error: 'unexpected compile_scene', raw: '1:0: err', line: 1, col: 0 });
          },
          compile_scene_in_project(_source, _filePath, sourcesJson) {
            if (Array.isArray(globalThis.__batchPayloads)) globalThis.__batchPayloads.push(sourcesJson);
            return JSON.stringify({ ok: true, js: '// ok' });
          }
        };\n`,
        'utf-8',
      )

      process.env.DOTZUKI_WASM_NODE_ROOT = mockWasmDir
      _resetWasmCompilerForTests()
      const proj = createProjectContext(batchRoot)

      // 1. Single-scene `checkScene` terminates cleanly despite directory symlink cycles.
      const single = await checkScene(proj, 'Sub', 'game_scene Sub {\n  @storyline("s") { getFlag("EVENT_BATCH_OK") }\n}\n')
      expect(single.ok).toBe(true)

      // 2. Batch `runSceneCheck` over all 9 map scenes terminates cleanly and reads each `.scene`
      //    at most 3 times total (1 for listScenes metadata + 1 for batch sources + 1 for flag scan),
      //    NEVER O(N²) (which would exceed 9 * 10 = 90 scene reads!).
      seenPayloads.length = 0
      let sceneReads = 0
      const origRead = fs.readFileSync.bind(fs)
      const spy = vi.spyOn(fs, 'readFileSync').mockImplementation(((p: fs.PathOrFileDescriptor, ...rest: any[]) => {
        if (typeof p === 'string' && p.endsWith('.scene')) sceneReads++
        return (origRead as any)(p, ...rest)
      }) as any)
      try {
        const report = await runSceneCheck(proj)
        expect(report.total).toBe(9)
        expect(report.failed).toBe(0)
        expect(seenPayloads.length).toBe(9)
        // Every WASM invocation received the exact same pre-serialized snapshot string
        expect(new Set(seenPayloads).size).toBe(1)
        expect(sceneReads).toBeLessThanOrEqual(35)
      } finally {
        spy.mockRestore()
      }
    } finally {
      delete (globalThis as Record<string, unknown>).__batchPayloads
      fs.rmSync(batchRoot, { recursive: true, force: true })
      fs.rmSync(mockWasmDir, { recursive: true, force: true })
    }
  })
})
