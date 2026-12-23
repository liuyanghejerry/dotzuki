// ───────────────────────────────────────────────────────────────────────────
// rulesEngine.ts — Declarative Battle Rules (`rules.ron`) parser, type-chart
// matrix updater, closed-vocabulary validator, and CLI bridge (`dotzuki check`
// & `dotzuki simulate`) with deterministic TypeScript fallbacks.
// ───────────────────────────────────────────────────────────────────────────
import { spawn } from 'child_process'
import fs from 'fs'
import os from 'os'
import path from 'path'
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

const VALID_EVENTS = new Set([
  'BeforeTurn', 'ResidualOrder', 'AfterTurn',
  'BeforeMove', 'ModifyMove', 'ModifyType', 'ModifyCritRatio', 'Accuracy',
  'Invulnerability', 'ModifyDamage', 'Effectiveness', 'AfterMove',
  'TryHit', 'Damage', 'DamagingHit', 'Heal', 'AfterFaint',
  'TrySetStatus', 'AfterSetStatus', 'TryBoost', 'AfterBoost', 'ModifyStat', 'WeatherModifyStat',
  'Start', 'End', 'Faint', 'SwitchIn', 'SwitchOut',
  'SetWeather', 'FieldResidual', 'SideResidual', 'Residual',
])

const VALID_KINDS = new Set(['Move', 'Status', 'Ability', 'Item', 'Weather'])

const VALID_OPS = new Set([
  'DealMoveDamage', 'ApplyTypeChart', 'InflictStatus', 'InflictVolatile', 'PayResource',
  'DamageFraction', 'HealFraction', 'Boost', 'VetoIf', 'ScaleRelay', 'SetRelay',
  'AddRelay', 'ClampRelay', 'SetDamage', 'DamageCurrentHpFraction', 'SetHp',
  'RepeatHits', 'RemoveStatus', 'SetCounter', 'AddCounter', 'QueueTryBoost',
])

/** Strip `//` line comments while preserving string literals and newlines. */
export function stripRonComments(src: string): string {
  let out = ''
  let inStr = false
  for (let i = 0; i < src.length; i++) {
    const c = src[i]!
    if (inStr) {
      out += c
      if (c === '\\' && i + 1 < src.length) {
        out += src[++i]!
      } else if (c === '"') {
        inStr = false
      }
      continue
    }
    if (c === '"') {
      inStr = true
      out += c
      continue
    }
    if (c === '/' && src[i + 1] === '/') {
      while (i < src.length && src[i] !== '\n') {
        out += ' '
        i++
      }
      if (i < src.length) out += '\n'
      continue
    }
    out += c
  }
  return out
}

/** Extract a balanced `[...]` or `(...)` span starting at `openIdx`. */
function findBalancedEnd(src: string, openIdx: number): number {
  const open = src[openIdx]
  const close = open === '[' ? ']' : open === '(' ? ')' : '}'
  let depth = 0
  let inStr = false
  for (let i = openIdx; i < src.length; i++) {
    const c = src[i]!
    if (inStr) {
      if (c === '\\') i++
      else if (c === '"') inStr = false
      continue
    }
    if (c === '"') { inStr = true; continue }
    if (c === open) depth++
    else if (c === close) {
      depth--
      if (depth === 0) return i
    }
  }
  return -1
}

