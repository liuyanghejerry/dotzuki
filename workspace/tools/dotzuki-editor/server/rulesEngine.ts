// ───────────────────────────────────────────────────────────────────────────
// rulesEngine.ts — Declarative Battle Rules (`rules.ron`) WASM bridge
// (powered by `dotzuki-rules` via `dotzuki-web/pkg-node`), comment-preserving
// type-chart matrix updater, and CLI bridge (`dotzuki check` & `dotzuki simulate`).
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

// ── In-process `dotzuki-web` Node WASM bridge (`dotzuki-rules` SSOT) ────────

const EDITOR_ROOT = process.env.DOTZUKI_EDITOR_ROOT
  ? path.resolve(process.env.DOTZUKI_EDITOR_ROOT)
  : path.resolve(fileURLToPath(import.meta.url), '..', '..')

interface WasmRulesBridge {
  parse_rules_ron(source: string): string
  validate_rules_ron(source: string): string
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
 * out-of-range escape. Used by the comment-preserving matrix span patcher.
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

function parseRonStringLiteral(raw: string | undefined): string | null {
  if (!raw) return null
  const t = raw.trim()
  const rawMatch = /^r(#*)"([\s\S]*)"\1$/.exec(t)
  if (rawMatch) return rawMatch[2]!
  const m = /^"((?:[^"\\]|\\[\s\S])*)"$/.exec(t)
  return m ? unescapeRonString(m[1]!) : null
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

function extractSpanFallbackRuleset(src: string): ParsedRuleset {
  const clean = stripRonComments(src)
  const topSpans = locateTopLevelStructSpans(clean)
  if (!topSpans) {
    return emptyParsedRuleset({ unparsed_type_entries: 1 })
  }
  const readList = (field: string): { items: string[]; unparsed: number } => {
    const sp = topSpans.fields.get(field)
    if (!sp) return { items: [], unparsed: 0 }
    const raw = clean.slice(sp.valStart, sp.valEnd)
    if (!raw.startsWith('[') || findBalancedEnd(raw, 0) !== raw.length - 1) {
      return { items: [], unparsed: 1 }
    }
    const items: string[] = []
    let unparsed = 0
    for (const elem of splitTopLevelItems(raw.slice(1, -1))) {
      const s = parseRonStringLiteral(elem)
      if (s !== null) items.push(s)
      else unparsed++
    }
    return { items, unparsed }
  }
  const types = readList('types')
  const chartSp = topSpans.fields.get('type_chart')
  const type_chart: TypeChartEdge[] = []
  let unparsedChart = 0
  if (chartSp) {
    const raw = clean.slice(chartSp.valStart, chartSp.valEnd)
    if (raw.startsWith('[') && findBalancedEnd(raw, 0) === raw.length - 1) {
      const elemSpans = locateArrayElemSpans(clean, chartSp.valStart, chartSp.valEnd - 1)
      for (const sp of elemSpans) {
        const parsed = locateChartEntryMultSpan(clean, sp)
        if (parsed) type_chart.push({ atk: parsed.atk, def: parsed.def, mult: parsed.mult })
        else unparsedChart++
      }
    } else {
      unparsedChart = 1
    }
  }
  return {
    stats: readList('stats').items,
    types: types.items,
    resources: readList('resources').items,
    type_chart,
    effects: [],
    ...(unparsedChart > 0 ? { unparsed_type_chart_entries: unparsedChart } : {}),
    ...(types.unparsed > 0 ? { unparsed_type_entries: types.unparsed } : {}),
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
  if (wasm) {
    const res = JSON.parse(wasm.parse_rules_ron(src)) as WasmParseRulesResult
    if (res.parsed) {
      return res.parsed
    }
    // An Effect/Hook schema error rejects whole-struct RON deserialization; extract
    // top-level lists via span scanner so the Type Chart editor only reports type
    // corruption when `types` or `type_chart` is genuinely malformed.
    return extractSpanFallbackRuleset(src)
  }

  return extractSpanFallbackRuleset(src)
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
 * Validate a `rules.ron` buffer with the Rust `dotzuki-rules` runtime compiler
 * (in-process `dotzuki-web/pkg-node` WASM first, CLI `dotzuki check --rules-only` fallback).
 */
export function validateRulesRonWithRuntime(src: string): string[] {
  return validateRulesRonText(src)
}

// ── Comment-preserving surgical `types` & `type_chart` span updater ─────────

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

function patchTypesInRon(src: string, types: string[]): string | null {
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

  const desiredSet = new Set(types)
  const survivingIndices: number[] = []
  const deletedIndices: number[] = []
  for (let i = 0; i < existingTypes.length; i++) {
    if (desiredSet.has(existingTypes[i]!)) survivingIndices.push(i)
    else deletedIndices.push(i)
  }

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
    const wasm = loadWasmRulesBridge()
    if (wasm) {
      const res = JSON.parse(wasm.parse_rules_ron(existingRon)) as WasmParseRulesResult
      if (!res.parsed) {
        throw new Error(
          `Refusing to rewrite rules.ron: existing file has unparseable RON syntax or schema (${res.diagnostics[0] ?? 'invalid RON'}). Fix the error in rules.ron first.`,
        )
      }
    } else {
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

  const withTypes = patchTypesInRon(out, types)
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

const SKIP_SCAN_DIRS = new Set(['.git', 'node_modules', 'target', 'dist', 'dist-electron'])
const MAX_WASM_CHECK_FILE_BYTES = 32 * 1024 * 1024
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
        if (rel !== '.dotzuki-editor.json' && !CHECK_RELEVANT_EXTS.has(ext)) {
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
