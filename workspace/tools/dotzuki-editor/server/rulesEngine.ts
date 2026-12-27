// ───────────────────────────────────────────────────────────────────────────
// rulesEngine.ts — Declarative Battle Rules (`rules.ron`) WASM bridge
// (powered by `dotzuki-rules` via `dotzuki-web/pkg-node`), shared Rust
// scaffolding & project query bridges, and CLI bridge (`dotzuki check` &
// `dotzuki simulate`).
// ───────────────────────────────────────────────────────────────────────────
import { spawn, spawnSync } from 'child_process'
import fs from 'fs'
import { createRequire } from 'node:module'
import os from 'os'
import path from 'path'
import { fileURLToPath } from 'url'
import { findDotzukiCli } from './api/routes/export'
import type { ProjectContext } from './context/projectContext'

export interface TypeChartEdge {
  atk: string
  def: string
  mult: [number, number]
}

export interface ParsedRuleEffect {
  id: string
  kind: string
  category?: string
  power?: number
  accuracy?: number
  type?: string
  hookEvents: string[]
}

export interface ParsedRuleset {
  stats: string[]
  types: string[]
  resources: string[]
  type_chart: TypeChartEdge[]
  effects: ParsedRuleEffect[]
  /** Number of entries inside `type_chart: [...]` that could not be parsed as `(atk, def, mult)`. */
  unparsed_type_chart_entries?: number
  /** Number of entries inside `types: [...]` that could not be decoded losslessly as RON strings. */
  unparsed_type_entries?: number
}

export const DEFAULT_RULES_RON_TEMPLATE = `// rules.ron — declarative battle rules in the dotzuki-rules vocabulary.
Ruleset(
    stats: ["hp", "attack", "defense", "speed"],
    types: ["Fire", "Ice", "Lightning", "Light", "Dark", "None"],
    resources: ["mp"],
    type_chart: [
        ( atk: "Fire",      def: "Ice",   mult: [2, 1] ),
        ( atk: "Ice",       def: "Fire",  mult: [1, 2] ),
        ( atk: "Light",     def: "Dark",  mult: [2, 1] ),
        ( atk: "Dark",      def: "Light", mult: [2, 1] ),
    ],
    effects: [],
)
`

// ── In-process `dotzuki-web` Node WASM bridge (Rust SSOT) ───────────────────

const EDITOR_ROOT = process.env.DOTZUKI_EDITOR_ROOT
  ? path.resolve(process.env.DOTZUKI_EDITOR_ROOT)
  : path.resolve(fileURLToPath(import.meta.url), '..', '..')

interface WasmRulesBridge {
  parse_rules_ron(source: string): string
  validate_rules_ron(source: string): string
  update_type_chart_ron?(existingRon: string, typesJson: string, edgesJson: string): string
  scaffold_skeleton_json?(optsJson: string): string
  query_project_json?(filesB64Json: string, op: string, argJson: string): string
  check_project_files?(filesB64Json: string, strict: boolean): string
}

interface WasmParseRulesResult {
  ok: boolean
  parsed: ParsedRuleset | null
  diagnostics: string[]
}

interface WasmValidateRulesResult {
  ok: boolean
  diagnostics: string[]
}

let wasmRulesBridge: WasmRulesBridge | null | undefined

function wasmNodeRoot(): string {
  return process.env.DOTZUKI_WASM_NODE_ROOT
    ? path.resolve(process.env.DOTZUKI_WASM_NODE_ROOT)
    : path.resolve(EDITOR_ROOT, '../../crates/dotzuki-web/pkg-node')
}

function loadWasmRulesBridge(): WasmRulesBridge | null {
  if (wasmRulesBridge !== undefined) return wasmRulesBridge
  try {
    const entry = path.join(wasmNodeRoot(), 'dotzuki_web.js')
    const mod = createRequire(entry)(entry) as Partial<WasmRulesBridge>
    if (typeof mod.parse_rules_ron === 'function' && typeof mod.validate_rules_ron === 'function') {
      wasmRulesBridge = mod as WasmRulesBridge
    } else {
      console.warn(
        '[rulesEngine] dotzuki-web nodejs WASM pkg is outdated (missing parse_rules_ron); ' +
          'rebuild it with `pnpm build:wasm`.',
      )
      wasmRulesBridge = null
    }
  } catch (e) {
    console.warn(
      `[rulesEngine] dotzuki-web nodejs WASM pkg not loadable (${(e as Error).message}); ` +
        'rebuild it with `pnpm build:wasm`.',
    )
    wasmRulesBridge = null
  }
  return wasmRulesBridge
}

