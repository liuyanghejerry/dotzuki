// ───────────────────────────────────────────────────────────────────────────
// rulesEngine.ts — Declarative Battle Rules (`rules.ron`) parser, type-chart
// matrix updater, closed-vocabulary validator, and CLI bridge (`dotzuki check`
// & `dotzuki simulate`) with deterministic TypeScript fallbacks.
// ───────────────────────────────────────────────────────────────────────────
import { spawn, spawnSync } from 'child_process'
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

// Strip `//` line comments and nested RON block comments (`/* ... */`) while
// preserving exact character offsets, string literals, and newlines (`out.length === src.length`).
export function stripRonComments(src: string): string {
  let out = ''
  let inStr = false
  let blockDepth = 0
  for (let i = 0; i < src.length; i++) {
    const c = src[i]!
    if (blockDepth > 0) {
      if (c === '/' && src[i + 1] === '*') {
        blockDepth++
        out += '  '
        i++
      } else if (c === '*' && src[i + 1] === '/') {
        blockDepth--
        out += '  '
        i++
      } else {
        out += c === '\n' ? '\n' : ' '
      }
      continue
    }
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
    if (c === '/' && src[i + 1] === '*') {
      blockDepth = 1
      out += '  '
      i++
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

interface TopLevelFieldSpan {
  keyStart: number
  valStart: number
  valEnd: number
}

/**
 * Locate the top-level `Ruleset(...)` / `(...)` struct and index its direct
 * `field: value` spans in exact character offsets (skipping strings and nested delimiters).
 */
function locateTopLevelStructSpans(
  clean: string,
): { openParen: number; closeParen: number; fields: Map<string, TopLevelFieldSpan> } | null {
  const head = /^\s*(?:#!\[[^\]]*\]\s*)*(?:Ruleset\s*)?\(/.exec(clean)
  if (!head) return null
  const openParen = head[0].length - 1
  const closeParen = findBalancedEnd(clean, openParen)
  if (closeParen < 0) return null

  const fields = new Map<string, TopLevelFieldSpan>()
  let depth = 0
  let inStr = false
  let entryStart = openParen + 1

  const recordEntry = (start: number, end: number) => {
    let ks = start
    while (ks < end && /\s/.test(clean[ks]!)) ks++
    if (ks >= end) return
    const slice = clean.slice(ks, end)
    const m = /^([A-Za-z_]\w*)\s*:\s*/.exec(slice)
    if (!m) return
    const vs = ks + m[0].length
    let ve = end
    while (ve > vs && /\s/.test(clean[ve - 1]!)) ve--
    fields.set(m[1]!, { keyStart: ks, valStart: vs, valEnd: ve })
  }

  for (let i = openParen + 1; i < closeParen; i++) {
    const c = clean[i]!
    if (inStr) {
      if (c === '\\') i++
      else if (c === '"') inStr = false
      continue
    }
    if (c === '"') { inStr = true; continue }
    if (c === '(' || c === '[' || c === '{') depth++
    else if (c === ')' || c === ']' || c === '}') depth--
    else if (c === ',' && depth === 0) {
      recordEntry(entryStart, i)
      entryStart = i + 1
    }
  }
  recordEntry(entryStart, closeParen)
  return { openParen, closeParen, fields }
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

/**
 * Decode a RON/Rust double-quoted string body (`\"`, `\\`, `\'`, `\n`, `\r`,
 * `\t`, `\0`, `\x00`..`\x7F`, `\u{...}` 1..6 hex digits with optional `_`, and
 * trailing-backslash line continuations). Returns `null` on any unrecognized or
 * out-of-range escape so callers never silently turn escape sequences into
 * literal backslash-containing identifiers.
 */
function unescapeRonString(raw: string): string | null {
  let out = ''
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i]!
    if (ch !== '\\') {
      out += ch
      continue
    }
    i++
    if (i >= raw.length) return null
    const esc = raw[i]!
    switch (esc) {
      case '"':
        out += '"'
        break
      case '\\':
        out += '\\'
        break
      case "'":
        out += "'"
        break
      case 'n':
        out += '\n'
        break
      case 'r':
        out += '\r'
        break
      case 't':
        out += '\t'
        break
      case '0':
        out += '\0'
        break
      case 'x': {
        const hex = raw.slice(i + 1, i + 3)
        if (!/^[0-7][0-9a-fA-F]$/.test(hex)) return null
        out += String.fromCharCode(parseInt(hex, 16))
        i += 2
        break
      }
      case 'u': {
        if (raw[i + 1] !== '{') return null
        const closeBrace = raw.indexOf('}', i + 2)
        if (closeBrace < 0) return null
        const rawHex = raw.slice(i + 2, closeBrace).replace(/_/g, '')
        if (!/^[0-9a-fA-F]{1,6}$/.test(rawHex)) return null
        const cp = parseInt(rawHex, 16)
        if (cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) return null
        out += String.fromCodePoint(cp)
        i = closeBrace
        break
      }
      case '\n':
      case '\r': {
        while (i + 1 < raw.length && /[ \t\r\n]/.test(raw[i + 1]!)) {
          i++
        }
        break
      }
      default:
        return null
    }
  }
  return out
}

/** Split top-level comma-separated items inside a balanced `(...)` or `[...]` slice. */
function splitTopLevelItems(inner: string): string[] {
  const items: string[] = []
  let depth = 0
  let inStr = false
  let start = 0
  for (let i = 0; i < inner.length; i++) {
    const c = inner[i]!
    if (inStr) {
      if (c === '\\') i++
      else if (c === '"') inStr = false
      continue
    }
    if (c === '"') { inStr = true; continue }
    if (c === '(' || c === '[' || c === '{') depth++
    else if (c === ')' || c === ']' || c === '}') depth--
    else if (c === ',' && depth === 0) {
      const piece = inner.slice(start, i).trim()
      if (piece) items.push(piece)
      start = i + 1
    }
  }
  const tail = inner.slice(start).trim()
  if (tail) items.push(tail)
  return items
}

/** Parse top-level `key: value` pairs inside a RON struct body `(k1: v1, k2: v2)`. */
function parseStructFields(body: string): { fields: Map<string, string>; malformed: string[] } {
  const fields = new Map<string, string>()
  const malformed: string[] = []
  for (const item of splitTopLevelItems(body)) {
    const m = /^([A-Za-z_]\w*)\s*:\s*([\s\S]+)$/.exec(item)
    if (!m) {
      malformed.push(item)
      continue
    }
    fields.set(m[1]!, m[2]!.trim())
  }
  return { fields, malformed }
}

function unwrapRonOption(raw: string): { isNone: boolean; inner: string } {
  const t = raw.trim()
  if (t === 'None') return { isNone: true, inner: '' }
  const m = /^Some\s*\(([\s\S]*)\)$/.exec(t)
  if (m && findBalancedEnd(t, t.indexOf('(')) === t.length - 1) {
    return { isNone: false, inner: m[1]!.trim() }
  }
  return { isNone: false, inner: t }
}

function parseRonStringLiteral(raw: string | undefined): string | null {
  if (!raw) return null
  const t = raw.trim()
  const rawMatch = /^r(#*)"([\s\S]*)"\1$/.exec(t)
  if (rawMatch) return rawMatch[2]!
  const m = /^"((?:[^"\\]|\\[\s\S])*)"$/.exec(t)
  return m ? unescapeRonString(m[1]!) : null
}

function parseRonStringArray(raw: string | undefined): string[] | null {
  if (!raw) return null
  const t = raw.trim()
  if (!t.startsWith('[') || findBalancedEnd(t, 0) !== t.length - 1) return null
  const items = splitTopLevelItems(t.slice(1, -1))
  const out: string[] = []
  for (const item of items) {
    const s = parseRonStringLiteral(item)
    if (s === null) return null
    out.push(s)
  }
  return out
}

function parseRonRational(raw: string | undefined): [number, number] | null {
  if (!raw) return null
  const t = raw.trim()
  if (!t.startsWith('[') || findBalancedEnd(t, 0) !== t.length - 1) return null
  const items = splitTopLevelItems(t.slice(1, -1))
  if (items.length !== 2) return null
  if (!/^\d+$/.test(items[0]!) || !/^\d+$/.test(items[1]!)) return null
  return [Number(items[0]), Number(items[1])]
}

function parseTypeChartBlock(inner: string): { edges: TypeChartEdge[]; unparsed: number } {
  const edges: TypeChartEdge[] = []
  let unparsed = 0
  for (const entry of splitTopLevelItems(inner)) {
    const m = /^(?:TypeChartEntry\s*)?\(([\s\S]*)\)$/.exec(entry)
    if (!m || findBalancedEnd(entry, entry.indexOf('(')) !== entry.length - 1) {
      unparsed++
      continue
    }
    const { fields, malformed } = parseStructFields(m[1]!)
    if (malformed.length > 0) {
      unparsed++
      continue
    }
    for (const k of fields.keys()) {
      if (k !== 'atk' && k !== 'def' && k !== 'mult') {
        unparsed++
        break
      }
    }
    const atk = parseRonStringLiteral(fields.get('atk'))
    const def = parseRonStringLiteral(fields.get('def'))
    const mult = parseRonRational(fields.get('mult'))
    if (atk === null || def === null || mult === null || fields.size !== 3) {
      unparsed++
      continue
    }
    edges.push({ atk, def, mult })
  }
  return { edges, unparsed }
}

function extractStringListField(clean: string, field: string): { items: string[]; unparsed: number } {
  const re = new RegExp(`\\b${field}\\s*:\\s*\\[`)
  const m = re.exec(clean)
  if (!m) return { items: [], unparsed: 0 }
  const openIdx = m.index + m[0].length - 1
  const closeIdx = findBalancedEnd(clean, openIdx)
  if (closeIdx < 0) return { items: [], unparsed: 1 }
  const slice = clean.slice(openIdx, closeIdx + 1)
  const parsed = parseRonStringArray(slice)
  if (parsed) return { items: parsed, unparsed: 0 }
  const items: string[] = []
  let unparsed = 0
  for (const elem of splitTopLevelItems(slice.slice(1, -1))) {
    const s = parseRonStringLiteral(elem)
    if (s !== null) items.push(s)
    else unparsed++
  }
  return { items, unparsed: Math.max(1, unparsed) }
}

/** Parse a `rules.ron` document into structured TypeScript metadata (field-order independent). */
export function parseRulesRon(src: string): ParsedRuleset {
  const clean = stripRonComments(src)
  const topSpans = locateTopLevelStructSpans(clean)
  const readTopArraySlice = (field: string): string | null => {
    const sp = topSpans?.fields.get(field)
    if (sp) {
      const raw = clean.slice(sp.valStart, sp.valEnd)
      if (raw.startsWith('[') && findBalancedEnd(raw, 0) === raw.length - 1) {
        return raw.slice(1, -1)
      }
      return null
    }
    return null
  }

  const readStringList = (field: string): { items: string[]; unparsed: number } => {
    if (!topSpans) return extractStringListField(clean, field)
    const sp = topSpans.fields.get(field)
    if (!sp) return { items: [], unparsed: 0 }
    const raw = clean.slice(sp.valStart, sp.valEnd)
    const parsed = parseRonStringArray(raw)
    if (parsed) return { items: parsed, unparsed: 0 }
    if (raw.startsWith('[') && findBalancedEnd(raw, 0) === raw.length - 1) {
      const items: string[] = []
      let unparsed = 0
      for (const elem of splitTopLevelItems(raw.slice(1, -1))) {
        const s = parseRonStringLiteral(elem)
        if (s !== null) items.push(s)
        else unparsed++
      }
      return { items, unparsed: Math.max(1, unparsed) }
    }
    return { items: [], unparsed: 1 }
  }

  const stats = readStringList('stats').items
  const parsedTypes = readStringList('types')
  const types = parsedTypes.items
  const unparsedTypes = parsedTypes.unparsed
  const resources = readStringList('resources').items

  let type_chart: TypeChartEdge[] = []
  let unparsedChart = 0
  const chartInner = readTopArraySlice('type_chart')
  if (chartInner !== null) {
    const parsedChart = parseTypeChartBlock(chartInner)
    type_chart = parsedChart.edges
    unparsedChart = parsedChart.unparsed
  }

  const effects: ParsedRuleEffect[] = []
  const effInner = readTopArraySlice('effects')
  if (effInner !== null) {
    const inner = effInner
    const headRe = /\bEffect\s*\(/g
    let hm: RegExpExecArray | null
    while ((hm = headRe.exec(inner)) !== null) {
      const eOpen = hm.index + hm[0].length - 1
      const eClose = findBalancedEnd(inner, eOpen)
      if (eClose < 0) break
      const body = inner.slice(eOpen + 1, eClose)
      const idM = /\bid\s*:\s*"((?:[^"\\]|\\[\s\S])*)"/.exec(body)
      const id = (idM ? unescapeRonString(idM[1]!) : null) ?? ''
      const kind = /\bkind\s*:\s*([A-Za-z_]\w*)/.exec(body)?.[1] ?? ''
      const catM = /\bcategory\s*:\s*(?:Some\s*\(\s*)?"((?:[^"\\]|\\[\s\S])*)"/.exec(body)
      const catVal = catM ? unescapeRonString(catM[1]!) : null
      const powerM = /\bpower\s*:\s*(?:Some\s*\(\s*)?(\d+)/.exec(body)
      const accM = /\baccuracy\s*:\s*(?:Some\s*\(\s*)?(\d+)/.exec(body)
      const typeM = /\btype\s*:\s*(?:Some\s*\(\s*)?"((?:[^"\\]|\\[\s\S])*)"/.exec(body)
      const typeVal = typeM ? unescapeRonString(typeM[1]!) : null
      const hookEvents = [...body.matchAll(/\bHook\s*\([^(]*?\bon\s*:\s*"([^"]+)"/g)].map(x => x[1]!)
      effects.push({
        id,
        kind,
        ...(catVal ? { category: catVal } : {}),
        ...(powerM ? { power: Number(powerM[1]) } : {}),
        ...(accM ? { accuracy: Number(accM[1]) } : {}),
        ...(typeVal ? { type: typeVal } : {}),
        hookEvents,
      })
      headRe.lastIndex = eClose + 1
    }
  }

  return {
    stats,
    types,
    resources,
    type_chart,
    effects,
    ...(unparsedChart > 0 ? { unparsed_type_chart_entries: unparsedChart } : {}),
    ...(unparsedTypes > 0 ? { unparsed_type_entries: unparsedTypes } : {}),
  }
}

