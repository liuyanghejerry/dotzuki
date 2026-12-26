// ───────────────────────────────────────────────────────────────────────────
// Content-route tests (/api/scripts, /api/gui) — drive registerContent's
// handlers through the shared mock-connect scaffold (testUtils), with the
// project root pinned to a fresh temp dir per test (setProjectRootDir).
// The /wasm static route is not covered (serves a build artifact from the
// repo, independent of the project).
// ───────────────────────────────────────────────────────────────────────────
import { describe, expect, it } from 'vitest'
import fs from 'fs'
import path from 'path'
import { Readable } from 'stream'
import { registerContent } from './content'
import { makeServer, mockReq, call, useTempProject, writeProjectConfig } from '../testUtils'

const root = useTempProject('jrpg-content-')

/** Scripts live under dataRoot; gui layouts under the project root (guiRoot). */
function writeContentConfig(scriptConfig: Record<string, unknown> = { scriptsDir: 'scripts', extension: '.scene' }) {
  writeProjectConfig(root(), {
    activities: [
      { id: 'scripts', type: 'script', config: scriptConfig },
      { id: 'ui', type: 'ui', config: { guiRoot: 'ui_layouts' } },
    ],
  })
}

function scriptsDir() {
  return path.join(root(), 'data', 'scripts')
}

function writeScript(rel: string, text: string) {
  const abs = path.join(scriptsDir(), rel)
  fs.mkdirSync(path.dirname(abs), { recursive: true })
  fs.writeFileSync(abs, text)
}

function guiRoot() {
  return path.join(root(), 'ui_layouts')
}

function writeGui(rel: string, text: string) {
  const abs = path.join(guiRoot(), rel)
  fs.mkdirSync(path.dirname(abs), { recursive: true })
  fs.writeFileSync(abs, text)
}

/** A request with a raw text body (script/gui PUTs send file text, not JSON). */
function rawReq(method: string, text: string, url: string) {
  const req = new Readable({ read() {} }) as any
  req.method = method
  req.url = url
  req.headers = { host: 'localhost' }
  req.push(text)
  req.push(null)
  return req
}

/**
 * Drive a route whose PUT handler reads the body fire-and-forget
 * (`readBody(req).then(...)` without awaiting) — give the promise a tick to
 * settle before asserting on the response.
 */
async function callSettled(routes: Map<string, import('../testUtils').Handler>, route: string, req: any) {
  const res = await call(routes, route, req)
  await new Promise(r => setImmediate(r))
  return res
}

describe('GET /api/scripts', () => {
  it('answers 500 when no project is open', async () => {
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET'))
    expect(res.status).toBe(500)
    expect(res.json().error).toContain('.dotzuki-editor.json')
  })

  it('answers 500 when the project has no script activity', async () => {
    writeProjectConfig(root()) // activities: []
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET'))
    expect(res.status).toBe(500)
    expect(res.json().error).toContain('No script activity configured')
  })

  it('lists script files recursively, filtered by the configured extension', async () => {
    writeContentConfig()
    writeScript('main.scene', 'scene Main\n')
    writeScript('sub/inner.scene', 'scene Inner\n')
    writeScript('notes.txt', 'not a script')

    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/api/scripts'))
    expect(res.status).toBe(200)
    const entries = res.json()
    // Sorted per directory level: top-level files before recursing into sub/.
    expect(entries.map((e: any) => e.path)).toEqual(['main.scene', 'sub/inner.scene'])
    expect(entries[0]).toMatchObject({ name: 'main.scene', isDir: false })
    expect(entries[0].size).toBe(fs.statSync(path.join(scriptsDir(), 'main.scene')).size)
  })

  it('falls back to the .js extension when none is configured', async () => {
    writeContentConfig({ scriptsDir: 'scripts' })
    writeScript('main.js', 'console.log(1)\n')
    writeScript('main.scene', 'scene Main\n')

    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/api/scripts'))
    expect(res.json().map((e: any) => e.path)).toEqual(['main.js'])
  })

  it('reads a script file as plain text', async () => {
    writeContentConfig()
    writeScript('main.scene', 'scene Main\n  setFlag("X")\n')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/api/scripts/main.scene'))
    expect(res.status).toBe(200)
    expect(res.body).toBe('scene Main\n  setFlag("X")\n')
  })

  it('answers 404 for a missing script file', async () => {
    writeContentConfig()
    writeScript('main.scene', 'scene Main\n')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/api/scripts/nope.scene'))
    expect(res.status).toBe(404)
    expect(res.json().error).toBe('File not found')
  })

  it('answers 404 when the scriptsDir does not exist yet', async () => {
    writeContentConfig()
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/api/scripts'))
    expect(res.status).toBe(404)
    expect(res.json().error).toBe('File not found')
  })
})