function extractStringListField(clean: string, field: string): string[] {
  const re = new RegExp(`\\b${field}\\s*:\\s*\\[`)
  const m = re.exec(clean)
  if (!m) return []
  const openIdx = m.index + m[0].length - 1
  const closeIdx = findBalancedEnd(clean, openIdx)
  if (closeIdx < 0) return []
  const inner = clean.slice(openIdx + 1, closeIdx)
  return [...inner.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map(x => x[1]!)
}

/** Parse a `rules.ron` document into structured TypeScript metadata. */
export function parseRulesRon(src: string): ParsedRuleset {
  const clean = stripRonComments(src)
  const stats = extractStringListField(clean, 'stats')
  const types = extractStringListField(clean, 'types')
  const resources = extractStringListField(clean, 'resources')

  const type_chart: TypeChartEdge[] = []
  const chartRe = /\btype_chart\s*:\s*\[/
  const cm = chartRe.exec(clean)
  if (cm) {
    const openIdx = cm.index + cm[0].length - 1
    const closeIdx = findBalancedEnd(clean, openIdx)
    if (closeIdx > openIdx) {
      const inner = clean.slice(openIdx + 1, closeIdx)
      const edgeRe = /\(\s*atk\s*:\s*"([^"]+)"\s*,\s*def\s*:\s*"([^"]+)"\s*,\s*mult\s*:\s*\[\s*(\d+)\s*,\s*(\d+)\s*\]\s*,?\s*\)/g
      let em: RegExpExecArray | null
      while ((em = edgeRe.exec(inner)) !== null) {
        type_chart.push({
          atk: em[1]!,
          def: em[2]!,
          mult: [Number(em[3]), Number(em[4])],
        })
      }
    }
  }

  const effects: ParsedRuleEffect[] = []
  const effSectionRe = /\beffects\s*:\s*\[/
  const efm = effSectionRe.exec(clean)
  if (efm) {
    const openIdx = efm.index + efm[0].length - 1
    const closeIdx = findBalancedEnd(clean, openIdx)
    if (closeIdx > openIdx) {
      const inner = clean.slice(openIdx + 1, closeIdx)
      const headRe = /\bEffect\s*\(/g
      let hm: RegExpExecArray | null
      while ((hm = headRe.exec(inner)) !== null) {
        const eOpen = hm.index + hm[0].length - 1
        const eClose = findBalancedEnd(inner, eOpen)
        if (eClose < 0) break
        const body = inner.slice(eOpen + 1, eClose)
        const id = /\bid\s*:\s*"([^"]+)"/.exec(body)?.[1] ?? ''
        const kind = /\bkind\s*:\s*([A-Za-z_]\w*)/.exec(body)?.[1] ?? ''
        const powerM = /\bpower\s*:\s*(\d+)/.exec(body)
        const accM = /\baccuracy\s*:\s*(\d+)/.exec(body)
        const typeM = /\btype\s*:\s*"([^"]+)"/.exec(body)
        const hookEvents = [...body.matchAll(/\bHook\s*\([^(]*?\bon\s*:\s*"([^"]+)"/g)].map(x => x[1]!)
        effects.push({
          id,
          kind,
          ...(powerM ? { power: Number(powerM[1]) } : {}),
          ...(accM ? { accuracy: Number(accM[1]) } : {}),
          ...(typeM ? { type: typeM[1] } : {}),
          hookEvents,
        })
        headRe.lastIndex = eClose + 1
      }
    }
  }

  return { stats, types, resources, type_chart, effects }
}

/**
 * Deterministically validate a `rules.ron` buffer against delimiter balance and
 * the `dotzuki-rules` closed vocabulary (types, stats, resources, events, kinds, ops).
 */
export function validateRulesRonText(src: string): string[] {
  const diags: string[] = []
  if (!src || !src.trim()) {
    return ['rules.ron is empty — expected Ruleset(...)']
  }
  const clean = stripRonComments(src)

  // 1. Balanced delimiters with line tracking
  const stack: Array<{ ch: string; line: number }> = []
  let inStr = false
  let line = 1
  for (let i = 0; i < clean.length; i++) {
    const c = clean[i]!
    if (c === '\n') { line++; continue }
    if (inStr) {
      if (c === '\\') i++
      else if (c === '"') inStr = false
      continue
    }
    if (c === '"') { inStr = true; continue }
    if (c === '(' || c === '[' || c === '{') {
      stack.push({ ch: c, line })
    } else if (c === ')' || c === ']' || c === '}') {
      const top = stack.pop()
      const expected = c === ')' ? '(' : c === ']' ? '[' : '{'
      if (!top || top.ch !== expected) {
        diags.push(`line ${line}: mismatched closing '${c}'`)
        return diags
      }
    }
  }
  if (inStr) {
    diags.push('unclosed string literal in rules.ron')
    return diags
  }
  if (stack.length > 0) {
    const last = stack[stack.length - 1]!
    diags.push(`line ${last.line}: unclosed '${last.ch}'`)
    return diags
  }

  if (!/^\s*Ruleset\s*\(/.test(clean)) {
    diags.push('top-level value must be `Ruleset(...)`')
    return diags
  }

  const parsed = parseRulesRon(src)
  const typeSet = new Set(parsed.types)
  const statSet = new Set(parsed.stats)
  const resSet = new Set(parsed.resources)

  // 2. Validate type_chart edges against declared `types`
  for (const edge of parsed.type_chart) {
    if (!typeSet.has(edge.atk)) {
      diags.push(`type_chart: unknown attacking type "${edge.atk}" (not in types: [${parsed.types.join(', ')}])`)
    }
    if (!typeSet.has(edge.def)) {
      diags.push(`type_chart: unknown defending type "${edge.def}" (not in types: [${parsed.types.join(', ')}])`)
    }
    if (edge.mult[1] <= 0) {
      diags.push(`type_chart: (${edge.atk} -> ${edge.def}) multiplier denominator must be > 0`)
    }
  }

  // 3. Validate Effect kinds, Hook events, Boost stats, PayResource resources, and Op names
  for (const eff of parsed.effects) {
    if (!eff.id) diags.push('Effect record is missing a non-empty `id`')
    if (!VALID_KINDS.has(eff.kind)) {
      diags.push(`Effect "${eff.id}": unknown kind "${eff.kind}" (expected Move, Status, Ability, Item, or Weather)`)
    }
    if (eff.type && typeSet.size > 0 && !typeSet.has(eff.type)) {
      diags.push(`Effect "${eff.id}": move type "${eff.type}" is not in types: [${parsed.types.join(', ')}]`)
    }
    for (const ev of eff.hookEvents) {
      if (!VALID_EVENTS.has(ev) && !/^Custom\(\s*\d+\s*\)$/.test(ev)) {
        diags.push(`Effect "${eff.id}": unknown Hook event "${ev}"`)
      }
    }
  }

  // Check Boost(stat: "...") references against `stats`
  for (const m of clean.matchAll(/\b(?:Boost|QueueTryBoost)\s*\([^(]*?\bstat\s*:\s*"([^"]+)"/g)) {
    const st = m[1]!
    if (!statSet.has(st)) {
      diags.push(`Boost references unknown stat "${st}" (not in stats: [${parsed.stats.join(', ')}])`)
    }
  }
  // Check PayResource / Cost(resource: "...") against `resources`
  for (const m of clean.matchAll(/\b(?:PayResource|Cost)\s*\([^(]*?\bresource\s*:\s*"([^"]+)"/g)) {
    const r = m[1]!
    if (!resSet.has(r)) {
      diags.push(`resource "${r}" is not declared in resources: [${parsed.resources.join(', ')}]`)
    }
  }
  // Check `do: [ OpName ... ]` op identifiers
  for (const m of clean.matchAll(/\bdo\s*:\s*\[/g)) {
    const open = m.index! + m[0].length - 1
    const close = findBalancedEnd(clean, open)
    if (close < 0) continue
    const block = clean.slice(open + 1, close)
    // Scan top-level op identifiers in `do: [...]`
    let d = 0
    let s = false
    let token = ''
    const checkTok = (tok: string) => {
      if (!tok) return
      if (!VALID_OPS.has(tok)) {
        diags.push(`unknown hook op "${tok}" in do: [...]`)
      }
    }
    for (let i = 0; i < block.length; i++) {
      const ch = block[i]!
      if (s) {
        if (ch === '\\') i++
        else if (ch === '"') s = false
        continue
      }
      if (ch === '"') { s = true; continue }
      if (ch === '(' || ch === '[' || ch === '{') {
        if (d === 0 && token) { checkTok(token); token = '' }
        d++
      } else if (ch === ')' || ch === ']' || ch === '}') {
        d--
      } else if (d === 0) {
        if (/[A-Za-z_0-9]/.test(ch)) {
          token += ch
        } else {
          if (token) { checkTok(token); token = '' }
        }
      }
    }
    if (d === 0 && token) checkTok(token)
  }

  return diags
}

/**
 * Rewrite `types: [...]` and `type_chart: [...]` inside an existing `rules.ron`
 * buffer while preserving comments, stats, resources, and `effects: [...]`.
 */
export function updateTypeChartInRon(
  existingRon: string,
  types: string[],
  edges: TypeChartEdge[],
): string {
  const base = existingRon.trim() ? existingRon : DEFAULT_RULES_RON_TEMPLATE
  const formattedTypes = `types: [${types.map(t => JSON.stringify(t)).join(', ')}]`
  const nonNeutral = edges.filter(e => !(e.mult[0] === e.mult[1]) && e.mult[1] > 0)
  const maxAtk = nonNeutral.reduce((m, e) => Math.max(m, JSON.stringify(e.atk).length), 4)
  const maxDef = nonNeutral.reduce((m, e) => Math.max(m, JSON.stringify(e.def).length), 4)
  const formattedChart = nonNeutral.length === 0
    ? 'type_chart: []'
    : [
        'type_chart: [',
        ...nonNeutral.map(e => {
          const a = (JSON.stringify(e.atk) + ',').padEnd(maxAtk + 2)
          const d = (JSON.stringify(e.def) + ',').padEnd(maxDef + 2)
          return `        ( atk: ${a} def: ${d} mult: [${e.mult[0]}, ${e.mult[1]}] ),`
        }),
        '    ]',
      ].join('\n')

  let out = base
  const replaceSpan = (src: string, field: string, replacement: string): string => {
    const clean = stripRonComments(src)
    const re = new RegExp(`\\b${field}\\s*:\\s*\\[`)
    const m = re.exec(clean)
    if (!m) return ''
    const openIdx = m.index + m[0].length - 1
    const closeIdx = findBalancedEnd(clean, openIdx)
    if (closeIdx < 0) return ''
    return src.slice(0, m.index) + replacement + src.slice(closeIdx + 1)
  }

  const withTypes = replaceSpan(out, 'types', formattedTypes)
  if (withTypes) {
    out = withTypes
  } else {
    out = out.replace(/Ruleset\s*\(/, `Ruleset(\n    ${formattedTypes},`)
  }

  const withChart = replaceSpan(out, 'type_chart', formattedChart)
  if (withChart) {
    out = withChart
  } else {
    out = out.replace(/Ruleset\s*\(/, `Ruleset(\n    ${formattedChart},`)
  }
  return out
}

// ── CLI execution helpers (`dotzuki check` / `dotzuki simulate`) ────────────

function runCliJson(cli: string, args: string[], cwd: string, timeoutMs = 60_000): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve, reject) => {
    const child = spawn(cli, args, { cwd })
    let stdout = ''
    let stderr = ''
    child.stdout.on('data', d => { stdout += d.toString() })
    child.stderr.on('data', d => { stderr += d.toString() })
    child.on('error', reject)
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`dotzuki CLI timed out after ${timeoutMs}ms`))
    }, timeoutMs)
    child.on('close', code => {
      clearTimeout(timer)
      resolve({ code: code ?? 1, stdout: stdout.trim(), stderr: stderr.trim() })
    })
  })
}

export async function runProjectIntegrityCheck(project: ProjectContext, strict = false): Promise<any> {
  const cli = findDotzukiCli()
  if (cli) {
    const args = ['check', project.root, '--json', ...(strict ? ['--strict'] : [])]
    const res = await runCliJson(cli, args, project.root)
    try {
      return { source: 'dotzuki-cli', ...JSON.parse(res.stdout) }
    } catch {
      return {
        source: 'dotzuki-cli',
        ok: res.code === 0,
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

  // Pure-TS fallback when the Rust CLI binary has not been compiled yet.
  const cfg = project.config() as any
  const battleDiags: string[] = []
  const dataDiags: string[] = []
  const mapDiags: string[] = []
  const warnings: string[] = []

  const rulesRel = cfg.battle?.rules ?? 'data/rules.ron'
  const rulesAbs = path.resolve(project.root, rulesRel)
  if (fs.existsSync(rulesAbs)) {
    for (const d of validateRulesRonText(fs.readFileSync(rulesAbs, 'utf-8'))) {
      battleDiags.push(`battle.rules '${rulesRel}': ${d}`)
    }
  } else if (cfg.battle?.rules) {
    battleDiags.push(`battle.rules '${rulesRel}' not found`)
  }

  const tables = project.listTables()
  const recordSets = new Map<string, Set<string>>()
  for (const t of tables) {
    const idField = t.idField ?? 'id'
    const recs = project.listRecords(t.id)
    const ids = new Set<string>()
    for (const r of recs) {
      if ((r as any)._error) {
        dataDiags.push(`table '${t.id}' file ${(r as any)._file}: invalid JSON`)
        continue
      }
      const rid = String(r[idField] ?? String((r as any)._file ?? '').replace(/\.json$/, ''))
      ids.add(rid)
      for (const f of (t.fields ?? []) as any[]) {
        if (!f || typeof f !== 'object') continue
        const v = r[f.key ?? f.id]
        if (f.required && (v === undefined || v === null)) {
          dataDiags.push(`table '${t.id}' record '${rid}': missing required field '${f.key ?? f.id}'`)
        } else if (v !== undefined && v !== null) {
          if (f.type === 'number' && typeof v !== 'number') dataDiags.push(`table '${t.id}' record '${rid}': '${f.key}' must be number`)
          if (f.type === 'string' && typeof v !== 'string') dataDiags.push(`table '${t.id}' record '${rid}': '${f.key}' must be string`)
          if (f.type === 'boolean' && typeof v !== 'boolean') dataDiags.push(`table '${t.id}' record '${rid}': '${f.key}' must be boolean`)
        }
      }
    }
    recordSets.set(t.id, ids)
  }

  if (cfg.battle) {
    const encT = cfg.battle.encounters?.table
    const enemyT = cfg.battle.enemies?.table
    if (encT && enemyT && recordSets.has(enemyT)) {
      for (const r of project.listRecords(encT)) {
        const enemies = (r as any).enemies
        if (Array.isArray(enemies)) {
          for (const eid of enemies) {
            if (!recordSets.get(enemyT)!.has(String(eid))) {
              dataDiags.push(`encounter '${(r as any).id}' references nonexistent enemy '${eid}'`)
            }
          }
        }
      }
    }
  }

  const knownMaps = new Set(project.listMaps())
  for (const m of knownMaps) {
    const rawObj = project.readMapObjectsOrNull(m)
    if (!rawObj) continue
    try {
      const obj = JSON.parse(rawObj)
      for (const w of obj.warps ?? []) {
        if (w.dest_map && !knownMaps.has(w.dest_map)) {
          mapDiags.push(`map '${m}' warp at (${w.x},${w.y}) targets nonexistent map '${w.dest_map}'`)
        }
      }
    } catch (e) {
      mapDiags.push(`map '${m}' objects.json parse error: ${(e as Error).message}`)
    }
  }

  const totalErrors = battleDiags.length + dataDiags.length + mapDiags.length
  return {
    source: 'ts-fallback',
    ok: totalErrors === 0,
    project_name: cfg.name,
    total_errors: totalErrors,
    total_warnings: warnings.length,
    dsl_diagnostics: [],
    battle_diagnostics: battleDiags,
    data_diagnostics: dataDiags,
    map_diagnostics: mapDiags,
    scene_diagnostics: [],
    warnings,
  }
}

export interface BattleSimRequest {
  encounter: string
  runs?: number
  maxTurns?: number
  seed?: number
  level?: number
  party?: string[]
  skills?: string[]
}

export async function runBattleSimulation(project: ProjectContext, req: BattleSimRequest): Promise<any> {
  const cli = findDotzukiCli()
  if (cli) {
    const args = [
      'simulate', 'battle', project.root,
      '--encounter', req.encounter,
      '--runs', String(req.runs ?? 200),
      '--max-turns', String(req.maxTurns ?? 100),
      '--json',
    ]
    if (req.seed !== undefined) args.push('--seed', String(req.seed))
    if (req.level !== undefined) args.push('--level', String(req.level))
    if (req.party?.length) args.push('--party', req.party.join(','))
    if (req.skills?.length) args.push('--skills', req.skills.join(','))

    const res = await runCliJson(cli, args, project.root)
    if (res.code !== 0) {
      throw new Error(res.stderr || res.stdout || `dotzuki simulate battle exited with ${res.code}`)
    }
    return JSON.parse(res.stdout)
  }

  // Deterministic TS fallback simulator using the standard formula when CLI binary isn't built.
  const cfg = project.config() as any
  if (!cfg.battle) throw new Error('Project manifest has no `battle` section')
  const partyTable = cfg.battle.party?.table
  const enemyTable = cfg.battle.enemies?.table
  const encTable = cfg.battle.encounters?.table
  const skillTable = cfg.battle.skills?.table
  const partyRecs = partyTable ? project.listRecords(partyTable) : []
  if (!partyRecs.length) throw new Error('Party table has no records')

  let enemyIds: string[] = []
  const encRec = encTable ? project.readRecord(encTable, req.encounter) : null
  if (encRec && Array.isArray((encRec as any).enemies)) {
    enemyIds = (encRec as any).enemies.map(String)
  } else if (enemyTable && project.readRecord(enemyTable, req.encounter)) {
    enemyIds = [req.encounter]
  } else {
    throw new Error(`Unknown encounter or enemy id '${req.encounter}'`)
  }
  const enemies = enemyIds.map(id => {
    const r = project.readRecord(enemyTable, id)
    if (!r) throw new Error(`Unknown enemy record '${id}'`)
    return r
  })

  const runs = Math.max(1, req.runs ?? 200)
  const maxTurns = Math.max(1, req.maxTurns ?? 100)
  let state = (req.seed ?? 42) || 42
  const nextByte = () => {
    state = (Math.imul(state ^ (state >>> 15), 0x2c1b3c6d) >>> 0) || 1
    return state & 0xff
  }

  let wins = 0, wipes = 0, timeouts = 0
  const turnList: number[] = []
  let hpPctSum = 0
  const usage: Record<string, number> = {}
  const lead = partyRecs[0] as any
  const skillIds: string[] = Array.isArray(lead.skills) ? lead.skills.map(String) : []
  const leadSkill = (skillTable && skillIds[0] ? project.readRecord(skillTable, skillIds[0]) : null) as any
  const skillPower = Number(leadSkill?.power ?? 40)
  const skillName = String(leadSkill?.id ?? 'basic')

  for (let r = 0; r < runs; r++) {
    let pHp = Number(lead.hp ?? 100)
    const pMax = Math.max(1, pHp)
    const pAtk = Math.max(1, Number(lead.atk ?? 20))
    const pDef = Math.max(1, Number(lead.def ?? 10))
    let turns = 0
    let eIdx = 0
    let eHp = Number((enemies[0] as any).hp ?? 50)
    while (pHp > 0 && eIdx < enemies.length && turns < maxTurns) {
      turns++
      usage[skillName] = (usage[skillName] ?? 0) + 1
      const eCur = enemies[eIdx] as any
      const eDef = Math.max(1, Number(eCur.def ?? 8))
      const eAtk = Math.max(1, Number(eCur.atk ?? 10))
      const dmg = Math.max(1, Math.floor((skillPower * pAtk / eDef) * (85 + (nextByte() % 16)) / 100))
      eHp -= dmg
      if (eHp <= 0) {
        eIdx++
        if (eIdx < enemies.length) eHp = Number((enemies[eIdx] as any).hp ?? 50)
        continue
      }
      const edmg = Math.max(1, Math.floor((30 * eAtk / pDef) * (85 + (nextByte() % 16)) / 100))
      pHp = Math.max(0, pHp - edmg)
    }
    if (eIdx >= enemies.length) wins++
    else if (pHp <= 0) wipes++
    else timeouts++
    hpPctSum += (Math.max(0, pHp) / pMax) * 100
    turnList.push(turns)
  }
  turnList.sort((a, b) => a - b)
  const turnsAvg = turnList.reduce((a, b) => a + b, 0) / runs
  const warnings: string[] = []
  if (wins === 0) warnings.push('Win rate 0% — encounter likely overtuned')
  if (wins / runs >= 0.98 && turnsAvg <= 1.2) warnings.push(`Avg TTK ${turnsAvg.toFixed(1)} turns — trivial encounter`)

  return {
    encounter_id: req.encounter,
    runs,
    max_turns: maxTurns,
    seed: req.seed ?? 42,
    wins,
    wipes,
    timeouts,
    win_rate: wins / runs,
    wipe_rate: wipes / runs,
    timeout_rate: timeouts / runs,
    turns_min: turnList[0] ?? 0,
    turns_avg: turnsAvg,
    turns_p50: turnList[Math.floor(turnList.length * 0.5)] ?? 0,
    turns_p95: turnList[Math.floor(turnList.length * 0.95)] ?? 0,
    turns_max: turnList[turnList.length - 1] ?? 0,
    avg_remaining_hp_pct: hpPctSum / runs,
    skill_usage_counts: usage,
    balance_warnings: warnings,
    sample_log: [],
    sample_trace: [],
  }
}

export interface HeadlessPlaytestRequest {
  steps?: string
  frames?: number
  map?: string
  pos?: string
  flags?: Record<string, boolean>
  vars?: Record<string, string | number>
  seed?: number
}

export async function runHeadlessPlaytestBridge(
  project: ProjectContext,
  req: HeadlessPlaytestRequest,
): Promise<{ report: any; screenshotBase64: string | null }> {
  const cli = findDotzukiCli()
  if (!cli) {
    throw new Error('dotzuki CLI binary not found — build it with `cd workspace && cargo build --bin dotzuki` to run headless playtests')
  }
  const tmpPng = path.join(os.tmpdir(), `dotzuki-playtest-${process.pid}-${Date.now()}.png`)
  try {
    const args = ['simulate', 'playtest', project.root, '--screenshot', tmpPng, '--json']
    if (req.steps && req.steps.trim()) args.push('--steps', req.steps.trim())
    else if (req.frames) args.push('--frames', String(req.frames))
    if (req.map) args.push('--map', req.map)
    if (req.pos) args.push('--pos', req.pos)
    if (req.seed !== undefined) args.push('--seed', String(req.seed))
    if (req.flags) {
      for (const [k, v] of Object.entries(req.flags)) args.push('--flag', `${k}=${v}`)
    }
    if (req.vars) {
      for (const [k, v] of Object.entries(req.vars)) args.push('--var', `${k}=${v}`)
    }
    const res = await runCliJson(cli, args, project.root)
    if (res.code !== 0) {
      throw new Error(res.stderr || res.stdout || `dotzuki simulate playtest exited with ${res.code}`)
    }
    const report = JSON.parse(res.stdout)
    const screenshotBase64 = fs.existsSync(tmpPng)
      ? fs.readFileSync(tmpPng).toString('base64')
      : null
    return { report, screenshotBase64 }
  } finally {
    try { if (fs.existsSync(tmpPng)) fs.unlinkSync(tmpPng) } catch { /* ignore */ }
  }
}
