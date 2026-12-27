// @ts-nocheck -- extracted from vite.config.ts; loose types preserved verbatim
import path from 'path'
import fs from 'fs'
import { fileURLToPath } from 'url'
import { sendJson, sendError, readBody, parseUrl } from '../http'
import { loadConfig, resolveDataPath, getProjectRoot } from '../projectConfig'
import { collectProjectThemes } from '../themeSources'

// The editor root (tools/dotzuki-editor/) — reconstructed from this module's URL since
// `__dirname` isn't defined in ESM. Vite shimmed `__dirname` for the inline config;
// the extracted /wasm handler resolves crates/dotzuki-web/pkg relative to it just as the
// original did (`<editor-root>/../../crates/dotzuki-web/pkg`).
// DOTZUKI_EDITOR_ROOT lets a host (e.g. the bundled Electron production server, where
// import.meta.url no longer lives at server/api/routes/) pin the editor root so the
// /wasm preview package still resolves. Unset (Vite dev) → original reconstruction.
const __dirname = process.env.DOTZUKI_EDITOR_ROOT
  ? path.resolve(process.env.DOTZUKI_EDITOR_ROOT)
  : path.resolve(fileURLToPath(import.meta.url), '..', '..', '..', '..')

interface ScriptRoot { dir: string; extension: string }

function scriptRoots(cfg: ReturnType<typeof loadConfig>): ScriptRoot[] {
  const roots: ScriptRoot[] = []
  for (const activity of cfg.activities) {
    const sc = activity.config
    if (activity.type === 'script') {
      roots.push({ dir: resolveDataPath(sc.scriptsDir ?? 'scripts'), extension: sc.extension ?? '.js' })
    } else if (activity.type === 'story') {
      roots.push({ dir: resolveDataPath(sc.scenesDir ?? 'maps'), extension: '.scene' })
    }
  }
  roots.push({ dir: path.resolve(getProjectRoot(), cfg.game?.scenesDir ?? 'assets/scenes'), extension: '.scene' })
  return roots
}

function inside(dir: string, file: string): boolean {
  const rel = path.relative(dir, file)
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel)
}

// Resolve through existing ancestors as PUT may create a directory. The
// configured root itself may be a symlink in a game author's workspace.
function physicalPath(file: string): string {
  if (fs.existsSync(file)) return fs.realpathSync(file)
  if (fs.lstatSync(file, { throwIfNoEntry: false })?.isSymbolicLink()) throw new Error('Broken symbolic link')
  return path.join(physicalPath(path.dirname(file)), path.basename(file))
}