describe('project script roots', () => {
  it('reads and writes equal filenames in the game, script and story directories independently', async () => {
    writeProjectConfig(root(), {
      game: { scenesDir: 'global scenes' },
      activities: [
        { id: 'scripts', type: 'script', config: { scriptsDir: 'scripts', extension: '.js' } },
        { id: 'events', type: 'script', config: { scriptsDir: 'events', extension: '.scene' } },
        { id: 'story', type: 'story', config: { scenesDir: 'events' } },
      ],
    })
    writeScript('legacy.js', 'old')
    const paths = ['global scenes/intro.scene', 'data/events/intro.scene']
    for (const file of paths) {
      const abs = path.join(root(), file)
      fs.mkdirSync(path.dirname(abs), { recursive: true })
      fs.writeFileSync(abs, file)
    }
    const server = makeServer()
    registerContent(server)
    const list = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/?scope=project'))
    expect(list.json().map((f: any) => f.path).sort()).toEqual(['data/scripts/legacy.js', ...paths].sort())
    for (const file of paths) {
      const url = '/?' + new URLSearchParams({ scope: 'project', file })
      const res = await call(server.routes, '/api/scripts', rawReq('PUT', 'edited ' + file, url))
      expect(res.status).toBe(200)
      expect((await call(server.routes, '/api/scripts', mockReq('GET', undefined, url))).body).toBe('edited ' + file)
    }
    expect(fs.readFileSync(path.join(root(), paths[0]), 'utf8')).toBe('edited ' + paths[0])
    const outside = await call(server.routes, '/api/scripts', rawReq('PUT', 'text', '/?scope=project&file=.dotzuki-editor.json'))
    expect(outside.status).toBe(403)
  })
})

describe('PUT /api/scripts', () => {
  it('writes the raw body verbatim, creating parent dirs, and round-trips via GET', async () => {
    writeContentConfig()
    const server = makeServer()
    registerContent(server)
    const text = 'scene Deep\n  warpTo("Town")\n'
    const put = await callSettled(server.routes, '/api/scripts', rawReq('PUT', text, '/api/scripts/new/thing.scene'))
    expect(put.status).toBe(200)
    expect(put.json()).toEqual({ ok: true })
    expect(fs.readFileSync(path.join(scriptsDir(), 'new', 'thing.scene'), 'utf-8')).toBe(text)

    const get = await call(server.routes, '/api/scripts', mockReq('GET', undefined, '/api/scripts/new/thing.scene'))
    expect(get.body).toBe(text)
  })
})

