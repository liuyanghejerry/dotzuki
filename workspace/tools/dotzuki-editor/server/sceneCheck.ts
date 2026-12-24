// ───────────────────────────────────────────────────────────────────────────
// sceneCheck — verify a DRAFT `.scene` buffer WITHOUT committing it, so the chat
// agent can close the loop: draft → check → fix → re-check → propose only once
// it passes (instead of proposing DSL blind and letting the human discover the
// compile error on apply).
//
// Validation layers, in priority order:
//   1. `scene.checkCmd` (or legacy `scene.validateCmd`) — the draft is written
//      to a temp file and the project's own command runs against it, giving the
//      agent a REAL project compiler's output.
//   2. Built-in WASM compile (default) — the nodejs-target dotzuki-web pkg
//      (`crates/dotzuki-web/pkg-node`, built by `pnpm build:wasm`) runs the real
//      Game DSL compiler in-process. A compile pass is then layered with the
//      deterministic lint (dangling flags / hallucinated game.* APIs), since
//      the single-file compile does not check flag usage across the project or
//      game.* command names.
//   3. Lint only — when the WASM pkg is unavailable (not built / packaged
//      without it), we warn once and permanently degrade to the lint fallback,
//      clearly labeled so the agent (and the reader) know it is NOT a compile.
// ───────────────────────────────────────────────────────────────────────────
import fs from 'fs'
import os from 'os'
import path from 'path'
import { fileURLToPath } from 'url'
import type { ProjectContext } from './context/projectContext'
import { createRequire } from 'node:module'
import { lintScene, type LintFinding } from './sceneLint'

export interface SceneCheckResult {
  ok: boolean
  /** 'compile' when a real compiler ran (checkCmd or WASM); 'lint' for the fallback. */
  source: 'compile' | 'lint'
  /** Compiler output or lint report, model/human-readable. */
  output: string
}

const CAP = 9000

// The editor root (tools/dotzuki-editor/) — reconstructed from this module's URL
// (Vite dev), or pinned via DOTZUKI_EDITOR_ROOT by the bundled Electron production
// server where import.meta.url no longer lives at server/. Same convention as
// the /wasm route in api/routes/content.ts.
const EDITOR_ROOT = process.env.DOTZUKI_EDITOR_ROOT
  ? path.resolve(process.env.DOTZUKI_EDITOR_ROOT)
  : path.resolve(fileURLToPath(import.meta.url), '..', '..')

interface WasmSceneCompiler {
  compile_scene(source: string): string
  compile_scene_in_project?(source: string, filePath: string, projectScenesJson: string): string
}

interface WasmCompileFail {
  ok: false
  error: string
  raw: string
  line: number
  col: number
}

// Lazy singleton: undefined = not attempted, null = unavailable (warned once,
// permanently degraded to lint for the rest of the process).
let wasmCompiler: WasmSceneCompiler | null | undefined

function wasmNodeRoot(): string {
  return process.env.DOTZUKI_WASM_NODE_ROOT
    ? path.resolve(process.env.DOTZUKI_WASM_NODE_ROOT)
    : path.resolve(EDITOR_ROOT, '../../crates/dotzuki-web/pkg-node')
}

function loadWasmCompiler(): WasmSceneCompiler | null {
  if (wasmCompiler !== undefined) return wasmCompiler
  try {
    const entry = path.join(wasmNodeRoot(), 'dotzuki_web.js')
    // wasm-pack's nodejs target ships CommonJS next to its .wasm binary.
    // Load it through Node even when Vite has finished evaluating its config.
    wasmCompiler = createRequire(entry)(entry) as WasmSceneCompiler
  } catch (e) {
    console.warn(
      `[sceneCheck] dotzuki-web nodejs WASM pkg not loadable (${(e as Error).message}); ` +
        'falling back to lint-only scene checks. Build it with `pnpm build:wasm`.',
    )
    wasmCompiler = null
  }
  return wasmCompiler
}

/** Test hook: drop the cached WASM compiler so a test can re-point DOTZUKI_WASM_NODE_ROOT. */
export function _resetWasmCompilerForTests(): void {
  wasmCompiler = undefined
}

function inside(dir: string, file: string): boolean {
  const rel = path.relative(dir, file)
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel)
}

function configuredProjectDslDirs(project: ProjectContext, physRoot: string): string[] {
  let cfg: Record<string, any> | null = null
  try {
    cfg = project.config() as Record<string, any>
  } catch {
    cfg = null
  }
  if (!cfg) return [physRoot]

  const dataRoot = typeof cfg.dataRoot === 'string' ? cfg.dataRoot : 'data'
  const gameScenesDir = typeof cfg.game?.scenesDir === 'string' ? cfg.game.scenesDir : 'assets/scenes'
  const rawDirs: string[] = [path.resolve(project.root, gameScenesDir)]
  for (const act of Array.isArray(cfg.activities) ? cfg.activities : []) {
    const ac = act?.config ?? {}
    if (act?.type === 'script' && typeof ac.scriptsDir === 'string') {
      rawDirs.push(path.resolve(project.root, dataRoot, ac.scriptsDir))
    } else if (act?.type === 'story') {
      const scenesDir = typeof ac.scenesDir === 'string' ? ac.scenesDir : 'maps'
      rawDirs.push(path.resolve(project.root, dataRoot, scenesDir))
    } else if (act?.type === 'ui' && typeof ac.guiRoot === 'string') {
      rawDirs.push(path.resolve(project.root, ac.guiRoot))
    }
  }

  const out: string[] = []
  for (const dir of rawDirs) {
    if (!fs.existsSync(dir)) continue
    let realDir: string
    try {
      realDir = fs.realpathSync(dir)
    } catch {
      continue
    }
    if ((realDir === physRoot || inside(physRoot, realDir)) && !out.includes(realDir)) {
      out.push(realDir)
    }
  }
  return out
}