/** Test hook: drop the cached WASM rules bridge so tests can re-point `DOTZUKI_WASM_NODE_ROOT`. */
export function _resetWasmRulesForTests(): void {
  wasmRulesBridge = undefined
}

function emptyParsedRuleset(extra?: Partial<ParsedRuleset>): ParsedRuleset {
  return {
    stats: [],
    types: [],
    resources: [],
    type_chart: [],
    effects: [],
    ...extra,
  }
}

/**
 * Parse a `rules.ron` document into structured metadata via the authoritative
 * Rust `dotzuki-rules` deserializer in `dotzuki-web/pkg-node`.
 */
export function parseRulesRon(src: string): ParsedRuleset {
  if (!src || !src.trim()) {
    return emptyParsedRuleset()
  }
  const wasm = loadWasmRulesBridge()
  if (!wasm) {
    throw new Error(
      'dotzuki-web WASM pkg is unavailable — run `pnpm build:wasm` to parse rules.ron.',
    )
  }
  const res = JSON.parse(wasm.parse_rules_ron(src)) as WasmParseRulesResult
  if (res.parsed) {
    return res.parsed
  }
  return emptyParsedRuleset({ unparsed_type_entries: 1 })
}

function validateRulesRonViaCli(src: string): string[] | null {
  const cli = findDotzukiCli()
  if (!cli) return null

  const tmpFile = path.join(
    os.tmpdir(),
    `dotzuki-rules-validate-${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2)}.ron`,
  )
  try {
    fs.writeFileSync(tmpFile, src, 'utf-8')
    const res = spawnSync(cli, ['check', '--rules-only', tmpFile, '--json'], {
      encoding: 'utf-8',
      timeout: 15_000,
    })
    if (res.error) return null
    const out = (res.stdout ?? '').trim()
    if (out) {
      try {
        const parsed = JSON.parse(out)
        if (parsed && parsed.ok === false && Array.isArray(parsed.diagnostics) && parsed.diagnostics.length > 0) {
          return parsed.diagnostics.map(String)
        }
        if (parsed && parsed.ok === true) {
          return []
        }
      } catch { /* fall through to exit code check */ }
    }
    if (res.status !== 0) {
      const msg = (res.stderr || res.stdout || 'Invalid rules.ron').trim()
      return [msg]
    }
    return []
  } finally {
    try { fs.unlinkSync(tmpFile) } catch { /* ignore */ }
  }
}

/**
 * Validate a `rules.ron` buffer against the authoritative Rust `dotzuki-rules`
 * schema and closed-vocabulary compiler via in-process WASM (`pkg-node`),
 * falling back to `dotzuki check --rules-only` when WASM is not yet built.
 */
export function validateRulesRonText(src: string): string[] {
  if (!src || !src.trim()) {
    return ['rules.ron is empty — expected Ruleset(...)']
  }
  const wasm = loadWasmRulesBridge()
  if (wasm) {
    const res = JSON.parse(wasm.validate_rules_ron(src)) as WasmValidateRulesResult
    return Array.isArray(res.diagnostics) ? res.diagnostics : []
  }
  const cliDiags = validateRulesRonViaCli(src)
  if (cliDiags !== null) {
    return cliDiags
  }
  return ['dotzuki-web WASM pkg and dotzuki CLI are unavailable — run `pnpm build:wasm` to validate rules.ron']
}

/**
 * Validate a `rules.ron` buffer with the Rust `dotzuki-rules` runtime compiler.
 */
export function validateRulesRonWithRuntime(src: string): string[] {
  return validateRulesRonText(src)
}

/**
 * Rewrite `types: [...]` and `type_chart: [...]` inside `existingRon` via the
 * authoritative Rust `dotzuki-rules` comment-preserving span patcher exposed by
 * `dotzuki-web/pkg-node`.
 */