const VALID_SELECTORS = new Set(['Target', 'Foe', 'Host', 'Source'])
const VALID_FRACTION_OF = new Set(['MaxHp', 'CurHp', 'LastDamage'])
const VALID_HOOK_HOLDERS = new Set(['Attacker', 'Defender'])

const MIN_I64 = -9223372036854775808n
const MAX_I64 = 9223372036854775807n

function isRonIntInRange(raw: string | undefined, min: bigint, max: bigint): boolean {
  if (!raw) return false
  const t = raw.trim()
  if (!/^-?\d+$/.test(t)) return false
  try {
    const n = BigInt(t)
    return n >= min && n <= max
  } catch {
    return false
  }
}

function isCustomEventName(ev: string): boolean {
  const m = /^Custom\(\s*(\d+)\s*\)$/.exec(ev)
  if (!m) return false
  return isRonIntInRange(m[1], 0n, 65535n)
}

interface RulesVocabCtx {
  typeSet: Set<string>
  statSet: Set<string>
  resSet: Set<string>
  statusSet: Set<string>
}

function unwrapNamedOrUnnamedParen(
  raw: string,
  expectedName: string,
  allowUnnamed: boolean,
): { ok: true; body: string } | { ok: false } {
  const t = raw.trim()
  const re = allowUnnamed
    ? new RegExp(`^(?:${expectedName}\\s*)?\\(([\\s\\S]*)\\)$`)
    : new RegExp(`^${expectedName}\\s*\\(([\\s\\S]*)\\)$`)
  const m = re.exec(t)
  if (!m) return { ok: false }
  const open = t.indexOf('(')
  if (open < 0 || findBalancedEnd(t, open) !== t.length - 1) return { ok: false }
  return { ok: true, body: m[1]! }
}

