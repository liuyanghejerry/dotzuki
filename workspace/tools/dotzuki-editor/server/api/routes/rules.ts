// @ts-nocheck -- dev-server middleware; matches sibling route handlers
import fs from 'fs'
import path from 'path'
import { sendJson, sendError, readBody } from '../http'
import { getProjectRoot, loadConfig } from '../projectConfig'
import { createProjectContext } from '../../context/projectContext'
import {
  DEFAULT_RULES_RON_TEMPLATE,
  parseRulesRon,
  preserveJson64BitSeeds,
  runBattleSimulation,
  runHeadlessPlaytestBridge,
  runProjectIntegrityCheck,
  updateTypeChartInRon,
  validateRulesRonWithRuntime,
} from '../../rulesEngine'

function inside(dir: string, file: string): boolean {
  const rel = path.relative(dir, file)
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel)
}

// Resolve through existing ancestors as PUT may create parent directories.
// Reject dangling symlinks so writes cannot follow a broken link outside root.
function physicalPath(file: string): string {
  if (fs.lstatSync(file, { throwIfNoEntry: false })?.isSymbolicLink()) {
    if (!fs.existsSync(file)) {
      throw Object.assign(new Error('Broken symbolic link'), { status: 403 })
    }
    return fs.realpathSync(file)
  }
  if (fs.existsSync(file)) return fs.realpathSync(file)
  return path.join(physicalPath(path.dirname(file)), path.basename(file))
}