export function updateTypeChartInRon(
  existingRon: string,
  types: string[],
  edges: TypeChartEdge[],
): string {
  const wasm = loadWasmRulesBridge()
  if (!wasm || typeof wasm.update_type_chart_ron !== 'function') {
    throw new Error(
      'dotzuki-web WASM pkg is missing update_type_chart_ron — rebuild it with `pnpm build:wasm`.',
    )
  }
  const raw = wasm.update_type_chart_ron(
    existingRon,
    JSON.stringify(types),
    JSON.stringify(edges),
  )
  const parsed = JSON.parse(raw) as { ok: boolean; ron?: string; error?: string }
  if (!parsed.ok || typeof parsed.ron !== 'string') {
    throw new Error(parsed.error || 'Failed to update type_chart in rules.ron')
  }
  return parsed.ron
}

export interface WasmSkeletonOptions {
  name: string
  dataRoot?: string
  gfxRoot?: string
  tables?: unknown[]
  map?: Record<string, unknown>
  assets?: Record<string, unknown>
  battle?: Record<string, unknown>
  shop?: Record<string, unknown>
  includeGameSection?: boolean
  creator?: string
  mainScene?: string
}

export interface WasmSkeletonResult {
  ok: true
  config: Record<string, any>
  dirs: string[]
  files: Array<{ path: string; content: string }>
}

/** Build the canonical project skeleton via `dotzuki_runner::scaffold`. */
export function scaffoldSkeletonViaWasm(opts: WasmSkeletonOptions): WasmSkeletonResult {
  const wasm = loadWasmRulesBridge()
  if (!wasm || typeof wasm.scaffold_skeleton_json !== 'function') {
    throw new Error(
      'dotzuki-web WASM pkg is missing scaffold_skeleton_json — rebuild it with `pnpm build:wasm`.',
    )
  }
  const raw = wasm.scaffold_skeleton_json(JSON.stringify(opts))
  const parsed = JSON.parse(raw) as { ok: boolean; error?: string } & Partial<WasmSkeletonResult>
  if (!parsed.ok || !parsed.config || !parsed.dirs || !parsed.files) {
    throw new Error(parsed.error || 'Failed to generate project skeleton')
  }
  return parsed as WasmSkeletonResult
}

/** Run shared VFS-backed queries from `dotzuki_runner::project_query`.
 *  For `list_map_objects`, pass either a map id string or `{ mapId: string }`. */
export function queryProjectViaWasm(
  projectRoot: string | null,
  op: 'list_scenes' | 'scan_flags' | 'discover_dsl_dirs' | 'list_map_objects' | 'validate_record',
  arg: unknown = {},
): any {
  const wasm = loadWasmRulesBridge()
  if (!wasm || typeof wasm.query_project_json !== 'function') {
    throw new Error(
      'dotzuki-web WASM pkg is missing query_project_json — rebuild it with `pnpm build:wasm`.',
    )
  }
  let filesJson = '{}'
  if (op === 'discover_dsl_dirs' && projectRoot) {
    const manifestPath = path.join(projectRoot, '.dotzuki-editor.json')
    if (fs.existsSync(manifestPath)) {
      filesJson = JSON.stringify({
        '.dotzuki-editor.json': fs.readFileSync(manifestPath).toString('base64'),
      })
    }
  } else if (op !== 'validate_record' && projectRoot) {
    filesJson = JSON.stringify(collectProjectFilesBase64(projectRoot, undefined, TEXT_QUERY_EXTS).files)
  }
  const raw = wasm.query_project_json(filesJson, op, JSON.stringify(arg))
  const parsed = JSON.parse(raw)
  if (!parsed.ok && op !== 'validate_record') {
    throw new Error(parsed.error || `query_project_json(${op}) failed`)
  }
  return parsed
}

// ── CLI execution helpers (`dotzuki check` / `dotzuki simulate`) ────────────