function validateRonPredicate(raw: string, ctx: RulesVocabCtx, where: string, diags: string[]): void {
  const t = raw.trim()
  if (t === 'MoveTypeIsDefenderType' || t === 'TargetHasAnyStatus' || t === 'LevelGE') {
    return
  }
  const callM = /^([A-Za-z_]\w*)\s*\(([\s\S]*)\)$/.exec(t)
  if (!callM || findBalancedEnd(t, t.indexOf('(')) !== t.length - 1) {
    diags.push(`${where}: invalid Predicate \`${t.slice(0, 40)}\``)
    return
  }
  const name = callM[1]!
  const inner = callM[2]!.trim()
  switch (name) {
    case 'HasType': {
      const s = parseRonStringLiteral(inner)
      if (s === null) diags.push(`${where}: HasType(...) expects a string literal`)
      else if (!ctx.typeSet.has(s)) diags.push(`${where}: HasType references unknown type "${s}"`)
      return
    }
    case 'StatIs': {
      const s = parseRonStringLiteral(inner)
      if (s === null) diags.push(`${where}: StatIs(...) expects a string literal`)
      else if (!ctx.statSet.has(s)) diags.push(`${where}: StatIs references unknown stat "${s}"`)
      return
    }
    case 'HasVolatile': {
      if (parseRonStringLiteral(inner) === null) {
        diags.push(`${where}: HasVolatile(...) expects a string literal`)
      }
      return
    }
    case 'TargetHasStatus':
    case 'SourceHasStatus': {
      const s = parseRonStringLiteral(inner)
      if (s === null) diags.push(`${where}: ${name}(...) expects a string literal`)
      else if (!ctx.statusSet.has(s)) {
        diags.push(`${where}: ${name} references unknown Status effect "${s}"`)
      }
      return
    }
    case 'RelayIntLt': {
      if (!isRonIntInRange(inner, MIN_I64, MAX_I64)) {
        diags.push(`${where}: RelayIntLt(...) expects an i64 integer`)
      }
      return
    }
    case 'Not': {
      validateRonPredicate(inner, ctx, `${where} -> Not`, diags)
      return
    }
    case 'SelfHpBelow': {
      const pf = parseStructFields(inner)
      for (const bad of pf.malformed) diags.push(`${where}: SelfHpBelow malformed field \`${bad.slice(0, 32)}\``)
      for (const k of pf.fields.keys()) {
        if (k !== 'num' && k !== 'den') diags.push(`${where}: SelfHpBelow unknown field \`${k}\``)
      }
      if (!isRonIntInRange(pf.fields.get('num'), 0n, 4294967295n)) {
        diags.push(`${where}: SelfHpBelow requires u32 \`num\``)
      }
      if (!isRonIntInRange(pf.fields.get('den'), 0n, 4294967295n)) {
        diags.push(`${where}: SelfHpBelow requires u32 \`den\``)
      }
      return
    }
    case 'CounterGE':
    case 'CounterEQ': {
      const pf = parseStructFields(inner)
      for (const bad of pf.malformed) diags.push(`${where}: ${name} malformed field \`${bad.slice(0, 32)}\``)
      for (const k of pf.fields.keys()) {
        if (k !== 'key' && k !== 'value') diags.push(`${where}: ${name} unknown field \`${k}\``)
      }
      if (parseRonStringLiteral(pf.fields.get('key')) === null) {
        diags.push(`${where}: ${name} requires string \`key\``)
      }
      if (!isRonIntInRange(pf.fields.get('value'), -2147483648n, 2147483647n)) {
        diags.push(`${where}: ${name} requires i32 \`value\``)
      }
      return
    }
    default:
      diags.push(`${where}: unknown Predicate \`${name}\``)
  }
}

function validateRonPredicateList(raw: string, ctx: RulesVocabCtx, where: string, diags: string[]): void {
  const t = raw.trim()
  if (!t.startsWith('[') || findBalancedEnd(t, 0) !== t.length - 1) {
    diags.push(`${where} must be a list of predicates \`[...]\``)
    return
  }
  for (const item of splitTopLevelItems(t.slice(1, -1))) {
    validateRonPredicate(item, ctx, where, diags)
  }
}

function validateRonAmountSpec(raw: string, where: string, diags: string[]): void {
  const t = raw.trim()
  const callM = /^([A-Za-z_]\w*)\s*\(([\s\S]*)\)$/.exec(t)
  if (!callM || findBalancedEnd(t, t.indexOf('(')) !== t.length - 1) {
    diags.push(`${where}: invalid AmountSpec \`${t.slice(0, 40)}\``)
    return
  }
  const name = callM[1]!
  const inner = callM[2]!.trim()
  if (name === 'Const') {
    if (!isRonIntInRange(inner, 0n, 65535n)) {
      diags.push(`${where}: AmountSpec::Const expects a u16 integer`)
    }
  } else if (name === 'RngMask') {
    const pf = parseStructFields(inner)
    for (const bad of pf.malformed) diags.push(`${where}: RngMask malformed field \`${bad.slice(0, 32)}\``)
    for (const k of pf.fields.keys()) {
      if (k !== 'mask' && k !== 'plus') diags.push(`${where}: RngMask unknown field \`${k}\``)
    }
    if (!isRonIntInRange(pf.fields.get('mask'), 0n, 255n)) diags.push(`${where}: RngMask requires u8 \`mask\``)
    if (!isRonIntInRange(pf.fields.get('plus'), 0n, 255n)) diags.push(`${where}: RngMask requires u8 \`plus\``)
  } else if (name === 'RngRange') {
    const pf = parseStructFields(inner)
    for (const bad of pf.malformed) diags.push(`${where}: RngRange malformed field \`${bad.slice(0, 32)}\``)
    for (const k of pf.fields.keys()) {
      if (k !== 'lo' && k !== 'hi') diags.push(`${where}: RngRange unknown field \`${k}\``)
    }
    if (!isRonIntInRange(pf.fields.get('lo'), 0n, 65535n)) diags.push(`${where}: RngRange requires u16 \`lo\``)
    if (!isRonIntInRange(pf.fields.get('hi'), 0n, 65535n)) diags.push(`${where}: RngRange requires u16 \`hi\``)
  } else {
    diags.push(`${where}: unknown AmountSpec variant \`${name}\``)
  }
}

function validateRonDamageValue(raw: string, where: string, diags: string[]): void {
  const t = raw.trim()
  if (t === 'UserLevel') return
  const callM = /^([A-Za-z_]\w*)\s*\(([\s\S]*)\)$/.exec(t)
  if (!callM || findBalancedEnd(t, t.indexOf('(')) !== t.length - 1) {
    diags.push(`${where}: invalid DamageValue \`${t.slice(0, 40)}\``)
    return
  }
  const name = callM[1]!
  const inner = callM[2]!.trim()
  if (name === 'Const') {
    if (!isRonIntInRange(inner, 0n, 65535n)) {
      diags.push(`${where}: DamageValue::Const expects a u16 integer`)
    }
  } else if (name === 'RngScaledLevel') {
    const pf = parseStructFields(inner)
    for (const bad of pf.malformed) diags.push(`${where}: RngScaledLevel malformed field \`${bad.slice(0, 32)}\``)
    for (const k of pf.fields.keys()) {
      if (k !== 'num' && k !== 'den') diags.push(`${where}: RngScaledLevel unknown field \`${k}\``)
    }
    if (!isRonIntInRange(pf.fields.get('num'), 0n, 4294967295n)) diags.push(`${where}: RngScaledLevel requires u32 \`num\``)
    if (!isRonIntInRange(pf.fields.get('den'), 0n, 4294967295n)) diags.push(`${where}: RngScaledLevel requires u32 \`den\``)
  } else {
    diags.push(`${where}: unknown DamageValue variant \`${name}\``)
  }
}

function validateRonOpList(raw: string, ctx: RulesVocabCtx, where: string, diags: string[]): void {
  const t = raw.trim()
  if (!t.startsWith('[') || findBalancedEnd(t, 0) !== t.length - 1) {
    diags.push(`${where} must be a list of ops \`[...]\``)
    return
  }
  for (const item of splitTopLevelItems(t.slice(1, -1))) {
    validateRonOp(item, ctx, where, diags)
  }
}

