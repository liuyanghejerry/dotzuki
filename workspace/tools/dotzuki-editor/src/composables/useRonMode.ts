import { StreamLanguage, foldService, type StringStream } from '@codemirror/language'
import type { Text, EditorState } from '@codemirror/state'

const RON_STRUCTS = new Set(['Ruleset', 'Effect', 'Hook', 'Cost', 'OnFinal'])
const RON_KINDS = new Set(['Move', 'Status', 'Ability', 'Item', 'Weather', 'Physical', 'Special', 'Attacker', 'Defender'])
const RON_OPS = new Set([
  'DealMoveDamage', 'ApplyTypeChart', 'InflictStatus', 'InflictVolatile', 'PayResource',
  'DamageFraction', 'HealFraction', 'Boost', 'VetoIf', 'ScaleRelay', 'SetRelay',
  'AddRelay', 'ClampRelay', 'SetDamage', 'DamageCurrentHpFraction', 'SetHp',
  'RepeatHits', 'RemoveStatus', 'SetCounter', 'AddCounter', 'QueueTryBoost',
  'HasType', 'HasVolatile', 'StatIs', 'RelayIntLt', 'TargetHasStatus',
  'TargetHasAnyStatus', 'SourceHasStatus', 'MoveTypeIsDefenderType', 'LevelGE',
  'SelfHpBelow', 'CounterGE', 'CounterEQ', 'Not',
  'TwoToFive', 'Fixed', 'RngMask', 'RngRange',
])
const RON_SELECTORS = new Set([
  'Target', 'Source', 'Foe', 'Host', 'MaxHp', 'CurHp', 'LastDamage',
  'UserLevel', 'Const', 'RngScaledLevel',
])
const RON_FIELDS = new Set([
  'id', 'kind', 'category', 'power', 'type', 'accuracy', 'cost', 'hooks',
  'holder', 'on', 'order', 'priority', 'chance', 'do', 'stats', 'resources',
  'types', 'type_chart', 'effects', 'status', 'target', 'source', 'of',
  'stages', 'num', 'den', 'cond', 'when', 'unless', 'value', 'count',
  'final_hit', 'ops', 'resource', 'amount', 'atk', 'def', 'mult',
  'key', 'delta', 'lo', 'hi', 'mask', 'plus', 'silent',
])

export function ronLanguage() {
  return StreamLanguage.define({
    startState: () => ({}),
    token(stream: StringStream) {
      if (stream.match('//')) {
        stream.skipToEnd()
        return 'comment'
      }
      if (stream.match(/"(?:[^"\\]|\\.)*"/)) {
        return 'string'
      }
      if (stream.match(/-?\d+(\.\d+)?/)) {
        return 'number'
      }
      if (stream.match(/[{}()[\]]/)) {
        return 'bracket'
      }
      if (stream.match(/[:,]/)) {
        return 'operator'
      }
      if (stream.match(/[a-zA-Z_]\w*/)) {
        const word = stream.current()
        if (word === 'true' || word === 'false') return 'atom'
        if (RON_STRUCTS.has(word) || RON_KINDS.has(word)) return 'keyword'
        if (RON_OPS.has(word)) return 'def'
        if (RON_SELECTORS.has(word)) return 'atom'
        if (RON_FIELDS.has(word)) return 'propertyName'
        return 'variableName'
      }
      stream.next()
      return null
    },
  })
}

export function ronFold() {
  return foldService.of((state: EditorState, lineStart: number) => {
    const doc: Text = state.doc
    const line = doc.lineAt(lineStart)
    let open = -1
    let openChar = ''
    let closeChar = ''
    let str = false
    const t = line.text
    for (let i = 0; i < t.length; i++) {
      const c = t[i]
      if (str) {
        if (c === '\\') i++
        else if (c === '"') str = false
        continue
      }
      if (c === '"') { str = true; continue }
      if (c === '/' && t[i + 1] === '/') break
      if (c === '(' || c === '[') {
        open = i
        openChar = c
        closeChar = c === '(' ? ')' : ']'
      } else if ((c === ')' || c === ']') && c === closeChar) {
        open = -1
      }
    }
    if (open < 0) return null

    const from = line.from + open + 1
    let depth = 1
    let s = false
    for (let ln = line.number; ln <= doc.lines; ln++) {
      const l = doc.line(ln)
      const text = l.text
      for (let i = ln === line.number ? open + 1 : 0; i < text.length; i++) {
        const c = text[i]
        if (s) {
          if (c === '\\') i++
          else if (c === '"') s = false
          continue
        }
        if (c === '"') { s = true; continue }
        if (c === '/' && text[i + 1] === '/') break
        if (c === openChar) depth++
        else if (c === closeChar) {
          depth--
          if (depth === 0) {
            return ln > line.number ? { from, to: l.from + i } : null
          }
        }
      }
    }
    return null
  })
}