function runCliJson(cli: string, args: string[], cwd: string, timeoutMs = 60_000): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve, reject) => {
    const child = spawn(cli, args, { cwd })
    const stdoutChunks: Buffer[] = []
    const stderrChunks: Buffer[] = []
    child.stdout.on('data', (d: Buffer | string) => {
      stdoutChunks.push(Buffer.isBuffer(d) ? d : Buffer.from(d, 'utf-8'))
    })
    child.stderr.on('data', (d: Buffer | string) => {
      stderrChunks.push(Buffer.isBuffer(d) ? d : Buffer.from(d, 'utf-8'))
    })
    child.on('error', reject)
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`dotzuki CLI timed out after ${timeoutMs}ms`))
    }, timeoutMs)
    child.on('close', code => {
      clearTimeout(timer)
      const stdout = Buffer.concat(stdoutChunks).toString('utf-8').trim()
      const stderr = Buffer.concat(stderrChunks).toString('utf-8').trim()
      resolve({ code: code ?? 1, stdout, stderr })
    })
  })
}

const SKIP_SCAN_DIRS = new Set(['.git', 'node_modules', 'target', 'dist', 'dist-electron'])
const MAX_WASM_CHECK_FILE_BYTES = 32 * 1024 * 1024
const TEXT_QUERY_EXTS = new Set(['.json', '.scene', '.js'])
const CHECK_RELEVANT_EXTS = new Set([
  '.json',
  '.ron',
  '.scene',
  '.gui',
  '.theme',
  '.style',
  '.tmx',
  '.tsx',
  '.png',
  '.wav',
  '.ogg',
  '.mp3',
  '.flac',
])

function normalizeProjectRelPosix(raw: string): string | null {
  const clean = raw.trim().replace(/\\/g, '/')
  if (!clean || clean.startsWith('/') || /^[A-Za-z]:/.test(clean)) return null
  const parts: string[] = []
  for (const seg of clean.split('/')) {
    if (!seg || seg === '.') continue
    if (seg === '..') {
      if (parts.length === 0) return null
      parts.pop()
      continue
    }
    parts.push(seg)
  }
  return parts.length > 0 ? parts.join('/') : null
}

function collectAllowedHiddenSegments(manifestRaw: string | null): Set<string> {
  const allowed = new Set<string>(['.dotzuki-editor.json'])
  if (!manifestRaw) return allowed
  try {
    const m = JSON.parse(manifestRaw) as Record<string, any>
    const addPath = (p: unknown) => {
      if (typeof p !== 'string') return
      const norm = normalizeProjectRelPosix(p)
      if (!norm) return
      for (const seg of norm.split('/')) {
        if (seg.startsWith('.')) allowed.add(seg)
      }
    }
    addPath(m.dataRoot)
    addPath(m.gfxRoot)
    addPath(m.game?.scenesDir)
    addPath(m.battle?.rules)
    if (Array.isArray(m.activities)) {
      for (const act of m.activities) {
        addPath(act?.config?.guiRoot)
        addPath(act?.config?.scriptsDir)
        addPath(act?.config?.scenesDir)
        addPath(act?.config?.mapsDir)
        addPath(act?.config?.audioDir)
      }
    }
  } catch {
    /* invalid manifest handled by checker */
  }
  return allowed
}