function validateRonOp(raw: string, ctx: RulesVocabCtx, where: string, diags: string[]): void {
  const t = raw.trim()
  if (t === 'DealMoveDamage' || t === 'ApplyTypeChart') {
    return
  }
  const callM = /^([A-Za-z_]\w*)\s*\(([\s\S]*)\)$/.exec(t)
  if (!callM || findBalancedEnd(t, t.indexOf('(')) !== t.length - 1) {
    if (VALID_OPS.has(t)) {
      diags.push(`${where}: op \`${t}\` requires arguments \`${t}(...)\``)
    } else if (/^[A-Za-z_]\w*$/.test(t)) {
      diags.push(`${where}: unknown hook op "${t}"`)
    } else {
      diags.push(`${where}: invalid hook op \`${t.slice(0, 40)}\``)
    }
    return
  }
  const opName = callM[1]!
  const inner = callM[2]!.trim()
  if (!VALID_OPS.has(opName)) {
    diags.push(`${where}: unknown hook op "${opName}"`)
    return
  }
  if (opName === 'DealMoveDamage' || opName === 'ApplyTypeChart') {
    diags.push(`${where}: unit op \`${opName}\` takes no arguments`)
    return
  }
  if (opName === 'SetRelay' || opName === 'AddRelay') {
    if (!isRonIntInRange(inner, MIN_I64, MAX_I64)) {
      diags.push(`${where}: \`${opName}(...)\` expects a single i64 integer`)
    }
    return
  }

  const pf = parseStructFields(inner)
  const opCtx = `${where} -> ${opName}`
  for (const bad of pf.malformed) {
    diags.push(`${opCtx}: malformed field \`${bad.slice(0, 40)}\``)
  }
  const checkAllowed = (allowed: readonly string[]) => {
    const set = new Set(allowed)
    for (const k of pf.fields.keys()) {
      if (!set.has(k)) diags.push(`${opCtx}: unknown field \`${k}\``)
    }
  }
  const reqSelector = (field: string) => {
    const v = pf.fields.get(field)
    if (!v || !VALID_SELECTORS.has(v)) {
      diags.push(`${opCtx}: \`${field}\` must be Target, Foe, Host, or Source`)
    }
  }

  switch (opName) {
    case 'DamageFraction':
    case 'HealFraction': {
      checkAllowed(['num', 'den', 'of', 'target', 'unless'])
      if (!isRonIntInRange(pf.fields.get('num'), 0n, 4294967295n)) diags.push(`${opCtx}: requires u32 \`num\``)
      if (!isRonIntInRange(pf.fields.get('den'), 0n, 4294967295n)) diags.push(`${opCtx}: requires u32 \`den\``)
      reqSelector('target')
      const ofVal = pf.fields.get('of')
      if (ofVal !== undefined && !VALID_FRACTION_OF.has(ofVal)) {
        diags.push(`${opCtx}: \`of\` must be MaxHp, CurHp, or LastDamage`)
      }
      const unlessVal = pf.fields.get('unless')
      if (unlessVal !== undefined) {
        const opt = unwrapRonOption(unlessVal)
        if (!opt.isNone) validateRonPredicate(opt.inner, ctx, `${opCtx}.unless`, diags)
      }
      return
    }
    case 'InflictStatus': {
      checkAllowed(['status', 'target', 'amount'])
      const st = parseRonStringLiteral(pf.fields.get('status'))
      if (st === null) diags.push(`${opCtx}: requires string \`status\``)
      else if (!ctx.statusSet.has(st)) {
        diags.push(`${opCtx}: unknown status "${st}" (declare an Effect(id: "${st}", kind: Status, ...))`)
      }
      reqSelector('target')
      const amt = pf.fields.get('amount')
      if (amt !== undefined) validateRonAmountSpec(amt, `${opCtx}.amount`, diags)
      return
    }
    case 'InflictVolatile': {
      checkAllowed(['kind', 'target', 'amount'])
      if (parseRonStringLiteral(pf.fields.get('kind')) === null) {
        diags.push(`${opCtx}: requires string \`kind\``)
      }
      reqSelector('target')
      const amt = pf.fields.get('amount')
      if (amt !== undefined) validateRonAmountSpec(amt, `${opCtx}.amount`, diags)
      return
    }
    case 'Boost':
    case 'QueueTryBoost': {
      checkAllowed(['stat', 'stages', 'target'])
      const st = parseRonStringLiteral(pf.fields.get('stat'))
      if (st === null) diags.push(`${opCtx}: requires string \`stat\``)
      else if (!ctx.statSet.has(st)) {
        diags.push(`Boost references unknown stat "${st}" (not in stats: [${[...ctx.statSet].join(', ')}])`)
      }
      if (!isRonIntInRange(pf.fields.get('stages'), -128n, 127n)) {
        diags.push(`${opCtx}: requires i8 \`stages\` (-128..127)`)
      }
      reqSelector('target')
      return
    }
    case 'ScaleRelay': {
      checkAllowed(['num', 'den', 'when'])
      if (!isRonIntInRange(pf.fields.get('num'), 0n, 4294967295n)) diags.push(`${opCtx}: requires u32 \`num\``)
      if (!isRonIntInRange(pf.fields.get('den'), 0n, 4294967295n)) diags.push(`${opCtx}: requires u32 \`den\``)
      const w = pf.fields.get('when')
      if (w !== undefined) validateRonPredicateList(w, ctx, `${opCtx}.when`, diags)
      return
    }
    case 'ClampRelay': {
      checkAllowed(['lo', 'hi'])
      if (!isRonIntInRange(pf.fields.get('lo'), MIN_I64, MAX_I64)) diags.push(`${opCtx}: requires i64 \`lo\``)
      if (!isRonIntInRange(pf.fields.get('hi'), MIN_I64, MAX_I64)) diags.push(`${opCtx}: requires i64 \`hi\``)
      return
    }
    case 'VetoIf': {
      checkAllowed(['cond', 'silent'])
      const cond = pf.fields.get('cond')
      if (!cond) diags.push(`${opCtx}: requires \`cond\``)
      else validateRonPredicate(cond, ctx, `${opCtx}.cond`, diags)
      const silent = pf.fields.get('silent')
      if (silent !== undefined && silent !== 'true' && silent !== 'false') {
        diags.push(`${opCtx}: \`silent\` must be true or false`)
      }
      return
    }
    case 'PayResource': {
      checkAllowed(['resource', 'amount', 'target'])
      const r = parseRonStringLiteral(pf.fields.get('resource'))
      if (r === null) diags.push(`${opCtx}: requires string \`resource\``)
      else if (!ctx.resSet.has(r)) {
        diags.push(`resource "${r}" is not declared in resources: [${[...ctx.resSet].join(', ')}]`)
      }
      if (!isRonIntInRange(pf.fields.get('amount'), 0n, 65535n)) {
        diags.push(`${opCtx}: requires u16 \`amount\``)
      }
      reqSelector('target')
      return
    }
    case 'SetHp': {
      checkAllowed(['target', 'value', 'when'])
      reqSelector('target')
      if (!isRonIntInRange(pf.fields.get('value'), 0n, 65535n)) {
        diags.push(`${opCtx}: requires u16 \`value\``)
      }
      const w = pf.fields.get('when')
      if (w !== undefined) validateRonPredicateList(w, ctx, `${opCtx}.when`, diags)
      return
    }
    case 'SetDamage': {
      checkAllowed(['value', 'of'])
      const val = pf.fields.get('value')
      if (!val) diags.push(`${opCtx}: requires \`value\``)
      else validateRonDamageValue(val, `${opCtx}.value`, diags)
      const ofVal = pf.fields.get('of')
      if (ofVal !== undefined && !VALID_SELECTORS.has(ofVal)) {
        diags.push(`${opCtx}: \`of\` must be Target, Foe, Host, or Source`)
      }
      return
    }
    case 'DamageCurrentHpFraction': {
      checkAllowed(['num', 'den', 'target'])
      if (!isRonIntInRange(pf.fields.get('num'), 0n, 4294967295n)) diags.push(`${opCtx}: requires u32 \`num\``)
      if (!isRonIntInRange(pf.fields.get('den'), 0n, 4294967295n)) diags.push(`${opCtx}: requires u32 \`den\``)
      reqSelector('target')
      return
    }
    case 'RepeatHits': {
      checkAllowed(['count', 'target', 'final_hit'])
      const count = pf.fields.get('count')
      if (!count) {
        diags.push(`${opCtx}: requires \`count\``)
      } else if (count !== 'TwoToFive') {
        const fm = /^Fixed\s*\(([\s\S]*)\)$/.exec(count)
        if (!fm || findBalancedEnd(count, count.indexOf('(')) !== count.length - 1 || !isRonIntInRange(fm[1], 0n, 255n)) {
          diags.push(`${opCtx}: \`count\` must be Fixed(u8) or TwoToFive`)
        }
      }
      reqSelector('target')
      const fh = pf.fields.get('final_hit')
      if (fh !== undefined && fh !== 'None') {
        const onFinal = unwrapNamedOrUnnamedParen(fh, 'OnFinal', false)
        if (!onFinal.ok) {
          diags.push(`${opCtx}: \`final_hit\` must be None or OnFinal(chance: [num, den], ops: [...])`)
        } else {
          const ff = parseStructFields(onFinal.body)
          for (const bad of ff.malformed) diags.push(`${opCtx}.final_hit: malformed field \`${bad.slice(0, 32)}\``)
          for (const k of ff.fields.keys()) {
            if (k !== 'chance' && k !== 'ops') diags.push(`${opCtx}.final_hit: unknown field \`${k}\``)
          }
          const ch = parseRonRational(ff.fields.get('chance'))
          if (!ch || ch[1] <= 0) diags.push(`${opCtx}.final_hit: \`chance\` must be [num, den] with den > 0`)
          const opsVal = ff.fields.get('ops')
          if (!opsVal) diags.push(`${opCtx}.final_hit: requires \`ops: [...]\``)
          else validateRonOpList(opsVal, ctx, `${opCtx}.final_hit.ops`, diags)
        }
      }
      return
    }
    case 'RemoveStatus': {
      checkAllowed(['target'])
      reqSelector('target')
      return
    }
    case 'SetCounter': {
      checkAllowed(['target', 'key', 'value'])
      reqSelector('target')
      if (parseRonStringLiteral(pf.fields.get('key')) === null) diags.push(`${opCtx}: requires string \`key\``)
      if (!isRonIntInRange(pf.fields.get('value'), -2147483648n, 2147483647n)) {
        diags.push(`${opCtx}: requires i32 \`value\``)
      }
      return
    }
    case 'AddCounter': {
      checkAllowed(['target', 'key', 'delta'])
      reqSelector('target')
      if (parseRonStringLiteral(pf.fields.get('key')) === null) diags.push(`${opCtx}: requires string \`key\``)
      if (!isRonIntInRange(pf.fields.get('delta'), -2147483648n, 2147483647n)) {
        diags.push(`${opCtx}: requires i32 \`delta\``)
      }
      return
    }
  }
}