function resolveRulesFile(): { rel: string; abs: string; physRoot: string } {
  const root = getProjectRoot()
  const cfg = loadConfig() as any
  const rel = String(cfg.battle?.rules ?? 'data/rules.ron').replace(/^\.\//, '')
  const abs = path.resolve(root, rel)
  if (abs === root || !inside(root, abs)) {
    throw Object.assign(new Error('battle.rules escapes project root'), { status: 403 })
  }
  const physRoot = physicalPath(root)
  const physAbs = physicalPath(abs)
  if (physAbs === physRoot || !inside(physRoot, physAbs)) {
    throw Object.assign(new Error('battle.rules escapes project root'), { status: 403 })
  }
  return { rel, abs: physAbs, physRoot }
}

export function registerRules(server: any) {
  // POST /api/rules/validate — validate a draft `rules.ron` buffer without saving
  server.middlewares.use('/api/rules/validate', async (req, res) => {
    if (req.method !== 'POST') { res.writeHead(405); res.end('Method Not Allowed'); return }
    try {
      const { content } = JSON.parse((await readBody(req)) || '{}')
      const text = String(content ?? '')
      const diagnostics = validateRulesRonWithRuntime(text)
      const parsed = parseRulesRon(text)
      sendJson(res, { ok: diagnostics.length === 0, diagnostics, parsed })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // POST /api/rules/update-chart — rewrite types + type_chart in a RON buffer
  server.middlewares.use('/api/rules/update-chart', async (req, res) => {
    if (req.method !== 'POST') { res.writeHead(405); res.end('Method Not Allowed'); return }
    try {
      const { content, types, type_chart } = JSON.parse((await readBody(req)) || '{}')
      if (!Array.isArray(types) || !Array.isArray(type_chart)) {
        return sendError(res, 'types and type_chart arrays are required', 400)
      }
      let next: string
      try {
        next = updateTypeChartInRon(String(content ?? ''), types, type_chart)
      } catch (err) {
        return sendError(res, (err as Error).message, 400)
      }
      const diagnostics = validateRulesRonWithRuntime(next)
      const parsed = parseRulesRon(next)
      sendJson(res, { ok: diagnostics.length === 0, content: next, parsed, diagnostics })
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // GET / PUT /api/rules — read or write the project's `rules.ron`
  server.middlewares.use('/api/rules', async (req, res) => {
    try {
      const { rel, abs, physRoot } = resolveRulesFile()
      if (req.method === 'GET') {
        const exists = fs.existsSync(abs) && fs.statSync(abs).isFile()
        const content = exists ? fs.readFileSync(abs, 'utf-8') : DEFAULT_RULES_RON_TEMPLATE
        const diagnostics = exists ? validateRulesRonWithRuntime(content) : []
        const parsed = parseRulesRon(content)
        return sendJson(res, { exists, path: rel, content, parsed, diagnostics })
      }
      if (req.method === 'PUT') {
        const raw = await readBody(req)
        let content = raw
        let hasExpected = false
        let expectedContent: string | null = null
        try {
          const j = JSON.parse(raw)
          if (j && typeof j === 'object') {
            if (typeof j.content === 'string') content = j.content
            if (
              'expectedContent' in j &&
              (typeof j.expectedContent === 'string' || j.expectedContent === null)
            ) {
              hasExpected = true
              expectedContent = j.expectedContent
            }
          }
        } catch { /* raw text body */ }
        const diagnostics = validateRulesRonWithRuntime(content)
        if (diagnostics.length > 0) {
          res.writeHead(400, { 'Content-Type': 'application/json' })
          res.end(JSON.stringify({ ok: false, error: diagnostics[0], diagnostics }))
          return
        }
        fs.mkdirSync(path.dirname(abs), { recursive: true })
        const verifiedAbs = physicalPath(abs)
        if (verifiedAbs === physRoot || !inside(physRoot, verifiedAbs)) {
          throw Object.assign(new Error('battle.rules escapes project root'), { status: 403 })
        }
        if (hasExpected) {
          const currentDisk =
            fs.existsSync(verifiedAbs) && fs.statSync(verifiedAbs).isFile()
              ? fs.readFileSync(verifiedAbs, 'utf-8')
              : null
          if (currentDisk !== expectedContent) {
            res.writeHead(409, { 'Content-Type': 'application/json' })
            res.end(
              JSON.stringify({
                ok: false,
                conflict: true,
                error:
                  'rules.ron changed on disk since this draft was loaded. Click Reload to inspect the newer file before saving.',
              }),
            )
            return
          }
        }
        fs.writeFileSync(verifiedAbs, content, 'utf-8')
        const parsed = parseRulesRon(content)
        return sendJson(res, { ok: true, path: rel, parsed, diagnostics: [] })
      }
      res.writeHead(405)
      res.end('Method Not Allowed')
    } catch (e) {
      sendError(res, (e as Error).message, (e as any)?.status ?? 500)
    }
  })

  // POST /api/studio/check — run deep `dotzuki check` diagnostics
  server.middlewares.use('/api/studio/check', async (req, res) => {
    if (req.method !== 'POST') { res.writeHead(405); res.end('Method Not Allowed'); return }
    try {
      const body = JSON.parse((await readBody(req)) || '{}')
      const report = await runProjectIntegrityCheck(createProjectContext(getProjectRoot()), body.strict === true)
      sendJson(res, report)
    } catch (e) {
      sendError(res, (e as Error).message, 500)
    }
  })

  // POST /api/studio/simulate-battle — run Monte Carlo battle balance simulator
  server.middlewares.use('/api/studio/simulate-battle', async (req, res) => {
    if (req.method !== 'POST') { res.writeHead(405); res.end('Method Not Allowed'); return }
    try {
      const body = JSON.parse(preserveJson64BitSeeds((await readBody(req)) || '{}'))
      if (!body.encounter || typeof body.encounter !== 'string') {
        return sendError(res, 'encounter (string) is required', 400)
      }
      const report = await runBattleSimulation(createProjectContext(getProjectRoot()), body)
      sendJson(res, { ok: true, ...report })
    } catch (e) {
      sendError(res, (e as Error).message, 400)
    }
  })

  // POST /api/studio/playtest — run scripted headless playtest + capture screenshot
  server.middlewares.use('/api/studio/playtest', async (req, res) => {
    if (req.method !== 'POST') { res.writeHead(405); res.end('Method Not Allowed'); return }
    try {
      const body = JSON.parse(preserveJson64BitSeeds((await readBody(req)) || '{}'))
      const result = await runHeadlessPlaytestBridge(createProjectContext(getProjectRoot()), body)
      sendJson(res, { ok: true, ...result })
    } catch (e) {
      sendError(res, (e as Error).message, (e as any)?.status ?? 500)
    }
  })
}