function collectProjectFilesBase64(
  projectRoot: string,
  overlay?: Record<string, Buffer | string>,
  allowedExts: Set<string> = CHECK_RELEVANT_EXTS,
): { files: Record<string, string>; oversized: string[] } {
  const out: Record<string, string> = {}
  const oversized: string[] = []
  const physRoot = fs.existsSync(projectRoot) ? fs.realpathSync(projectRoot) : path.resolve(projectRoot)
  const visitedDirs = new Set<string>([physRoot])

  let manifestText: string | null = null
  if (overlay && '.dotzuki-editor.json' in overlay) {
    const ov = overlay['.dotzuki-editor.json']!
    manifestText = typeof ov === 'string' ? ov : ov.toString('utf-8')
  } else {
    try {
      manifestText = fs.readFileSync(path.join(physRoot, '.dotzuki-editor.json'), 'utf-8')
    } catch {
      manifestText = null
    }
  }
  const allowedHidden = collectAllowedHiddenSegments(manifestText)

  const walk = (dir: string, relPrefix: string) => {
    let entries: fs.Dirent[]
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true })
    } catch {
      return
    }
    for (const ent of entries) {
      if (SKIP_SCAN_DIRS.has(ent.name) || ent.name.startsWith('.dotzuki-save')) continue
      if (ent.name.startsWith('.') && !allowedHidden.has(ent.name)) continue
      const full = path.join(dir, ent.name)
      const rel = relPrefix ? `${relPrefix}/${ent.name}` : ent.name
      let real: string
      try {
        real = fs.realpathSync(full)
      } catch {
        continue
      }
      const relToRoot = path.relative(physRoot, real)
      if (relToRoot === '..' || relToRoot.startsWith('..' + path.sep) || path.isAbsolute(relToRoot)) {
        continue
      }
      let st: fs.Stats
      try {
        st = fs.statSync(real)
      } catch {
        continue
      }
      if (st.isDirectory()) {
        if (visitedDirs.has(real)) continue
        visitedDirs.add(real)
        walk(full, rel)
      } else if (st.isFile()) {
        const ext = path.extname(ent.name).toLowerCase()
        if (rel !== '.dotzuki-editor.json' && !allowedExts.has(ext)) {
          continue
        }
        if (st.size > MAX_WASM_CHECK_FILE_BYTES) {
          oversized.push(`${rel} (${(st.size / (1024 * 1024)).toFixed(1)} MiB > 32 MiB WASM snapshot limit)`)
          continue
        }
        try {
          out[rel] = fs.readFileSync(real).toString('base64')
        } catch {
          /* ignore unreadable file */
        }
      }
    }
  }

  walk(physRoot, '')

  if (overlay) {
    for (const [rawRel, val] of Object.entries(overlay)) {
      const norm = normalizeProjectRelPosix(rawRel)
      if (!norm) continue
      const buf = typeof val === 'string' ? Buffer.from(val, 'utf-8') : val
      out[norm] = buf.toString('base64')
    }
  }
  return { files: out, oversized }
}

export async function runProjectIntegrityCheck(
  project: ProjectContext,
  strict = false,
  overlay?: Record<string, Buffer | string>,
): Promise<any> {
  const hasOverlay = !!overlay && Object.keys(overlay).length > 0
  const cli = !hasOverlay ? findDotzukiCli() : null
  if (cli) {
    const args = ['check', project.root, '--json', ...(strict ? ['--strict'] : [])]
    const res = await runCliJson(cli, args, project.root)
    try {
      return { source: 'dotzuki-cli', ...JSON.parse(res.stdout) }
    } catch {
      return {
        source: 'dotzuki-cli',
        ok: res.code === 0,
        project_name: '',
        total_errors: res.code === 0 ? 0 : 1,
        total_warnings: 0,
        dsl_diagnostics: res.stderr ? [res.stderr] : [],
        battle_diagnostics: [],
        data_diagnostics: [],
        map_diagnostics: [],
        scene_diagnostics: [],
        warnings: [],
      }
    }
  }

  const wasm = loadWasmRulesBridge()
  if (wasm && typeof wasm.check_project_files === 'function') {
    const { files, oversized } = collectProjectFilesBase64(project.root, overlay)
    const raw = wasm.check_project_files(JSON.stringify(files), strict)
    const parsed = JSON.parse(raw)
    if (oversized.length > 0) {
      const extra = oversized.map(s => `file skipped during in-memory check: ${s}`)
      parsed.map_diagnostics = [...(parsed.map_diagnostics ?? []), ...extra]
      parsed.total_errors = (parsed.total_errors ?? 0) + extra.length
      parsed.ok = false
    }
    return { source: 'dotzuki-wasm', ...parsed }
  }

  throw new Error(
    'Project integrity check unavailable: neither dotzuki CLI nor dotzuki-web WASM pkg is built (`pnpm build:wasm`).',
  )
}

export interface BattleSimRequest {
  encounter: string
  runs?: number
  maxTurns?: number
  seed?: string | number
  level?: number
  party?: string[]
  skills?: string[]
}

const U64_MAX = 0xffff_ffff_ffff_ffffn

