import { StreamLanguage, foldService, type StringStream } from '@codemirror/language'
import type { Text, EditorState } from '@codemirror/state'

// Keywords for .scene Game DSL
const SCENE_KEYWORDS = new Set([
  'game_scene', 'return',
])

const SCENE_DIRECTIVES = new Set([
  '@import', '@storylines', '@storyline', '@trigger', '@speaker', '@say',
  '@choice', '@option', '@if', '@else', '@each', '@command',
  '@run', '@load', '@variables', '@ui', '@theme', '@style', '@atlas', '@t',
])

const SCENE_BUILTINS = new Set([
  'startBattle', 'startWildBattle', 'openShop', 'heal',
  'playMusic', 'playSound', 'stopMusic', 'fadeOutMusic', 'setMusicVolume', 'setSfxVolume',
  'warpTo', 'fadeScreen', 'delay', 'setPortrait', 'clearPortrait',
  'setFlag', 'resetFlag', 'getFlag', 'checkFlag',
  'setVar', 'addVar', 'delVar', 'getVar', 'getNumVar', 'getStrVar',
  'joinParty', 'leaveParty', 'inParty', 'partySize', 'giveMonster',
  'giveItem', 'takeItem', 'equipItem', 'unequipSlot',
  'setWeather', 'clearWeather', 'setAmbientTint', 'clearAmbientTint',
  'showObject', 'hideObject', 'showObjectByName', 'hideObjectByName',
  'movePlayer', 'movePlayerRelative', 'movePlayerTo',
  'moveNpc', 'moveNpcTo', 'startNpcMove', 'startNpcMoveTo', 'awaitNpcMove',
  'followNpc', 'faceNpc', 'facePlayer', 'setNpcPosition', 'setNpcFrame',
  'showEmotionBubble', 'showScene', 'hideScene', 'updateUI',
  'openLinkRoom', 'closeLinkRoom', 'isLinkConnected', 'setJoyIgnore', 'clearJoyIgnore',
])

export function sceneLanguage() {
  return StreamLanguage.define({
    startState: () => ({}),
    token(stream: StringStream) {
      if (stream.match('//')) {
        stream.skipToEnd()
        return 'comment'
      }
      if (stream.match(/"(?:[^"\\]|\\.)*"/) || stream.match(/'(?:[^'\\]|\\.)*'/)) {
        return 'string'
      }
      if (stream.match(/@[a-zA-Z_]\w*/)) {
        const dir = stream.current()
        return SCENE_DIRECTIVES.has(dir) ? 'keyword' : 'meta'
      }
      if (stream.match(/-?\d+(\.\d+)?/)) {
        return 'number'
      }
      if (stream.match(/[{}()[\]]/)) {
        return 'bracket'
      }
      if (stream.match(/[|&!=<>+\-*/%?:,;]+/)) {
        return 'operator'
      }
      if (stream.match(/[a-zA-Z_]\w*/)) {
        const word = stream.current()
        if (SCENE_KEYWORDS.has(word)) return 'keyword'
        if (word === 'true' || word === 'false') return 'atom'
        if (SCENE_BUILTINS.has(word)) return 'def'
        return 'variableName'
      }
      stream.next()
      return null
    },
  })
}

export function sceneFold() {
  return foldService.of((state: EditorState, lineStart: number) => {
    const doc: Text = state.doc
    const line = doc.lineAt(lineStart)
    let open = -1
    let str: string | null = null
    const t = line.text
    for (let i = 0; i < t.length; i++) {
      const c = t[i]
      if (str) {
        if (c === '\\') i++
        else if (c === str) str = null
        continue
      }
      if (c === '"' || c === "'") { str = c; continue }
      if (c === '/' && t[i + 1] === '/') break
      if (c === '{') open = i
    }
    if (open < 0) return null

    const from = line.from + open + 1
    let depth = 1
    let s: string | null = null
    for (let ln = line.number; ln <= doc.lines; ln++) {
      const l = doc.line(ln)
      const text = l.text
      for (let i = ln === line.number ? open + 1 : 0; i < text.length; i++) {
        const c = text[i]
        if (s) {
          if (c === '\\') i++
          else if (c === s) s = null
          continue
        }
        if (c === '"' || c === "'") { s = c; continue }
        if (c === '/' && text[i + 1] === '/') break
        if (c === '{') depth++
        else if (c === '}') {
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