describe('GET /api/gui', () => {
  it('gracefully falls back to assets/ui (or title-screen guiRoot) when no ui activity is configured', async () => {
    writeProjectConfig(root(), {
      activities: [
        { id: 'title-screen', type: 'title-screen', config: { guiRoot: 'assets/ui', layoutFile: 'title.gui', width: 320, height: 240 } },
      ],
    })
    fs.mkdirSync(path.join(root(), 'assets/ui'), { recursive: true })
    fs.writeFileSync(path.join(root(), 'assets/ui/title.gui'), 'screen Title {}\n')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui'))
    expect(res.status).toBe(200)
    expect(res.json()).toEqual(['title.gui'])
  })

  it('uses title-screen guiRoot when ui activity omits guiRoot', async () => {
    writeProjectConfig(root(), {
      activities: [
        { id: 'ui', type: 'ui', config: {} },
        { id: 'title-screen', type: 'title-screen', config: { guiRoot: 'title_ui', layoutFile: 'title.gui', width: 320, height: 240 } },
      ],
    })
    fs.mkdirSync(path.join(root(), 'title_ui'), { recursive: true })
    fs.writeFileSync(path.join(root(), 'title_ui/title.gui'), 'screen Title {}\n')
    const server = makeServer()
    registerContent(server)
    const resTitle = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui'))
    expect(resTitle.status).toBe(200)
    expect(resTitle.json()).toEqual(['title.gui'])
  })

  it('defaults to assets/ui when neither ui nor title-screen activity is configured', async () => {
    writeProjectConfig(root(), { activities: [] })
    const server = makeServer()
    registerContent(server)
    const createFallback = await call(
      server.routes,
      '/api/gui-create',
      mockReq('POST', { name: 'fallback_hud.gui' }, '/api/gui-create'),
    )
    expect(createFallback.status).toBe(200)
    expect(fs.existsSync(path.join(root(), 'assets/ui/fallback_hud.gui'))).toBe(true)
  })

  it('lists .gui, .theme, and .style files at the guiRoot (non-recursive)', async () => {
    writeContentConfig()
    writeGui('hud.gui', 'gui hud\n')
    writeGui('menu.gui', 'gui menu\n')
    writeGui('default.theme', 'theme {}\n')
    writeGui('widgets.style', 'style card {}\n')
    writeGui('ignore.txt', 'x')
    writeGui('sub/nested.gui', 'gui nested\n')

    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui'))
    expect(res.status).toBe(200)
    expect(res.json().sort()).toEqual(['default.theme', 'hud.gui', 'menu.gui', 'widgets.style'])
  })

  it('returns [] when the guiRoot does not exist yet', async () => {
    writeContentConfig()
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui'))
    expect(res.status).toBe(200)
    expect(res.json()).toEqual([])
  })

  it('reads a .gui file as plain text', async () => {
    writeContentConfig()
    writeGui('hud.gui', 'gui hud\n  label "HP"\n')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui/hud.gui'))
    expect(res.status).toBe(200)
    expect(res.body).toBe('gui hud\n  label "HP"\n')
  })

  it('answers 404 for a missing .gui file', async () => {
    writeContentConfig()
    writeGui('hud.gui', 'gui hud\n')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui/nope.gui'))
    expect(res.status).toBe(404)
    expect(res.json().error).toBe('File not found')
  })

  it('refuses paths that escape the guiRoot with 403', async () => {
    writeContentConfig()
    // %2f survives URL parsing; decodeURIComponent then resolves ../ outside base.
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui/..%2fsecret.txt'))
    expect(res.status).toBe(403)
    expect(res.json().error).toBe('Access denied')
  })
})

describe('PUT /api/gui', () => {
  it('writes the raw body into the guiRoot, creating parent dirs', async () => {
    writeContentConfig()
    const server = makeServer()
    registerContent(server)
    const text = 'gui inventory\n  grid 4x4\n'
    const res = await callSettled(server.routes, '/api/gui', rawReq('PUT', text, '/api/gui/panels/inv.gui'))
    expect(res.status).toBe(200)
    expect(res.json()).toEqual({ ok: true })
    // guiRoot is relative to the PROJECT ROOT, not dataRoot.
    expect(fs.readFileSync(path.join(guiRoot(), 'panels', 'inv.gui'), 'utf-8')).toBe(text)
    expect(fs.existsSync(path.join(root(), 'data', 'ui_layouts'))).toBe(false)
  })
})