export function normalizeU64Seed(raw: unknown): string | undefined {
  if (raw === undefined || raw === null || raw === '') return undefined
  if (typeof raw === 'bigint') {
    if (raw < 0n || raw > U64_MAX) {
      throw new Error(`seed out of u64 range: ${raw.toString()}`)
    }
    return raw.toString(10)
  }
  if (typeof raw === 'number') {
    if (!Number.isSafeInteger(raw) || raw < 0) {
      throw new Error(
        `seed ${String(raw)} is not a non-negative safe integer; pass 64-bit seeds as decimal strings`,
      )
    }
    return String(raw)
  }
  if (typeof raw === 'string') {
    const trimmed = raw.trim()
    if (!trimmed) return undefined
    if (!/^(?:0|[1-9]\d*|0[xX][0-9a-fA-F]+)$/.test(trimmed)) {
      throw new Error(`invalid 64-bit seed "${raw}" (expected decimal digits or 0x hex)`)
    }
    const parsed = BigInt(trimmed)
    if (parsed < 0n || parsed > U64_MAX) {
      throw new Error(`seed "${raw}" exceeds u64 maximum`)
    }
    return parsed.toString(10)
  }
  throw new Error('seed must be a decimal string or non-negative safe integer')
}

export function preserveJson64BitSeeds(rawJson: string): string {
  let out = ''
  let i = 0
  const n = rawJson.length
  const containers: Array<'{' | '['> = []
  let expectingObjectKey = false

  while (i < n) {
    const ch = rawJson[i]!
    if (ch === '{') { containers.push('{'); expectingObjectKey = true; out += ch; i++; continue }
    if (ch === '[') { containers.push('['); expectingObjectKey = false; out += ch; i++; continue }
    if (ch === '}' || ch === ']') { containers.pop(); expectingObjectKey = false; out += ch; i++; continue }
    if (ch === ',') { expectingObjectKey = containers[containers.length - 1] === '{'; out += ch; i++; continue }
    if (ch === ':') { expectingObjectKey = false; out += ch; i++; continue }
    if (ch === '"') {
      const isTopLevelKey = containers.length === 1 && containers[0] === '{' && expectingObjectKey
      const start = i
      i++
      while (i < n) {
        if (rawJson[i] === '\\') { i += 2; continue }
        if (rawJson[i] === '"') { i++; break }
        i++
      }
      const lit = rawJson.slice(start, i)
      out += lit
      if (isTopLevelKey && lit === '"seed"') {
        let j = i
        while (j < n && /\s/.test(rawJson[j]!)) j++
        if (rawJson[j] === ':') {
          expectingObjectKey = false
          j++
          while (j < n && /\s/.test(rawJson[j]!)) j++
          const numStart = j
          while (j < n && rawJson[j]! >= '0' && rawJson[j]! <= '9') j++
          const nextCh = rawJson[j]
          const isPureInt = j > numStart && nextCh !== '.' && nextCh !== 'e' && nextCh !== 'E'
          if (isPureInt) {
            out += rawJson.slice(i, numStart) + `"${rawJson.slice(numStart, j)}"`
            i = j
          }
        }
      }
      continue
    }
    out += ch
    i++
  }
  return out
}

const MAX_SIM_RUNS = 10_000
const MAX_SIM_TURNS = 2_000
const MAX_SIM_TURN_BUDGET = 2_000_000
const MAX_PLAYTEST_FRAMES = 36_000

function parseCheckedRangeInt(
  raw: unknown,
  label: string,
  min: number,
  max: number,
  defaultVal: number,
): number {
  if (raw === undefined || raw === null) return defaultVal
  if (typeof raw !== 'number' || !Number.isFinite(raw) || !Number.isInteger(raw)) {
    throw Object.assign(new Error(`'${label}' must be an integer in ${min}..=${max}`), { status: 400 })
  }
  if (raw < min || raw > max) {
    throw Object.assign(new Error(`'${label}' (${raw}) is out of range (${min}..=${max})`), { status: 400 })
  }
  return raw
}

const VALID_PLAYTEST_BUTTONS = new Set([
  'a', 'b', 'start', 'select',
  'up', 'u', 'down', 'd', 'left', 'l', 'right', 'r',
])