function collectProjectScenes(project: ProjectContext, sceneHint?: string): {
  filePath: string
  absPath: string
  sources: Record<string, string>
} {
  const physRoot = fs.existsSync(project.root) ? fs.realpathSync(project.root) : path.resolve(project.root)
  const sources: Record<string, string> = {}

  const walk = (dir: string, rootBound: string) => {
    if (!fs.existsSync(dir)) return
    let entries: fs.Dirent[]
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true })
    } catch {
      return
    }
    for (const entry of entries) {
      if (entry.name.startsWith('.') || entry.name === 'node_modules' || entry.name === 'target') continue
      const full = path.join(dir, entry.name)
      let real: string
      try {
        real = fs.realpathSync(full)
      } catch {
        continue
      }
      if (!inside(rootBound, real) || !inside(physRoot, real)) {
        continue
      }
      const relToRoot = path.relative(physRoot, real)
      if (!relToRoot || relToRoot === '..' || relToRoot.startsWith('..' + path.sep) || path.isAbsolute(relToRoot)) {
        continue
      }
      let st: fs.Stats
      try {
        st = fs.statSync(real)
      } catch {
        continue
      }
      if (st.isDirectory()) {
        walk(real, rootBound)
      } else if (st.isFile() && entry.name.endsWith('.scene')) {
        try {
          const posixRel = relToRoot.split(path.sep).join('/')
          if (!(posixRel in sources)) {
            sources[posixRel] = fs.readFileSync(real, 'utf-8')
          }
        } catch {
          /* ignore unreadable scene */
        }
      }
    }
  }
  for (const dslRoot of configuredProjectDslDirs(project, physRoot)) {
    walk(dslRoot, dslRoot)
  }

  // Resolve `sceneHint` (e.g. "0:Hometown/script.scene", "data/maps/Hometown/script.scene",
  // "Hometown/script.scene", or "Hometown") to a project-root-relative POSIX `.scene` path.
  // Priority:
  //   1. Exact project-root-relative match in `sources`
  //   2. Configured story/scene target (`project.resolveSceneRel`) when it exists
  //   3. Single unambiguous suffix match in `sources`
  //   4. Configured story/scene target (new unsaved draft) or `.scene` hint
  let rawHint = String(sceneHint ?? '').trim().replace(/\\/g, '/')
  rawHint = rawHint.replace(/^\d+:/, '').replace(/^\/+/, '').replace(/^\.\//, '')
  let filePath = 'editor/script.scene'
  if (rawHint) {
    const keys = Object.keys(sources).sort()
    const exactMatch = keys.find(
      k => k === rawHint || k === `${rawHint}.scene` || k === `${rawHint}/script.scene`,
    )
    if (exactMatch) {
      filePath = exactMatch
    } else {
      let configuredRel: string | null = null
      try {
        const resolvedDataRel = project.resolveSceneRel(rawHint).split(path.sep).join('/')
        const abs = project.resolveData(resolvedDataRel)
        const rel = path.relative(project.root, abs).split(path.sep).join('/')
        if (rel && rel !== '..' && !rel.startsWith('../') && !path.isAbsolute(rel)) {
          configuredRel = rel
        }
      } catch {
        configuredRel = null
      }

      if (
        configuredRel &&
        (configuredRel in sources || fs.existsSync(path.resolve(project.root, configuredRel)))
      ) {
        filePath = configuredRel
      } else {
        const suffixMatches = keys.filter(
          k =>
            k.endsWith(`/${rawHint}`) ||
            k.endsWith(`/${rawHint}.scene`) ||
            k.endsWith(`/${rawHint}/script.scene`),
        )
        if (suffixMatches.length === 1) {
          filePath = suffixMatches[0]!
        } else if (configuredRel) {
          filePath = configuredRel
        } else if (rawHint.endsWith('.scene')) {
          filePath = rawHint
        }
      }
    }
  }
  return {
    filePath,
    absPath: path.resolve(project.root, filePath),
    sources,
  }
}