describe('route hardening', () => {
  it('GET /api/gui rejects a sibling dir sharing the guiRoot string prefix', async () => {
    writeContentConfig()
    // "ui_layouts_evil" sits next to "ui_layouts"; a bare startsWith(base)
    // check would let "..%2fui_layouts_evil/..." through as in-sandbox.
    fs.mkdirSync(path.join(root(), 'ui_layouts_evil'), { recursive: true })
    fs.writeFileSync(path.join(root(), 'ui_layouts_evil', 'secret.gui'), 'widget {}')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('GET', undefined, '/api/gui/..%2fui_layouts_evil/secret.gui'))
    expect(res.status).toBe(403)
  })

  it('PUT /api/gui to a sibling-prefix path is rejected too', async () => {
    writeContentConfig()
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', rawReq('PUT', 'widget {}', '/api/gui/..%2fui_layouts_evil/x.gui'))
    expect(res.status).toBe(403)
    expect(fs.existsSync(path.join(root(), 'ui_layouts_evil'))).toBe(false)
  })

  it('DELETE /api/scripts/* answers 405 (used to return without ending the response)', async () => {
    writeContentConfig()
    writeScript('intro.scene', 'game_scene Intro {}')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/scripts', mockReq('DELETE', undefined, '/api/scripts/intro.scene'))
    expect(res.status).toBe(405)
  })

  it('DELETE /api/gui/* answers 405', async () => {
    writeContentConfig()
    writeGui('hud.gui', 'widget {}')
    const server = makeServer()
    registerContent(server)
    const res = await call(server.routes, '/api/gui', mockReq('DELETE', undefined, '/api/gui/hud.gui'))
    expect(res.status).toBe(405)
  })

  it('POST /api/scripts-rename and /api/scripts-delete manage script files safely', async () => {
    writeContentConfig()
    writeScript('intro.scene', 'game_scene Intro:\n    pass\n')
    const server = makeServer()
    registerContent(server)

    const ren = await call(server.routes, '/api/scripts-rename', mockReq('POST', { from: 'intro.scene', to: 'prologue.scene' }, '/api/scripts-rename'))
    expect(ren.status).toBe(200)
    expect(fs.existsSync(path.join(scriptsDir(), 'prologue.scene'))).toBe(true)
    expect(fs.existsSync(path.join(scriptsDir(), 'intro.scene'))).toBe(false)

    // Path traversal rejected
    const bad = await call(server.routes, '/api/scripts-delete', mockReq('POST', { file: '../../.dotzuki-editor.json' }, '/api/scripts-delete'))
    expect(bad.status).toBe(403)

    const del = await call(server.routes, '/api/scripts-delete', mockReq('POST', { file: 'prologue.scene' }, '/api/scripts-delete'))
    expect(del.status).toBe(200)
    expect(fs.existsSync(path.join(scriptsDir(), 'prologue.scene'))).toBe(false)
  })

  it('POST /api/gui-rename and /api/gui-delete manage .gui/.theme/.style files safely', async () => {
    writeContentConfig()
    writeGui('base.theme', 'theme {}\n')
    const server = makeServer()
    registerContent(server)

    const ren = await call(server.routes, '/api/gui-rename', mockReq('POST', { from: 'base.theme', to: 'dark.theme' }, '/api/gui-rename'))
    expect(ren.status).toBe(200)
    expect(fs.existsSync(path.join(guiRoot(), 'dark.theme'))).toBe(true)

    const bad = await call(server.routes, '/api/gui-delete', mockReq('POST', { file: '../.dotzuki-editor.json' }, '/api/gui-delete'))
    expect(bad.status).toBe(403)

    const del = await call(server.routes, '/api/gui-delete', mockReq('POST', { file: 'dark.theme' }, '/api/gui-delete'))
    expect(del.status).toBe(200)
    expect(fs.existsSync(path.join(guiRoot(), 'dark.theme'))).toBe(false)

    // When guiRoot shares a directory with `.scene` files (such as vertical-slice's
    // `assets/scenes`), `/api/gui-delete` and `/api/gui-rename` MUST reject `.scene`
    // and subdirectory paths instead of deleting or moving non-GUI files!
    writeGui('main.scene', 'game_scene Main {}\n')
    writeGui('sub/nested.gui', 'screen Nested {}\n')
    const delScene = await call(server.routes, '/api/gui-delete', mockReq('POST', { file: 'main.scene' }, '/api/gui-delete'))
    expect(delScene.status).toBe(400)
    expect(fs.existsSync(path.join(guiRoot(), 'main.scene'))).toBe(true)

    const renFromScene = await call(server.routes, '/api/gui-rename', mockReq('POST', { from: 'main.scene', to: 'hijack.gui' }, '/api/gui-rename'))
    expect(renFromScene.status).toBe(400)
    expect(fs.existsSync(path.join(guiRoot(), 'main.scene'))).toBe(true)

    const delNested = await call(server.routes, '/api/gui-delete', mockReq('POST', { file: 'sub/nested.gui' }, '/api/gui-delete'))
    expect(delNested.status).toBe(400)
    expect(fs.existsSync(path.join(guiRoot(), 'sub/nested.gui'))).toBe(true)
  })

  it('POST /api/scripts-create and /api/gui-create resolve configured roots, emit valid DSL/JS starters, and refuse overwriting existing files (409)', async () => {
    writeProjectConfig(root(), {
      game: { scenesDir: 'assets/scenes' },
      activities: [
        { id: 'scripts', type: 'script', config: { scriptsDir: 'maps', extension: '.scene' } },
        { id: 'ui', type: 'ui', config: { guiRoot: 'assets/ui' } },
      ],
    })
    const server = makeServer()
    registerContent(server)

    // 1. Bare filename resolves into configured `data/maps/NewScene.scene` (not `data/` or `assets/`)
    const createdScene = await call(
      server.routes,
      '/api/scripts-create',
      mockReq('POST', { name: 'NewScene.scene' }, '/api/scripts-create'),
    )
    expect(createdScene.status).toBe(200)
    expect(createdScene.json().path).toBe('data/maps/NewScene.scene')
    const sceneText = fs.readFileSync(path.join(root(), 'data/maps/NewScene.scene'), 'utf-8')
    expect(sceneText).toContain('game_scene NewScene {')
    expect(sceneText).toContain('@storylines {')
    expect(sceneText).toContain('@speaker("Guide")')

    // 2. Re-creating the same scene fails with 409 Conflict and preserves existing contents!
    fs.writeFileSync(path.join(root(), 'data/maps/NewScene.scene'), '// user edited\n' + sceneText)
    const dupScene = await call(
      server.routes,
      '/api/scripts-create',
      mockReq('POST', { name: 'NewScene.scene' }, '/api/scripts-create'),
    )
    expect(dupScene.status).toBe(409)
    expect(fs.readFileSync(path.join(root(), 'data/maps/NewScene.scene'), 'utf-8')).toContain('// user edited')

    // 3. `/api/gui-create` creates new layout once with a distinct filename-derived screen identifier and returns 409 on existing destination
    const createdGui = await call(
      server.routes,
      '/api/gui-create',
      mockReq('POST', { name: 'hud.gui' }, '/api/gui-create'),
    )
    expect(createdGui.status).toBe(200)
    expect(fs.readFileSync(path.join(root(), 'assets/ui/hud.gui'), 'utf-8')).toContain('screen Hud {')
    const secondGui = await call(
      server.routes,
      '/api/gui-create',
      mockReq('POST', { name: 'shop_menu.gui' }, '/api/gui-create'),
    )
    expect(secondGui.status).toBe(200)
    expect(fs.readFileSync(path.join(root(), 'assets/ui/shop_menu.gui'), 'utf-8')).toContain('screen ShopMenu {')
    fs.writeFileSync(path.join(root(), 'assets/ui/hud.gui'), 'screen Custom {}\n')
    const dupGui = await call(
      server.routes,
      '/api/gui-create',
      mockReq('POST', { name: 'hud.gui' }, '/api/gui-create'),
    )
    expect(dupGui.status).toBe(409)
    expect(fs.readFileSync(path.join(root(), 'assets/ui/hud.gui'), 'utf-8')).toBe('screen Custom {}\n')

    // Nested subdirectory GUI names are rejected so every created/renamed file stays
    // discoverable by the non-recursive `GET /api/gui` listing.
    const nestedGui = await call(
      server.routes,
      '/api/gui-create',
      mockReq('POST', { name: 'menus/shop.gui' }, '/api/gui-create'),
    )
    expect(nestedGui.status).toBe(400)
    const nestedRename = await call(
      server.routes,
      '/api/gui-rename',
      mockReq('POST', { from: 'hud.gui', to: 'menus/hud.gui' }, '/api/gui-rename'),
    )
    expect(nestedRename.status).toBe(400)
  })

  it('POST /api/scripts-create emits valid ES module JavaScript starter for .js projects', async () => {
    writeProjectConfig(root(), {
      activities: [
        { id: 'scripts', type: 'script', config: { scriptsDir: 'scripts', extension: '.js' } },
      ],
    })
    const server = makeServer()
    registerContent(server)

    const createdJs = await call(
      server.routes,
      '/api/scripts-create',
      mockReq('POST', { name: 'quest' }, '/api/scripts-create'),
    )
    expect(createdJs.status).toBe(200)
    expect(createdJs.json().path).toBe('data/scripts/quest.js')
    expect(fs.readFileSync(path.join(root(), 'data/scripts/quest.js'), 'utf-8')).toContain('export async function storyline_main()')
  })
})