function badPlaytestStep(msg: string): Error {
  return Object.assign(new Error(msg), { status: 400 })
}

function parsePlaytestStepU32(raw: string, label: string, token: string): number {
  if (!/^\+?\d+$/.test(raw)) throw badPlaytestStep(`invalid ${label} in '${token}'`)
  const n = Number(raw)
  if (!Number.isSafeInteger(n) || n < 0 || n > 0xffff_ffff) {
    throw badPlaytestStep(`invalid ${label} in '${token}'`)
  }
  return n
}

function validatePlaytestButtonChord(spec: string): void {
  const parts = spec.split('+')
  let count = 0
  for (const part of parts) {
    const btn = part.trim().toLowerCase()
    if (!btn || !VALID_PLAYTEST_BUTTONS.has(btn)) {
      throw badPlaytestStep(
        `unknown button '${part.trim()}' (expected A, B, Start, Select, Up, Down, Left, Right)`,
      )
    }
    count++
  }
  if (count === 0) throw badPlaytestStep('empty button specification')
}

export function validatePlaytestStepsBudget(
  spec: string,
  maxFrames: number = MAX_PLAYTEST_FRAMES,
): number {
  let totalFrames = 0
  for (const raw of spec.split(/[,;\n]/)) {
    const token = raw.trim()
    if (!token) continue
    const parts = token.split(':').map((s) => s.trim())
    const kind = parts[0]!.toLowerCase()
    let stepCost = 0
    if (kind === 'frames' || kind === 'wait') {
      if (parts.length !== 2) throw badPlaytestStep(`expected 'frames:<N>', got '${token}'`)
      stepCost = parsePlaytestStepU32(parts[1]!, 'frame count', token)
    } else if (kind === 'press' || kind === 'tap') {
      if (parts.length < 2 || parts.length > 3) {
        throw badPlaytestStep(`expected 'press:<Button>[:<settle_frames>]', got '${token}'`)
      }
      validatePlaytestButtonChord(parts[1]!)
      const settle = parts.length === 3 ? parsePlaytestStepU32(parts[2]!, 'settle frames', token) : 1
      stepCost = 1 + settle
    } else if (kind === 'hold') {
      if (parts.length !== 3) throw badPlaytestStep(`expected 'hold:<Button>:<frames>', got '${token}'`)
      validatePlaytestButtonChord(parts[1]!)
      stepCost = parsePlaytestStepU32(parts[2]!, 'frame count', token)
    } else if (kind === 'move' || kind === 'walk') {
      if (parts.length !== 3) throw badPlaytestStep(`expected 'move:<Direction>:<tiles>', got '${token}'`)
      validatePlaytestButtonChord(parts[1]!)
      stepCost = parsePlaytestStepU32(parts[2]!, 'tile count', token)
    } else if (kind === 'auto_advance' || kind === 'auto') {
      if (parts.length < 2 || parts.length > 3) {
        throw badPlaytestStep(`expected 'auto_advance:<frames>[:<cadence>]', got '${token}'`)
      }
      stepCost = parsePlaytestStepU32(parts[1]!, 'frame count', token)
      if (parts.length === 3) parsePlaytestStepU32(parts[2]!, 'cadence', token)
    } else {
      throw badPlaytestStep(
        `unknown playtest step '${token}' (expected frames:N, press:BTN, hold:BTN:N, move:DIR:TILES, or auto_advance:N)`,
      )
    }
    totalFrames += stepCost
    if (totalFrames > maxFrames) {
      throw badPlaytestStep(
        `Playtest step workload (${totalFrames} estimated frames) exceeds limit (${maxFrames} frames)`,
      )
    }
  }
  return totalFrames
}