/** Run the WASM compiler; null when the pkg is unavailable (lint-only mode). */
function compileSceneWasm(
  project: ProjectContext,
  content: string,
  sceneHint?: string,
): WasmCompileFail | null {
  const wasm = loadWasmCompiler()
  if (!wasm) return null
  try {
    let rawJson: string
    if (typeof wasm.compile_scene_in_project === 'function') {
      const ctx = collectProjectScenes(project, sceneHint)
      rawJson = wasm.compile_scene_in_project(content, ctx.filePath, JSON.stringify(ctx.sources))
    } else {
      rawJson = wasm.compile_scene(content)
    }
    const res = JSON.parse(rawJson)
    if (res?.ok === true) return null
    return res as WasmCompileFail
  } catch (e) {
    // A throw from the wasm boundary is a compiler crash, not a scene error —
    // report it as a failure at 1:1 rather than crashing the check.
    return { ok: false, error: `compiler threw: ${(e as Error).message}`, raw: String(e), line: 1, col: 1 }
  }
}

function lintReport(findings: LintFinding[]): string {
  return findings.length
    ? findings.map(f => `[${f.severity}] line ${f.line}: ${f.message}`).join('\n')
    : 'OK: no flag/API issues found.'
}

/**
 * Compile (when the WASM pkg is available) + lint a scene buffer, returning
 * flat diagnostics for aggregation (jobs run-scene-check). Compile errors map
 * to a single warn finding at the reported position; lint findings pass through.
 */
export async function checkSceneFindings(
  project: ProjectContext,
  content: string,
  scenePath?: string,
): Promise<LintFinding[]> {
  return (await sceneDiagnostics(project, content, scenePath)).findings
}

export async function sceneDiagnostics(
  project: ProjectContext,
  content: string,
  scenePath?: string,
): Promise<{
  source: 'compile' | 'lint'; findings: LintFinding[]
}> {
  const fail = compileSceneWasm(project, content, scenePath)
  if (fail) {
    // Located DSL errors use zero-based Unicode character columns. Present
    // a one-based position in the editor. Unlocated errors anchor at 1:1.
    const column = /^\d+:\d+:/.test(fail.raw) ? fail.col + 1 : 1
    return { source: 'compile', findings: [{
      line: fail.line || 1,
      col: column,
      severity: 'warn',
      message: `Compile error: ${fail.error}`,
    }] }
  }
  return { source: loadWasmCompiler() ? 'compile' : 'lint', findings: lintScene(project, content) }
}

/**
 * Run the project's scene check against a draft buffer: checkCmd → WASM compile
 * + lint → lint only. Never mutates project files — a checkCmd draft goes to a
 * temp file that is removed afterward.
 */
export async function checkScene(project: ProjectContext, sceneName: string, content: string): Promise<SceneCheckResult> {
  const sc = (project.storyConfig() ?? {}) as any
  const cmdTmpl: string | undefined = sc.scene?.checkCmd ?? sc.scene?.validateCmd
  if (cmdTmpl) {
    const ext: string = sc.scene?.ext ?? '.scene'
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'jrpg-scenecheck-'))
    const file = path.join(dir, `draft${ext}`)
    try {
      fs.writeFileSync(file, content, 'utf-8')
      const ctx = collectProjectScenes(project, sceneName)
      const cmd = String(cmdTmpl).replace(/\{file\}/g, file).replace(/\{scene\}/g, sceneName || 'draft')
      const { execSync } = await import('child_process')
      try {
        const out = execSync(cmd, {
          cwd: project.root,
          env: { ...process.env, DOTZUKI_SCENE_TARGET_PATH: ctx.absPath },
          encoding: 'utf-8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 180000,
        })
        return { ok: true, source: 'compile', output: (out || '').trim().slice(0, CAP) || 'OK: scene compiles.' }
      } catch (e: any) {
        const out = (String(e.stdout || '') + String(e.stderr || '') + (e.message ? '\n' + e.message : '')).trim()
        return { ok: false, source: 'compile', output: out.slice(0, CAP) || 'Scene failed to compile.' }
      }
    } finally {
      try { fs.rmSync(dir, { recursive: true, force: true }) } catch { /* ignore */ }
    }
  }

  // Default: real compile via the dotzuki-web WASM compiler, then layer the lint
  // on top (the single-file compile does not check cross-scene flag usage or
  // game.* command names — lint catches those).
  const fail = compileSceneWasm(project, content, sceneName)
  if (fail) {
    const report = `compile FAIL at ${fail.line}:${fail.col}: ${fail.error}${fail.raw && fail.raw !== fail.error ? `\n${fail.raw}` : ''}`
    return { ok: false, source: 'compile', output: report.slice(0, CAP) }
  }
  if (loadWasmCompiler()) {
    const findings = lintScene(project, content)
    const hasErr = findings.some(f => f.severity === 'warn')
    return {
      ok: !hasErr,
      source: 'compile',
      output: `compile PASS (dotzuki-web WASM compiler)\n${lintReport(findings)}`.slice(0, CAP),
    }
  }

  // Fallback: deterministic lint (WASM compiler unavailable).
  const findings = lintScene(project, content)
  const hasErr = findings.some(f => f.severity === 'warn')
  return {
    ok: !hasErr,
    source: 'lint',
    output: (lintReport(findings) + '\n(note: lint only — the WASM scene compiler is unavailable, so this is NOT a full compile.)').slice(0, CAP),
  }
}