/**
 * Deterministically validate a `rules.ron` buffer against delimiter balance and
 * the `dotzuki-rules` closed vocabulary (types, stats, resources, events, kinds,
 * nested Cost/Hook records, predicates, and ops).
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

  const rulesetHead = /^\s*(?:#!\[[^\]]*\]\s*)*(?:Ruleset\s*)?\(/.exec(clean)
  if (!rulesetHead) {
    diags.push('top-level value must be `Ruleset(...)` or `(...)`')
    return diags
  }
  const rootOpen = rulesetHead[0].length - 1
  const rootClose = findBalancedEnd(clean, rootOpen)
  if (rootClose < 0 || clean.slice(rootClose + 1).trim().length > 0) {
    diags.push('unexpected trailing tokens after `Ruleset(...)`')
    return diags
  }

  // Validate top-level Ruleset(...) struct fields & value types strictly
  const ALLOWED_RULESET_FIELDS = new Set(['stats', 'types', 'resources', 'type_chart', 'effects'])
  const topParsed = parseStructFields(clean.slice(rootOpen + 1, rootClose))
  for (const bad of topParsed.malformed) {
    diags.push(`Ruleset: malformed field entry \`${bad.slice(0, 48)}\``)
  }
  for (const [key, val] of topParsed.fields.entries()) {
    if (!ALLOWED_RULESET_FIELDS.has(key)) {
      diags.push(`Ruleset: unknown field \`${key}\` (expected stats, types, resources, type_chart, or effects)`)
      continue
    }
    if (key === 'stats' || key === 'types' || key === 'resources') {
      if (parseRonStringArray(val) === null) {
        diags.push(`Ruleset.\`${key}\` must be a list of strings \`["..."]\`, got \`${val.slice(0, 32)}\``)
      }
    } else if (key === 'type_chart' || key === 'effects') {
      if (!val.startsWith('[') || findBalancedEnd(val, 0) !== val.length - 1) {
        diags.push(`Ruleset.\`${key}\` must be a list \`[...]\`, got \`${val.slice(0, 32)}\``)
      }
    }
  }
  if (diags.length > 0) return diags

  const parsed = parseRulesRon(src)
  if (parsed.unparsed_type_chart_entries && parsed.unparsed_type_chart_entries > 0) {
    diags.push(`type_chart contains ${parsed.unparsed_type_chart_entries} malformed entry(ies); expected \`(atk: "...", def: "...", mult: [num, den])\``)
  }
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

  // First pass over `effects: [...]`: collect declared `kind: Status` record ids
  // so forward-referenced status effects resolve regardless of declaration order.
  const statusSet = new Set<string>()
  const effectsRaw = topParsed.fields.get('effects')
  const effectEntries = effectsRaw ? splitTopLevelItems(effectsRaw.slice(1, -1)) : []
  for (const entry of effectEntries) {
    const unwrapped = unwrapNamedOrUnnamedParen(entry, 'Effect', true)
    if (!unwrapped.ok) continue
    const ef = parseStructFields(unwrapped.body)
    const id = parseRonStringLiteral(ef.fields.get('id'))
    const kind = ef.fields.get('kind')
    if (id && kind === 'Status') statusSet.add(id)
  }

  const vocabCtx: RulesVocabCtx = { typeSet, statSet, resSet, statusSet }

  // 3. Validate Effect(...), Cost(...), Hook(...), and Op records strictly
  const ALLOWED_EFFECT_FIELDS = new Set(['id', 'kind', 'category', 'power', 'type', 'accuracy', 'cost', 'hooks'])
  const ALLOWED_COST_FIELDS = new Set(['resource', 'amount'])
  const ALLOWED_HOOK_FIELDS = new Set(['holder', 'on', 'order', 'priority', 'chance', 'do'])

  for (const entry of effectEntries) {
    const unwrapped = unwrapNamedOrUnnamedParen(entry, 'Effect', true)
    if (!unwrapped.ok) {
      diags.push(`effects: expected \`Effect(...)\`, got \`${entry.slice(0, 40)}\``)
      continue
    }
    const ef = parseStructFields(unwrapped.body)
    for (const bad of ef.malformed) {
      diags.push(`Effect: malformed field \`${bad.slice(0, 40)}\``)
    }
    for (const ek of ef.fields.keys()) {
      if (!ALLOWED_EFFECT_FIELDS.has(ek)) {
        diags.push(`Effect: unknown field \`${ek}\``)
      }
    }

    const effId = parseRonStringLiteral(ef.fields.get('id'))
    if (!ef.fields.has('id') || effId === null || effId.length === 0) {
      diags.push('Effect record requires a non-empty string literal `id`')
    }
    const effLabel = effId ? `Effect "${effId}"` : 'Effect'

    const effKind = ef.fields.get('kind')
    if (!effKind) {
      diags.push(`${effLabel}: missing required field \`kind\``)
    } else if (!VALID_KINDS.has(effKind)) {
      diags.push(`${effLabel}: unknown kind "${effKind}" (expected Move, Status, Ability, Item, or Weather)`)
    }

    for (const strOptKey of ['category', 'type'] as const) {
      const rawVal = ef.fields.get(strOptKey)
      if (rawVal === undefined) continue
      const opt = unwrapRonOption(rawVal)
      if (!opt.isNone) {
        const parsedStr = parseRonStringLiteral(opt.inner)
        if (parsedStr === null) {
          diags.push(`${effLabel}.\`${strOptKey}\` must be a string literal or Some("...") / None`)
        } else if (strOptKey === 'type' && !typeSet.has(parsedStr)) {
          diags.push(`${effLabel}: move type "${parsedStr}" is not in types: [${parsed.types.join(', ')}]`)
        }
      }
    }

    for (const numOptKey of ['power', 'accuracy'] as const) {
      const rawVal = ef.fields.get(numOptKey)
      if (rawVal === undefined) continue
      const opt = unwrapRonOption(rawVal)
      if (!opt.isNone && !isRonIntInRange(opt.inner, 0n, 4294967295n)) {
        diags.push(`${effLabel}.\`${numOptKey}\` must be a u32 integer or Some(n) / None`)
      }
    }

    const costRaw = ef.fields.get('cost')
    if (costRaw !== undefined) {
      if (!costRaw.startsWith('[') || findBalancedEnd(costRaw, 0) !== costRaw.length - 1) {
        diags.push(`${effLabel}.\`cost\` must be a list \`[...]\``)
      } else {
        for (const costItem of splitTopLevelItems(costRaw.slice(1, -1))) {
          const cu = unwrapNamedOrUnnamedParen(costItem, 'Cost', true)
          if (!cu.ok) {
            diags.push(`${effLabel}.cost: expected \`Cost(resource: "...", amount: n)\`, got \`${costItem.slice(0, 40)}\``)
            continue
          }
          const cf = parseStructFields(cu.body)
          for (const bad of cf.malformed) {
            diags.push(`${effLabel}.cost: malformed field \`${bad.slice(0, 40)}\``)
          }
          for (const ck of cf.fields.keys()) {
            if (!ALLOWED_COST_FIELDS.has(ck)) {
              diags.push(`${effLabel}.cost: unknown field \`${ck}\``)
            }
          }
          const resName = parseRonStringLiteral(cf.fields.get('resource'))
          if (!cf.fields.has('resource') || resName === null) {
            diags.push(`${effLabel}.cost: Cost(...) requires string literal \`resource\``)
          } else if (!resSet.has(resName)) {
            diags.push(`${effLabel}.cost: resource "${resName}" is not declared in resources: [${parsed.resources.join(', ')}]`)
          }
          if (!cf.fields.has('amount') || !isRonIntInRange(cf.fields.get('amount'), 0n, 65535n)) {
            diags.push(`${effLabel}.cost: Cost(...) requires u16 integer \`amount\``)
          }
        }
      }
    }

    const hooksRaw = ef.fields.get('hooks')
    if (hooksRaw !== undefined) {
      if (!hooksRaw.startsWith('[') || findBalancedEnd(hooksRaw, 0) !== hooksRaw.length - 1) {
        diags.push(`${effLabel}.\`hooks\` must be a list \`[...]\``)
      } else {
        let hookIdx = 0
        for (const hookItem of splitTopLevelItems(hooksRaw.slice(1, -1))) {
          const hookWhere = `${effLabel}.hooks[${hookIdx++}]`
          const hu = unwrapNamedOrUnnamedParen(hookItem, 'Hook', true)
          if (!hu.ok) {
            diags.push(`${hookWhere}: expected \`Hook(...)\`, got \`${hookItem.slice(0, 40)}\``)
            continue
          }
          const hf = parseStructFields(hu.body)
          for (const bad of hf.malformed) {
            diags.push(`${hookWhere}: malformed field \`${bad.slice(0, 40)}\``)
          }
          for (const hk of hf.fields.keys()) {
            if (!ALLOWED_HOOK_FIELDS.has(hk)) {
              diags.push(`${hookWhere}: unknown field \`${hk}\``)
            }
          }

          const onStr = parseRonStringLiteral(hf.fields.get('on'))
          if (!hf.fields.has('on') || onStr === null) {
            diags.push(`${hookWhere}: Hook(...) requires string literal \`on\` event`)
          } else if (!VALID_EVENTS.has(onStr) && !isCustomEventName(onStr)) {
            diags.push(`${hookWhere}: unknown Hook event "${onStr}"`)
          }

          const holderVal = hf.fields.get('holder')
          if (holderVal !== undefined && !VALID_HOOK_HOLDERS.has(holderVal)) {
            diags.push(`${hookWhere}: \`holder\` must be Attacker or Defender`)
          }

          const orderVal = hf.fields.get('order')
          if (orderVal !== undefined && !isRonIntInRange(orderVal, 0n, 4294967295n)) {
            diags.push(`${hookWhere}: \`order\` must be a u32 integer`)
          }

          const prioVal = hf.fields.get('priority')
          if (prioVal !== undefined && !isRonIntInRange(prioVal, -2147483648n, 2147483647n)) {
            diags.push(`${hookWhere}: \`priority\` must be an i32 integer`)
          }

          const chanceVal = hf.fields.get('chance')
          if (chanceVal !== undefined) {
            const opt = unwrapRonOption(chanceVal)
            if (!opt.isNone) {
              const rat = parseRonRational(opt.inner)
              if (!rat || rat[1] <= 0) {
                diags.push(`${hookWhere}: \`chance\` must be \`[num, den]\` with den > 0 (or None)`)
              }
            }
          }

          const doVal = hf.fields.get('do')
          if (doVal !== undefined) {
            validateRonOpList(doVal, vocabCtx, `${hookWhere}.do`, diags)
          }
        }
      }
    }
  }

  return diags
}

/**
 * Validate a `rules.ron` buffer using both the deterministic structural/vocabulary
 * checker AND — whenever the `dotzuki` CLI binary is built/bundled — the actual
 * Rust `dotzuki-rules` runtime deserializer (`dotzuki check --rules-only`).
 */