export async function runBattleSimulation(project: ProjectContext, req: BattleSimRequest): Promise<any> {
  const runs = parseCheckedRangeInt(req.runs, 'runs', 1, MAX_SIM_RUNS, 200)
  const maxTurns = parseCheckedRangeInt(req.maxTurns, 'maxTurns', 1, MAX_SIM_TURNS, 100)
  if (runs * maxTurns > MAX_SIM_TURN_BUDGET) {
    throw new Error(
      `Requested simulation workload (${runs} runs * ${maxTurns} maxTurns = ${runs * maxTurns}) exceeds limit (${MAX_SIM_TURN_BUDGET})`,
    )
  }
  const level = req.level !== undefined && req.level !== null
    ? parseCheckedRangeInt(req.level, 'level', 1, 255, 1)
    : undefined
  const cli = findDotzukiCli()
  if (!cli) {
    throw new Error(
      'dotzuki CLI binary not found — build it with `cd workspace && cargo build --bin dotzuki` to run Monte Carlo battle simulations',
    )
  }
  const seedArg = normalizeU64Seed(req.seed)
  const args = [
    'simulate', 'battle', project.root,
    '--encounter', req.encounter,
    '--runs', String(runs),
    '--max-turns', String(maxTurns),
    '--json',
  ]
  if (seedArg !== undefined) args.push('--seed', seedArg)
  if (level !== undefined) args.push('--level', String(level))
  if (req.party?.length) args.push('--party', req.party.join(','))
  if (req.skills?.length) args.push('--skills', req.skills.join(','))

  const res = await runCliJson(cli, args, project.root)
  if (res.code !== 0) {
    throw new Error(res.stderr || res.stdout || `dotzuki simulate battle exited with ${res.code}`)
  }
  return JSON.parse(preserveJson64BitSeeds(res.stdout))
}

export interface HeadlessPlaytestRequest {
  steps?: string
  frames?: number
  map?: string
  pos?: string
  flags?: Record<string, boolean>
  vars?: Record<string, string | number>
  seed?: string | number
}

export async function runHeadlessPlaytestBridge(
  project: ProjectContext,
  req: HeadlessPlaytestRequest,
): Promise<{ report: any; screenshotBase64: string | null }> {
  if (req.steps !== undefined && req.steps !== null && typeof req.steps !== 'string') {
    throw badPlaytestStep("'steps' must be a string")
  }
  const trimmedSteps = typeof req.steps === 'string' ? req.steps.trim() : ''
  if (trimmedSteps) {
    validatePlaytestStepsBudget(trimmedSteps, MAX_PLAYTEST_FRAMES)
  }
  const frames = req.frames !== undefined && req.frames !== null
    ? parseCheckedRangeInt(req.frames, 'frames', 1, MAX_PLAYTEST_FRAMES, 180)
    : undefined
  const cli = findDotzukiCli()
  if (!cli) {
    throw new Error('dotzuki CLI binary not found — build it with `cd workspace && cargo build --bin dotzuki` to run headless playtests')
  }
  const seedArg = normalizeU64Seed(req.seed)
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dotzuki-playtest-'))
  const tmpPng = path.join(tmpDir, 'shot.png')
  try {
    const args = [
      'simulate',
      'playtest',
      project.root,
      '--screenshot',
      tmpPng,
      '--max-frames',
      String(MAX_PLAYTEST_FRAMES),
      '--json',
    ]
    if (trimmedSteps) args.push('--steps', trimmedSteps)
    else if (frames !== undefined) args.push('--frames', String(frames))
    if (req.map) args.push('--map', req.map)
    if (req.pos) args.push('--pos', req.pos)
    if (seedArg !== undefined) args.push('--seed', seedArg)
    if (req.flags) {
      for (const [k, v] of Object.entries(req.flags)) args.push('--flag', `${k}=${v}`)
    }
    if (req.vars && Object.keys(req.vars).length > 0) {
      args.push('--vars-json', JSON.stringify(req.vars))
    }
    const res = await runCliJson(cli, args, project.root)
    if (res.code !== 0) {
      throw new Error(res.stderr || res.stdout || `dotzuki simulate playtest exited with ${res.code}`)
    }
    const report = JSON.parse(preserveJson64BitSeeds(res.stdout))
    const screenshotBase64 = fs.existsSync(tmpPng)
      ? fs.readFileSync(tmpPng).toString('base64')
      : null
    return { report, screenshotBase64 }
  } finally {
    try { fs.rmSync(tmpDir, { recursive: true, force: true }) } catch { /* ignore */ }
  }
}