function listScripts(dir: string, extension: string, relativeTo: string) {
  const entries: { name: string; isDir: false; size: number; path: string }[] = []
  function walk(folder: string) {
    for (const entry of fs.readdirSync(folder, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const full = path.join(folder, entry.name)
      if (entry.isDirectory()) walk(full)
      else if (entry.isFile() && entry.name.endsWith(extension)) {
        entries.push({ name: entry.name, isDir: false, size: fs.statSync(full).size,
          path: path.relative(relativeTo, full).split(path.sep).join('/') })
      }
    }
  }
  walk(dir)
  return entries
}

function sanitizeSceneIdentifier(filePath: string): string {
  const norm = filePath.replace(/\\/g, '/')
  const parts = norm.split('/').filter(Boolean)
  let rawStem = (parts[parts.length - 1] ?? 'NewScene').replace(/\.[^.]+$/, '')
  if (rawStem.toLowerCase() === 'script' && parts.length >= 2) {
    rawStem = parts[parts.length - 2]!
  }
  const cleaned = rawStem.replace(/[^A-Za-z0-9_]/g, '_')
  if (!cleaned) return 'NewScene'
  return /^[A-Za-z_]/.test(cleaned) ? cleaned : `Scene_${cleaned}`
}

export function buildDefaultScriptStarter(filePath: string, extension: string): string {
  if (extension.toLowerCase() === '.js' || /\.js$/i.test(filePath)) {
    return [
      'export async function storyline_main() {',
      '  await game.showText(game.t("Hello!", "你好！"));',
      '}',
      '',
    ].join('\n')
  }
  const ident = sanitizeSceneIdentifier(filePath)
  return [
    `game_scene ${ident} {`,
    '  @storylines {',
    '    @speaker("Guide") {',
    '      @t("Hello!", "你好！")',
    '    }',
    '  }',
    '}',
    '',
  ].join('\n')
}

export function registerContent(server: any) {
  function nextMiddleware(_req: IncomingMessage, res: ServerResponse) {
    res.writeHead(405); res.end('Method Not Allowed')
  }

  function resolveScriptPathAndRoot(
    cfg: ReturnType<typeof loadConfig>,
    relPath: string,
  ): { abs: string; root: ScriptRoot | undefined } {
    const base = getProjectRoot()
    const roots = scriptRoots(cfg)
    const directAbs = path.resolve(base, relPath)
    const directRoot = roots.find(r => inside(r.dir, directAbs) && relPath.endsWith(r.extension))
    if (directRoot) return { abs: directAbs, root: directRoot }

    const primary = cfg.activities.find(a => a.type === 'script')
    if (primary) {
      const pDir = resolveDataPath(primary.config.scriptsDir ?? 'scripts')
      const pExt = primary.config.extension ?? '.js'
      const pAbs = path.resolve(pDir, relPath)
      if (inside(pDir, pAbs) && relPath.endsWith(pExt)) {
        return { abs: pAbs, root: { dir: pDir, extension: pExt } }
      }
    }
    return { abs: directAbs, root: undefined }
  }

  // ── POST /api/scripts-create, /api/scripts-rename & /api/scripts-delete ──
  server.middlewares.use('/api/scripts-create', async (req, res) => {
    if (req.method !== 'POST') return nextMiddleware(req, res)
    try {
      const cfg = loadConfig()
      const base = getProjectRoot()
      const payload = JSON.parse(await readBody(req))
      let raw = String(payload.name ?? payload.file ?? payload.path ?? '').trim().replace(/^\/+/, '')
      if (!raw || path.isAbsolute(raw)) {
        return sendError(res, 'Valid relative script path or filename is required', 400)
      }

      const primary = cfg.activities.find(a => a.type === 'script')
      const defaultRoot: ScriptRoot = primary
        ? { dir: resolveDataPath(primary.config.scriptsDir ?? 'scripts'), extension: primary.config.extension ?? '.js' }
        : { dir: path.resolve(base, cfg.game?.scenesDir ?? 'assets/scenes'), extension: '.scene' }

      if (!/\.(scene|js)$/i.test(raw)) {
        raw += defaultRoot.extension
      }

      let dstAbs: string
      let dstRoot: ScriptRoot | undefined
      const direct = resolveScriptPathAndRoot(cfg, raw)
      if (direct.root) {
        dstAbs = direct.abs
        dstRoot = direct.root
      } else {
        // Bare or root-relative name (e.g. `NewScene.scene` or `SubMap/script.scene`):
        // resolve against the matching configured script/scene root by extension.
        const matchingRoot = raw.endsWith(defaultRoot.extension)
          ? defaultRoot
          : (scriptRoots(cfg).find(r => raw.endsWith(r.extension)) ?? defaultRoot)
        const candidateAbs = path.resolve(matchingRoot.dir, raw)
        if (inside(matchingRoot.dir, candidateAbs) && raw.endsWith(matchingRoot.extension)) {
          dstAbs = candidateAbs
          dstRoot = matchingRoot
        } else {
          dstAbs = direct.abs
          dstRoot = undefined
        }
      }

      if (!dstRoot || !inside(dstRoot.dir, dstAbs) || !inside(physicalPath(dstRoot.dir), physicalPath(dstAbs))) {
        return sendError(res, 'Access denied', 403)
      }

      const starter = typeof payload.body === 'string'
        ? payload.body
        : buildDefaultScriptStarter(dstAbs, dstRoot.extension)
      fs.mkdirSync(path.dirname(dstAbs), { recursive: true })
      try {
        fs.writeFileSync(dstAbs, starter, { encoding: 'utf-8', flag: 'wx' })
      } catch (err: any) {
        if (err && err.code === 'EEXIST') {
          return sendError(res, 'Target file already exists', 409)
        }
        throw err
      }
      const relOut = path.relative(base, dstAbs).split(path.sep).join('/')
      sendJson(res, { ok: true, path: relOut })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  server.middlewares.use('/api/scripts-rename', async (req, res) => {
    if (req.method !== 'POST') return nextMiddleware(req, res)
    try {
      const cfg = loadConfig()
      const base = getProjectRoot()
      const { from, to } = JSON.parse(await readBody(req))
      if (!from || !to || path.isAbsolute(from) || path.isAbsolute(to)) {
        return sendError(res, 'Valid relative from and to script paths are required', 400)
      }
      const { abs: srcAbs, root: srcRoot } = resolveScriptPathAndRoot(cfg, String(from))
      const { abs: dstAbs, root: dstRoot } = resolveScriptPathAndRoot(cfg, String(to))
      if (!srcRoot || !dstRoot || !inside(physicalPath(srcRoot.dir), physicalPath(srcAbs)) || !inside(physicalPath(dstRoot.dir), physicalPath(dstAbs))) {
        return sendError(res, 'Access denied', 403)
      }
      if (!fs.existsSync(srcAbs) || !fs.statSync(srcAbs).isFile()) return sendError(res, 'File not found', 404)
      if (fs.existsSync(dstAbs)) return sendError(res, 'Target file already exists', 409)
      fs.mkdirSync(path.dirname(dstAbs), { recursive: true })
      fs.renameSync(srcAbs, dstAbs)
      const relOut = path.relative(base, dstAbs).split(path.sep).join('/')
      sendJson(res, { ok: true, path: relOut, to: relOut })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  server.middlewares.use('/api/scripts-delete', async (req, res) => {
    if (req.method !== 'POST') return nextMiddleware(req, res)
    try {
      const cfg = loadConfig()
      const { file } = JSON.parse(await readBody(req))
      if (!file || path.isAbsolute(file)) return sendError(res, 'Invalid script path', 400)
      const { abs: resolved, root } = resolveScriptPathAndRoot(cfg, String(file))
      if (!root || !inside(physicalPath(root.dir), physicalPath(resolved))) {
        return sendError(res, 'Access denied', 403)
      }
      if (!fs.existsSync(resolved) || !fs.statSync(resolved).isFile()) return sendError(res, 'File not found', 404)
      fs.unlinkSync(resolved)
      sendJson(res, { ok: true })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // ── GET/PUT /api/scripts/* — script file read/write ──
  server.middlewares.use('/api/scripts', async (req, res) => {
    try {
      if (req.method !== 'GET' && req.method !== 'PUT') return nextMiddleware(req, res)
      const url = parseUrl(req)
      const base = getProjectRoot()
      const projectScope = url.searchParams.get('scope') === 'project'
      let resolved: string
      let root: ScriptRoot | undefined
      if (projectScope) {
        const cfg = loadConfig()
        const roots = scriptRoots(cfg)
        const file = url.searchParams.get('file')
        if (file === null && req.method === 'GET') {
          const files = new Map()
          const primary = cfg.activities.find(a => a.type === 'script')
          const primaryDir = primary && resolveDataPath(primary.config.scriptsDir ?? 'scripts')
          for (const { dir, extension } of roots) {
            if (!fs.statSync(dir, { throwIfNoEntry: false })?.isDirectory()) continue
            for (const entry of listScripts(dir, extension, base)) {
              if (files.has(entry.path)) continue
              const displayPath = dir === primaryDir
                ? path.relative(dir, path.resolve(base, entry.path)).split(path.sep).join('/')
                : entry.path
              files.set(entry.path, { ...entry, displayPath })
            }
          }
          return sendJson(res, [...files.values()])
        }
        if (!file || path.isAbsolute(file)) return sendError(res, 'Invalid script path', 400)
        resolved = path.resolve(base, file)
        root = roots.find(r => inside(r.dir, resolved) && file.endsWith(r.extension))
      } else {
        const activity = loadConfig().activities.find(a => a.type === 'script')
        if (!activity) return sendError(res, 'No script activity configured', 500)
        root = { dir: resolveDataPath(activity.config.scriptsDir ?? 'scripts'), extension: activity.config.extension ?? '.js' }
        const subpath = decodeURIComponent(url.pathname.replace(/^\/api\/scripts(?=\/|$)/, ''))
        resolved = path.resolve(root.dir, '.' + (subpath || '/'))
      }
      if (!root || !inside(root.dir, resolved) || !inside(physicalPath(root.dir), physicalPath(resolved))) {
        return sendError(res, 'Access denied', 403)
      }
      if (req.method === 'GET') {
        if (!fs.existsSync(resolved)) return sendError(res, 'File not found')
        if (fs.statSync(resolved).isDirectory()) return sendJson(res, listScripts(resolved, root.extension, root.dir))
        res.writeHead(200, { 'Content-Type': 'text/plain' })
        return res.end(fs.readFileSync(resolved, 'utf-8'))
      }
      const body = await readBody(req)
      fs.mkdirSync(path.dirname(resolved), { recursive: true })
      fs.writeFileSync(resolved, body, 'utf-8')
      sendJson(res, { ok: true })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  function resolveGuiBase(cfg: ReturnType<typeof loadConfig>): { base: string; exts: string[] } {
    const uiAct = cfg.activities.find(a => a.type === 'ui' && a.enabled !== false)
      ?? cfg.activities.find(a => a.type === 'ui')
    const titleAct = cfg.activities.find(a => a.type === 'title-screen' && a.enabled !== false)
      ?? cfg.activities.find(a => a.type === 'title-screen')
    const uiCfg = (uiAct?.config ?? {}) as { guiRoot?: string; extension?: string }
    const titleCfg = (titleAct?.config ?? {}) as { guiRoot?: string; extension?: string }
    const guiRoot =
      (typeof uiCfg.guiRoot === 'string' && uiCfg.guiRoot.length > 0 ? uiCfg.guiRoot : '') ||
      (typeof titleCfg.guiRoot === 'string' && titleCfg.guiRoot.length > 0 ? titleCfg.guiRoot : '') ||
      'assets/ui'
    const primaryExt = uiCfg.extension || titleCfg.extension || '.gui'
    const exts = [...new Set([primaryExt, '.gui', '.theme', '.style'])]
    return { base: path.resolve(getProjectRoot(), guiRoot), exts }
  }

  server.middlewares.use('/api/gui-create', async (req, res) => {
    if (req.method !== 'POST') return nextMiddleware(req, res)
    try {
      const { base, exts } = resolveGuiBase(loadConfig())
      const payload = JSON.parse(await readBody(req))
      let name = String(payload.name ?? payload.file ?? '').trim().replace(/^\/+/, '')
      if (!name || path.isAbsolute(name)) {
        return sendError(res, 'Valid relative UI filename is required', 400)
      }
      if (name.includes('/') || name.includes('\\')) {
        return sendError(res, 'GUI layout filenames must reside directly in guiRoot without subdirectories', 400)
      }
      if (!exts.some(e => name.endsWith(e))) {
        name += exts[0] ?? '.gui'
      }
      const dstAbs = path.resolve(base, name)
      if (dstAbs === base || !inside(base, dstAbs) || !inside(physicalPath(base), physicalPath(dstAbs))) {
        return sendError(res, 'Access denied', 403)
      }
      const stem = name.replace(/^.*[\\/]/, '').replace(/\.(gui|theme|style)$/i, '')
      const parts = stem.split(/[^A-Za-z0-9]+/).filter(Boolean)
      const rawScreenId = parts.length > 0
        ? parts.map(p => p.charAt(0).toUpperCase() + p.slice(1)).join('')
        : 'Main'
      const screenId = /^[0-9]/.test(rawScreenId) ? `Screen${rawScreenId}` : rawScreenId
      const starter = typeof payload.body === 'string'
        ? payload.body
        : name.endsWith('.theme')
          ? '@theme default {\n  bg_color = "#10141c"\n  ink = "#f8fafc"\n  cursor_color = "#38bdf8"\n}'
          : name.endsWith('.style')
            ? '@style card {\n  padding = 6\n}'
            : `screen ${screenId} {\n  text(@t("Hello", "你好")) {\n    rect = {tx: 1, ty: 1}\n  }\n}\n`
      fs.mkdirSync(path.dirname(dstAbs), { recursive: true })
      try {
        fs.writeFileSync(dstAbs, starter, { encoding: 'utf-8', flag: 'wx' })
      } catch (err: any) {
        if (err && err.code === 'EEXIST') {
          return sendError(res, 'Target file already exists', 409)
        }
        throw err
      }
      sendJson(res, { ok: true, name: path.relative(base, dstAbs).split(path.sep).join('/') })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  function validateExistingGuiTarget(
    rawName: unknown,
    base: string,
    exts: string[],
    label: string,
  ): { ok: true; abs: string } | { ok: false; status: number; error: string } {
    const str = String(rawName ?? '').trim()
    if (!str) {
      return { ok: false, status: 400, error: `${label} is required` }
    }
    if (path.isAbsolute(str)) {
      return { ok: false, status: 403, error: 'Access denied' }
    }
    const resolved = path.resolve(base, str)
    if (
      resolved === base ||
      !inside(base, resolved) ||
      !inside(physicalPath(base), physicalPath(resolved))
    ) {
      return { ok: false, status: 403, error: 'Access denied' }
    }
    const clean = str.replace(/^\/+/, '')
    if (clean.includes('/') || clean.includes('\\') || path.dirname(resolved) !== base) {
      return {
        ok: false,
        status: 400,
        error: 'GUI layout filenames must reside directly in guiRoot without subdirectories',
      }
    }
    if (!exts.some(e => clean.endsWith(e))) {
      return {
        ok: false,
        status: 400,
        error: `${label} must end with ${exts.join(', ')}`,
      }
    }
    return { ok: true, abs: resolved }
  }

  server.middlewares.use('/api/gui-rename', async (req, res) => {
    if (req.method !== 'POST') return nextMiddleware(req, res)
    try {
      const { base, exts } = resolveGuiBase(loadConfig())
      const { from, to } = JSON.parse(await readBody(req))
      if (!from || !to) return sendError(res, 'from and to are required', 400)
      const srcCheck = validateExistingGuiTarget(from, base, exts, 'Source filename')
      if (!srcCheck.ok) return sendError(res, srcCheck.error, srcCheck.status)
      const dstCheck = validateExistingGuiTarget(to, base, exts, 'Target filename')
      if (!dstCheck.ok) return sendError(res, dstCheck.error, dstCheck.status)
      const srcAbs = srcCheck.abs
      const dstAbs = dstCheck.abs
      if (!fs.existsSync(srcAbs) || !fs.statSync(srcAbs).isFile()) return sendError(res, 'File not found', 404)
      if (fs.existsSync(dstAbs)) return sendError(res, 'Target file already exists', 409)
      fs.mkdirSync(path.dirname(dstAbs), { recursive: true })
      fs.renameSync(srcAbs, dstAbs)
      sendJson(res, { ok: true, name: path.relative(base, dstAbs).split(path.sep).join('/') })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  server.middlewares.use('/api/gui-delete', async (req, res) => {
    if (req.method !== 'POST') return nextMiddleware(req, res)
    try {
      const { base, exts } = resolveGuiBase(loadConfig())
      const body = JSON.parse(await readBody(req))
      const targetName = body.file ?? body.name
      if (!targetName) return sendError(res, 'file or name is required', 400)
      const targetCheck = validateExistingGuiTarget(targetName, base, exts, 'GUI filename')
      if (!targetCheck.ok) return sendError(res, targetCheck.error, targetCheck.status)
      const resolved = targetCheck.abs
      if (!fs.existsSync(resolved) || !fs.statSync(resolved).isFile()) return sendError(res, 'File not found', 404)
      fs.unlinkSync(resolved)
      sendJson(res, { ok: true })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // ── GET /api/gui/themes — all @theme sources (including inline .scene blocks) ──
  server.middlewares.use('/api/gui/themes', (req, res) => {
    if (req.method !== 'GET') return nextMiddleware(req, res)
    try {
      const cfg = loadConfig()
      const { names, sources, byFile } = collectProjectThemes(getProjectRoot(), cfg)
      sendJson(res, { names, sources, byFile })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // ── GET (list / read) + PUT /api/gui/* — `.gui`, `.theme`, `.style` UI layouts ──
  // Resolved against the activity's `guiRoot` RELATIVE TO PROJECT_ROOT (game
  // UI layouts often live outside dataRoot, e.g. a crate's ui_layouts/).
  // Gracefully falls back to `title-screen` guiRoot or `assets/ui` when `ui`
  // activity config is absent so TitleActivity never hits a 500 error.
  server.middlewares.use('/api/gui', (req, res) => {
    try {
      const cfg = loadConfig()
      const { base, exts } = resolveGuiBase(cfg)
      const urlPath = decodeURIComponent(parseUrl(req).pathname.replace('/api/gui', ''))
      const resolved = path.resolve(base, '.' + (urlPath || '/'))
      // `startsWith(base)` alone would also pass sibling dirs that share the
      // base string prefix (e.g. "ui_layouts_evil") — require an exact match
      // or a path inside base.
      if (resolved !== base && !resolved.startsWith(base + path.sep)) {
        return sendError(res, 'Access denied', 403)
      }

      if (req.method === 'GET') {
        if (urlPath === '' || urlPath === '/') {
          if (!fs.existsSync(base)) return sendJson(res, [])
          const names = fs.readdirSync(base).filter(f => exts.some(ext => f.endsWith(ext)))
          return sendJson(res, names)
        }
        if (!fs.existsSync(resolved)) return sendError(res, 'File not found')
        res.writeHead(200, { 'Content-Type': 'text/plain' })
        res.end(fs.readFileSync(resolved, 'utf-8'))
      } else if (req.method === 'PUT') {
        readBody(req).then(body => {
          fs.mkdirSync(path.dirname(resolved), { recursive: true })
          fs.writeFileSync(resolved, body, 'utf-8')
          sendJson(res, { ok: true })
        }).catch(e => sendError(res, (e as Error).message, 500))
      } else {
        return nextMiddleware(req, res)
      }
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // ── GET /wasm/* — serve the dotzuki-web WASM preview package (built by
  //    `npm run build:wasm` into crates/dotzuki-web/pkg). Fixed to the repo,
  //    independent of PROJECT_ROOT. In a packaged Electron app the repo isn't
  //    present, so the app ships the pkg as an extraResource and points here
  //    via DOTZUKI_WASM_ROOT (see electron/main.cjs).
  //    Files not found in dotzuki-web/pkg fall back to the dotzuki-runner-web pkg
  //    (`pnpm build:wasm-runner` → crates/dotzuki-runner-web/pkg; packaged app:
  //    DOTZUKI_RUNNER_WASM_ROOT) so the playtest activity can load WasmRunner. ──
  server.middlewares.use('/wasm', (req, res, next) => {
    try {
      const wasmRoot = process.env.DOTZUKI_WASM_ROOT
        ? path.resolve(process.env.DOTZUKI_WASM_ROOT)
        : path.resolve(__dirname, '../../crates/dotzuki-web/pkg')
      const runnerRoot = process.env.DOTZUKI_RUNNER_WASM_ROOT
        ? path.resolve(process.env.DOTZUKI_RUNNER_WASM_ROOT)
        : path.resolve(__dirname, '../../crates/dotzuki-runner-web/pkg')
      const rel = decodeURIComponent(parseUrl(req).pathname.replace('/wasm', ''))
      for (const rootDir of [wasmRoot, runnerRoot]) {
        const resolved = path.join(rootDir, rel)
        if (!resolved.startsWith(rootDir) || !fs.existsSync(resolved) || !fs.statSync(resolved).isFile()) {
          continue
        }
        const ext = path.extname(resolved).toLowerCase()
        const mime = ext === '.wasm' ? 'application/wasm'
          : ext === '.js' ? 'application/javascript'
          : 'application/octet-stream'
        res.writeHead(200, { 'Content-Type': mime })
        fs.createReadStream(resolved).pipe(res)
        return
      }
      // 404 (not next()) when the asset is in neither pkg root: this middleware
      // runs in front of dev-server SPA fallbacks that would otherwise serve
      // index.html with 200 for /wasm/*.js, masking "wasm not built" as a
      // confusing dynamic-import failure (and defeating e2e not-built skips).
      res.writeHead(404, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify({ error: `not found: /wasm${rel} — run pnpm build:wasm / build:wasm-runner` }))
    } catch {
      res.writeHead(404); res.end()
    }
  })
}