export function validateRulesRonWithRuntime(src: string): string[] {
  const cli = findDotzukiCli()
  if (!cli) return validateRulesRonText(src)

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
    if (res.error) return validateRulesRonText(src)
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

interface ArrayElemSpan {
  tokenStart: number
  tokenEnd: number
  commaIdx: number | null
}

interface SpanEdit {
  start: number
  end: number
  text: string
  order?: number
}

function hasRonComment(src: string, clean: string, start: number, end: number): boolean {
  return src.slice(start, end) !== clean.slice(start, end)
}

function locateArrayElemSpans(clean: string, openBracket: number, closeBracket: number): ArrayElemSpan[] {
  const out: ArrayElemSpan[] = []
  let depth = 0
  let inStr = false
  let segStart = openBracket + 1

  const recordSeg = (start: number, end: number, commaIdx: number | null) => {
    let ts = start
    while (ts < end && /\s/.test(clean[ts]!)) ts++
    let te = end
    while (te > ts && /\s/.test(clean[te - 1]!)) te--
    if (ts < te) {
      out.push({ tokenStart: ts, tokenEnd: te, commaIdx })
    }
  }

  for (let i = openBracket + 1; i < closeBracket; i++) {
    const c = clean[i]!
    if (inStr) {
      if (c === '\\') i++
      else if (c === '"') inStr = false
      continue
    }
    if (c === '"') { inStr = true; continue }
    if (c === '(' || c === '[' || c === '{') depth++
    else if (c === ')' || c === ']' || c === '}') depth--
    else if (c === ',' && depth === 0) {
      recordSeg(segStart, i, i)
      segStart = i + 1
    }
  }
  recordSeg(segStart, closeBracket, null)
  return out
}

function computeElemRemovalRange(
  src: string,
  clean: string,
  openBracket: number,
  closeBracket: number,
  elem: ArrayElemSpan,
  prevElem: ArrayElemSpan | null,
): { start: number; end: number; hasAttachedComment: boolean } {
  const rawEnd = elem.commaIdx !== null ? elem.commaIdx + 1 : elem.tokenEnd
  const hasInternal = hasRonComment(src, clean, elem.tokenStart, rawEnd)

  let lineEnd = rawEnd
  while (lineEnd < closeBracket && src[lineEnd] !== '\n') lineEnd++
  const noOtherTokenOnLine = clean.slice(rawEnd, lineEnd).trim() === ''
  const hasTrailingSameLine = noOtherTokenOnLine && hasRonComment(src, clean, rawEnd, lineEnd)
  const hasAttachedComment = hasInternal || hasTrailingSameLine

  let ls = elem.tokenStart
  while (ls > openBracket + 1 && (src[ls - 1] === ' ' || src[ls - 1] === '\t')) ls--
  const startsOwnLine = ls > openBracket && src[ls - 1] === '\n'

  if (startsOwnLine) {
    let re = rawEnd
    while (re < closeBracket && (src[re] === ' ' || src[re] === '\t')) re++
    if (re < closeBracket && src[re] === '\n') {
      return { start: ls, end: re + 1, hasAttachedComment }
    }
    if (re + 1 < closeBracket && src[re] === '\r' && src[re + 1] === '\n') {
      return { start: ls, end: re + 2, hasAttachedComment }
    }
    return { start: ls, end: rawEnd, hasAttachedComment }
  }

  if (elem.commaIdx !== null) {
    let re = rawEnd
    while (re < closeBracket && (src[re] === ' ' || src[re] === '\t')) re++
    return { start: elem.tokenStart, end: re, hasAttachedComment }
  }

  if (
    prevElem &&
    prevElem.commaIdx !== null &&
    !hasRonComment(src, clean, prevElem.commaIdx + 1, elem.tokenStart) &&
    !src.slice(prevElem.commaIdx + 1, elem.tokenStart).includes('\n')
  ) {
    return { start: prevElem.commaIdx, end: elem.tokenEnd, hasAttachedComment }
  }
  return { start: elem.tokenStart, end: rawEnd, hasAttachedComment }
}

function appendItemsToCommentedArray(
  src: string,
  openBracket: number,
  closeBracket: number,
  survivingSpans: ArrayElemSpan[],
  formattedItems: string[],
  edits: SpanEdit[],
): void {
  if (formattedItems.length === 0) return
  const isMultiLine = src.slice(openBracket, closeBracket + 1).includes('\n')
  const lastSurviving = survivingSpans.length > 0 ? survivingSpans[survivingSpans.length - 1]! : null
  if (lastSurviving && lastSurviving.commaIdx === null) {
    edits.push({ start: lastSurviving.tokenEnd, end: lastSurviving.tokenEnd, text: ',', order: 0 })
  }

  if (isMultiLine) {
    let closeLineStart = closeBracket
    while (closeLineStart > openBracket + 1 && (src[closeLineStart - 1] === ' ' || src[closeLineStart - 1] === '\t')) {
      closeLineStart--
    }
    const closeIndent = src.slice(closeLineStart, closeBracket)
    let elemIndent = `${closeIndent}    `
    for (const sp of survivingSpans) {
      let ls = sp.tokenStart
      while (ls > openBracket + 1 && (src[ls - 1] === ' ' || src[ls - 1] === '\t')) ls--
      if (ls > openBracket && src[ls - 1] === '\n') {
        elemIndent = src.slice(ls, sp.tokenStart)
        break
      }
    }
    const block = formattedItems.map(it => `${elemIndent}${it},`).join('\n')
    if (closeLineStart > openBracket && src[closeLineStart - 1] === '\n') {
      edits.push({ start: closeLineStart, end: closeLineStart, text: `${block}\n`, order: 1 })
    } else {
      edits.push({ start: closeBracket, end: closeBracket, text: `\n${block}\n${closeIndent}`, order: 1 })
    }
    return
  }

  const joined = formattedItems.join(', ')
  const needsLeadSpace = closeBracket > openBracket + 1 && !/[\s[]/.test(src[closeBracket - 1]!)
  edits.push({
    start: closeBracket,
    end: closeBracket,
    text: `${needsLeadSpace ? ' ' : ''}${joined}`,
    order: 1,
  })
}

function applySpanEdits(src: string, edits: SpanEdit[]): string {
  if (edits.length === 0) return src
  const sorted = [...edits].sort((a, b) => (b.start - a.start) || ((b.order ?? 0) - (a.order ?? 0)))
  let out = src
  for (const ed of sorted) {
    out = out.slice(0, ed.start) + ed.text + out.slice(ed.end)
  }
  return out
}

function locateChartEntryMultSpan(
  clean: string,
  sp: ArrayElemSpan,
): { atk: string; def: string; mult: [number, number]; multStart: number; multEnd: number } | null {
  const relParen = clean.slice(sp.tokenStart, sp.tokenEnd).indexOf('(')
  if (relParen < 0 || clean[sp.tokenEnd - 1] !== ')') return null
  const parenOpen = sp.tokenStart + relParen
  const parenClose = sp.tokenEnd - 1
  const fieldSpans = locateArrayElemSpans(clean, parenOpen, parenClose)
  let atk: string | null = null
  let def: string | null = null
  let mult: [number, number] | null = null
  let multStart = -1
  let multEnd = -1
  for (const fs of fieldSpans) {
    const piece = clean.slice(fs.tokenStart, fs.tokenEnd)
    const m = /^([A-Za-z_]\w*)\s*:\s*/.exec(piece)
    if (!m) return null
    const key = m[1]!
    const vs = fs.tokenStart + m[0].length
    const ve = fs.tokenEnd
    const valRaw = clean.slice(vs, ve)
    if (key === 'atk') atk = parseRonStringLiteral(valRaw)
    else if (key === 'def') def = parseRonStringLiteral(valRaw)
    else if (key === 'mult') {
      mult = parseRonRational(valRaw)
      multStart = vs
      multEnd = ve
    } else return null
  }
  if (atk === null || def === null || mult === null || multStart < 0) return null
  return { atk, def, mult, multStart, multEnd }
}

function patchTypesInRon(src: string, types: string[], formattedTypes: string): string | null {
  const clean = stripRonComments(src)
  const spans = locateTopLevelStructSpans(clean)
  const hit = spans?.fields.get('types')
  if (!hit) return null

  const openBracket = hit.valStart
  const closeBracket = hit.valEnd - 1
  const formattedTypesArray = `[${types.map(t => JSON.stringify(t)).join(', ')}]`
  if (clean[openBracket] !== '[' || clean[closeBracket] !== ']') {
    return src.slice(0, hit.valStart) + formattedTypesArray + src.slice(hit.valEnd)
  }

  const elemSpans = locateArrayElemSpans(clean, openBracket, closeBracket)
  const existingTypes = elemSpans.map(sp => parseRonStringLiteral(clean.slice(sp.tokenStart, sp.tokenEnd)) ?? '')
  if (existingTypes.length === types.length && existingTypes.every((t, i) => t === types[i])) {
    return src
  }

  if (!hasRonComment(src, clean, openBracket, closeBracket + 1)) {
    return src.slice(0, hit.valStart) + formattedTypesArray + src.slice(hit.valEnd)
  }

  // In-place token swap when element count is identical and no token span contains internal comments.
  if (elemSpans.length === types.length) {
    const edits: SpanEdit[] = []
    for (let i = 0; i < elemSpans.length; i++) {
      if (existingTypes[i] === types[i]) continue
      const sp = elemSpans[i]!
      if (hasRonComment(src, clean, sp.tokenStart, sp.tokenEnd)) {
        throw new Error(
          'Refusing to overwrite comment inside types: [...] — edit types in the Raw RON editor.',
        )
      }
      edits.push({ start: sp.tokenStart, end: sp.tokenEnd, text: JSON.stringify(types[i]!) })
    }
    return applySpanEdits(src, edits)
  }

  // Match surviving existing types as an order-preserving subsequence of `types`.
  const desiredSet = new Set(types)
  const survivingIndices: number[] = []
  const deletedIndices: number[] = []
  for (let i = 0; i < existingTypes.length; i++) {
    if (desiredSet.has(existingTypes[i]!)) survivingIndices.push(i)
    else deletedIndices.push(i)
  }

  // Verify surviving existing types keep their relative order in `types` and locate insertions.
  let cursor = 0
  const matchedDesiredIndices: number[] = []
  for (const survIdx of survivingIndices) {
    const targetName = existingTypes[survIdx]!
    let found = -1
    for (let j = cursor; j < types.length; j++) {
      if (types[j] === targetName) {
        found = j
        break
      }
    }
    if (found < 0) {
      throw new Error(
        'Refusing to reorder commented entries in types: [...] — edit types in the Raw RON editor so comments stay aligned.',
      )
    }
    matchedDesiredIndices.push(found)
    cursor = found + 1
  }

  const edits: SpanEdit[] = []
  for (const delIdx of deletedIndices) {
    const prev = delIdx > 0 ? elemSpans[delIdx - 1]! : null
    const rem = computeElemRemovalRange(src, clean, openBracket, closeBracket, elemSpans[delIdx]!, prev)
    if (rem.hasAttachedComment) {
      throw new Error(
        'Refusing to remove commented entry from types: [...] — update or remove its comment in the Raw RON editor first.',
      )
    }
    edits.push({ start: rem.start, end: rem.end, text: '' })
  }

  // Insert any mid-list additions right before the surviving element they precede.
  let prevDesiredIdx = -1
  for (let k = 0; k < survivingIndices.length; k++) {
    const desiredIdx = matchedDesiredIndices[k]!
    if (desiredIdx > prevDesiredIdx + 1) {
      const midItems = types.slice(prevDesiredIdx + 1, desiredIdx).map(t => `${JSON.stringify(t)}, `)
      const anchor = elemSpans[survivingIndices[k]!]!.tokenStart
      edits.push({ start: anchor, end: anchor, text: midItems.join('') })
    }
    prevDesiredIdx = desiredIdx
  }

  // Append trailing additions before `]`.
  const trailingNew = types.slice(prevDesiredIdx + 1).map(t => JSON.stringify(t))
  const survivingSpans = survivingIndices.map(i => elemSpans[i]!)
  appendItemsToCommentedArray(src, openBracket, closeBracket, survivingSpans, trailingNew, edits)
  return applySpanEdits(src, edits)
}

function patchTypeChartInRon(
  src: string,
  types: string[],
  nonNeutral: TypeChartEdge[],
  formattedChart: string,
  maxAtk: number,
  maxDef: number,
): string | null {
  const clean = stripRonComments(src)
  const spans = locateTopLevelStructSpans(clean)
  const hit = spans?.fields.get('type_chart')
  if (!hit) return null

  const openBracket = hit.valStart
  const closeBracket = hit.valEnd - 1
  const formattedChartArray = formattedChart.replace(/^type_chart:\s*/, '')
  if (
    clean[openBracket] !== '[' ||
    clean[closeBracket] !== ']' ||
    !hasRonComment(src, clean, openBracket, closeBracket + 1)
  ) {
    return src.slice(0, hit.valStart) + formattedChartArray + src.slice(hit.valEnd)
  }

  const elemSpans = locateArrayElemSpans(clean, openBracket, closeBracket)
  const pairKey = (atk: string, def: string) => `${JSON.stringify(atk)}=>${JSON.stringify(def)}`
  const desiredMap = new Map<string, TypeChartEdge>()
  for (const e of nonNeutral) {
    desiredMap.set(pairKey(e.atk, e.def), e)
  }
  const validTypeSet = new Set(types)
  const matchedKeys = new Set<string>()
  const survivingSpans: ArrayElemSpan[] = []
  const edits: SpanEdit[] = []

  for (let i = 0; i < elemSpans.length; i++) {
    const sp = elemSpans[i]!
    const parsedEntry = locateChartEntryMultSpan(clean, sp)
    if (!parsedEntry) {
      throw new Error(
        'Refusing to rewrite type_chart: existing rules.ron has an unparseable type_chart entry. Fix the RON syntax first.',
      )
    }
    const key = pairKey(parsedEntry.atk, parsedEntry.def)
    const desired = !matchedKeys.has(key) ? desiredMap.get(key) : undefined
    if (desired) {
      matchedKeys.add(key)
      survivingSpans.push(sp)
      if (desired.mult[0] !== parsedEntry.mult[0] || desired.mult[1] !== parsedEntry.mult[1]) {
        if (hasRonComment(src, clean, parsedEntry.multStart, parsedEntry.multEnd)) {
          throw new Error(
            'Refusing to overwrite comment inside mult: [...] — edit this matchup in the Raw RON editor.',
          )
        }
        edits.push({
          start: parsedEntry.multStart,
          end: parsedEntry.multEnd,
          text: `[${desired.mult[0]}, ${desired.mult[1]}]`,
        })
      }
      continue
    }

    const prev = i > 0 ? elemSpans[i - 1]! : null
    const rem = computeElemRemovalRange(src, clean, openBracket, closeBracket, sp, prev)
    if (!rem.hasAttachedComment) {
      edits.push({ start: rem.start, end: rem.end, text: '' })
      continue
    }

    // If this commented matchup was reset to neutral 1x while both types remain valid,
    // update its `mult` in place to `[1, 1]` so its annotation is preserved!
    if (
      !matchedKeys.has(key) &&
      validTypeSet.has(parsedEntry.atk) &&
      validTypeSet.has(parsedEntry.def)
    ) {
      if (hasRonComment(src, clean, parsedEntry.multStart, parsedEntry.multEnd)) {
        throw new Error(
          'Refusing to overwrite comment inside mult: [...] — edit this matchup in the Raw RON editor.',
        )
      }
      matchedKeys.add(key)
      survivingSpans.push(sp)
      if (parsedEntry.mult[0] !== 1 || parsedEntry.mult[1] !== 1) {
        edits.push({
          start: parsedEntry.multStart,
          end: parsedEntry.multEnd,
          text: '[1, 1]',
        })
      }
      continue
    }

    throw new Error(
      'Refusing to remove commented entry from type_chart: [...] — update or remove its comment in the Raw RON editor first.',
    )
  }

  const addedFormatted: string[] = []
  for (const [key, e] of desiredMap) {
    if (matchedKeys.has(key)) continue
    const a = (JSON.stringify(e.atk) + ',').padEnd(maxAtk + 2)
    const d = (JSON.stringify(e.def) + ',').padEnd(maxDef + 2)
    addedFormatted.push(`( atk: ${a} def: ${d} mult: [${e.mult[0]}, ${e.mult[1]}] )`)
  }
  appendItemsToCommentedArray(src, openBracket, closeBracket, survivingSpans, addedFormatted, edits)
  return applySpanEdits(src, edits)
}

/**
 * Rewrite `types: [...]` and `type_chart: [...]` inside an existing `rules.ron`
 * buffer while preserving comments (both outside and inside `types` / `type_chart`),
 * stats, resources, and `effects: [...]`. Throws rather than silently discarding
 * annotations when an edit would delete or reorder a commented entry.
 */
export function updateTypeChartInRon(
  existingRon: string,
  types: string[],
  edges: TypeChartEdge[],
): string {
  if (existingRon.trim()) {
    const existingParsed = parseRulesRon(existingRon)
    if (existingParsed.unparsed_type_entries && existingParsed.unparsed_type_entries > 0) {
      throw new Error(
        `Refusing to rewrite types: existing rules.ron has ${existingParsed.unparsed_type_entries} unparseable entry(ies) in types: [...]. Fix the RON syntax first.`,
      )
    }
    if (existingParsed.unparsed_type_chart_entries && existingParsed.unparsed_type_chart_entries > 0) {
      throw new Error(
        `Refusing to rewrite type_chart: existing rules.ron has ${existingParsed.unparsed_type_chart_entries} unparseable type_chart entry(ies). Fix the RON syntax first.`,
      )
    }
  }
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
  const insertFieldAtStructTop = (src: string, formattedField: string): string => {
    const clean = stripRonComments(src)
    const spans = locateTopLevelStructSpans(clean)
    if (!spans) {
      throw new Error('Cannot update type_chart: rules.ron must start with a top-level `Ruleset(...)` or `(...)` struct.')
    }
    const openParenIdx = spans.openParen
    return `${src.slice(0, openParenIdx + 1)}\n    ${formattedField},${src.slice(openParenIdx + 1)}`
  }

  const withTypes = patchTypesInRon(out, types, formattedTypes)
  if (withTypes !== null) {
    out = withTypes
  } else {
    out = insertFieldAtStructTop(out, formattedTypes)
  }

  const withChart = patchTypeChartInRon(out, types, nonNeutral, formattedChart, maxAtk, maxDef)
  if (withChart !== null) {
    out = withChart
  } else {
    out = insertFieldAtStructTop(out, formattedChart)
  }
  return out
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
      const rawFile = typeof (r as any)._file === 'string' ? (r as any)._file : ''
      const fileStem = rawFile.endsWith('.json') ? rawFile.slice(0, -5) : ''
      const fieldId = r[idField] !== undefined && r[idField] !== null ? String(r[idField]) : ''
      const rid = cfg.battle && fileStem ? fileStem : (fieldId || fileStem)
      if (cfg.battle && fileStem && fieldId && fieldId !== fileStem) {
        warnings.push(
          `table '${t.id}' file ${rawFile}: '${idField}' is '${fieldId}' but filename stem is '${fileStem}' (runtime resolves by filename stem)`,
        )
      }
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
    const rawObj = project.readMapSidecarOrNull(m)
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
  seed?: string | number
  level?: number
  party?: string[]
  skills?: string[]
}

const U64_MAX = 0xffff_ffff_ffff_ffffn

/**
 * Normalize a 64-bit unsigned PRNG seed to its exact base-10 string without
 * routing decimal/hex strings through IEEE-754 `Number`. Rejects unsafe JS
 * numbers (`> Number.MAX_SAFE_INTEGER`) so rounded seeds fail loudly instead
 * of silently replaying a different PRNG stream.
 */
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

/**
 * Quote raw unquoted integer `"seed": <digits>` tokens inside JSON text before
 * `JSON.parse` so 64-bit integers beyond `Number.MAX_SAFE_INTEGER` are never
 * rounded by V8's JSON parser.
 */
export function preserveJson64BitSeeds(rawJson: string): string {
  let out = ''
  let i = 0
  const n = rawJson.length
  const containers: Array<'{' | '['> = []
  let expectingObjectKey = false

  while (i < n) {
    const ch = rawJson[i]!
    if (ch === '{') {
      containers.push('{')
      expectingObjectKey = true
      out += ch
      i++
      continue
    }
    if (ch === '[') {
      containers.push('[')
      expectingObjectKey = false
      out += ch
      i++
      continue
    }
    if (ch === '}' || ch === ']') {
      containers.pop()
      expectingObjectKey = false
      out += ch
      i++
      continue
    }
    if (ch === ',') {
      expectingObjectKey = containers[containers.length - 1] === '{'
      out += ch
      i++
      continue
    }
    if (ch === ':') {
      expectingObjectKey = false
      out += ch
      i++
      continue
    }
    if (ch === '"') {
      const isTopLevelKey =
        containers.length === 1 &&
        containers[0] === '{' &&
        expectingObjectKey
      const start = i
      i++
      while (i < n) {
        if (rawJson[i] === '\\') {
          i += 2
          continue
        }
        if (rawJson[i] === '"') {
          i++
          break
        }
        i++
      }
      const lit = rawJson.slice(start, i)
      out += lit
      if (isTopLevelKey && lit === '"seed"') {
        let j = i
        while (j < n && (rawJson[j] === ' ' || rawJson[j] === '\t' || rawJson[j] === '\r' || rawJson[j] === '\n')) {
          j++
        }
        if (rawJson[j] === ':') {
          expectingObjectKey = false
          j++
          while (j < n && (rawJson[j] === ' ' || rawJson[j] === '\t' || rawJson[j] === '\r' || rawJson[j] === '\n')) {
            j++
          }
          const numStart = j
          while (j < n && rawJson[j]! >= '0' && rawJson[j]! <= '9') {
            j++
          }
          const nextCh = rawJson[j]
          const isPureInt =
            j > numStart &&
            nextCh !== '.' &&
            nextCh !== 'e' &&
            nextCh !== 'E'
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
  if (!/^\+?\d+$/.test(raw)) {
    throw badPlaytestStep(`invalid ${label} in '${token}'`)
  }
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
  if (count === 0) {
    throw badPlaytestStep('empty button specification')
  }
}

/**
 * Parse a playtest step DSL specification (`frames:N`, `press:BTN[:SETTLE]`,
 * `hold:BTN:N`, `move:DIR:TILES`, `auto_advance:N[:CADENCE]`) and enforce the
 * aggregate frame budget (`MAX_PLAYTEST_FRAMES` = 36,000) before spawning the CLI,
 * matching `dotzuki-cli/src/mcp.rs::validate_playtest_step_budget`.
 */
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
      if (parts.length !== 2) {
        throw badPlaytestStep(`expected 'frames:<N>', got '${token}'`)
      }
      stepCost = parsePlaytestStepU32(parts[1]!, 'frame count', token)
    } else if (kind === 'press' || kind === 'tap') {
      if (parts.length < 2 || parts.length > 3) {
        throw badPlaytestStep(`expected 'press:<Button>[:<settle_frames>]', got '${token}'`)
      }
      validatePlaytestButtonChord(parts[1]!)
      const settle =
        parts.length === 3 ? parsePlaytestStepU32(parts[2]!, 'settle frames', token) : 1
      stepCost = 1 + settle
    } else if (kind === 'hold') {
      if (parts.length !== 3) {
        throw badPlaytestStep(`expected 'hold:<Button>:<frames>', got '${token}'`)
      }
      validatePlaytestButtonChord(parts[1]!)
      stepCost = parsePlaytestStepU32(parts[2]!, 'frame count', token)
    } else if (kind === 'move' || kind === 'walk') {
      if (parts.length !== 3) {
        throw badPlaytestStep(`expected 'move:<Direction>:<tiles>', got '${token}'`)
      }
      validatePlaytestButtonChord(parts[1]!)
      const tiles = parsePlaytestStepU32(parts[2]!, 'tile count', token)
      stepCost = tiles
    } else if (kind === 'auto_advance' || kind === 'auto') {
      if (parts.length < 2 || parts.length > 3) {
        throw badPlaytestStep(`expected 'auto_advance:<frames>[:<cadence>]', got '${token}'`)
      }
      const frames = parsePlaytestStepU32(parts[1]!, 'frame count', token)
      if (parts.length === 3) {
        parsePlaytestStepU32(parts[2]!, 'cadence', token)
      }
      stepCost = frames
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
