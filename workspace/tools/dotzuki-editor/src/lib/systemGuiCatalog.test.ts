import { describe, it, expect } from 'vitest'
import { createRequire } from 'node:module'
import path from 'node:path'
import {
  SYSTEM_GUI_SLOTS,
  findSystemGuiSlotByFile,
  parseThemeBlocks,
  updateThemeToken,
  extractThemeNames,
  formatSystemGuiPromptContext,
  toColorPickerHex,
} from './systemGuiCatalog'

const require = createRequire(import.meta.url)
const pkgNodePath = path.resolve(__dirname, '../../../../crates/dotzuki-web/pkg-node/dotzuki_web.js')
const wasm = require(pkgNodePath) as {
  compile_screen_source: (src: string) => string
}

describe('systemGuiCatalog', () => {
  it('defines all 8 standard dotzuki-runner system screen slots with valid compilable templates', () => {
    expect(SYSTEM_GUI_SLOTS.map(s => s.slot)).toEqual([
      'Title',
      'DialogBox',
      'ChoiceBox',
      'PauseMenu',
      'PartyMenu',
      'BagMenu',
      'ShopMenu',
      'BattleHud',
    ])

    for (const def of SYSTEM_GUI_SLOTS) {
      const result = JSON.parse(wasm.compile_screen_source(def.starterTemplate))
      expect(result.ok, `${def.slot} (${def.fileName}) failed to compile: ${result.error}`).toBe(true)
      expect(result.kind).toBe('screen')
      expect(findSystemGuiSlotByFile(def.fileName)?.slot).toBe(def.slot)
      expect(findSystemGuiSlotByFile(`ui/${def.slot}.gui`)?.slot).toBe(def.slot)
    }
  })

  it('injects all slot binding contracts into AI GUI prompt context', () => {
    const prompt = formatSystemGuiPromptContext('battle_hud.gui')
    expect(prompt).toContain('BattleHud')
    expect(prompt).toContain('{enemy_hp}')
    expect(prompt).toContain('{player_mp}')
    expect(prompt).toContain('You are currently authoring the system screen slot **BattleHud**')
  })

  it('parses and updates @theme tokens in place while preserving comments', () => {
    const src = [
      '// Main palette',
      '@theme royal {',
      '  surface = "#1a1428" // deep plum',
      '  border = "#d4af37"',
      '  note = "serif"',
      '}',
      '',
      '@theme ocean {',
      '  surface = "#0a2233"',
      '}',
      '',
    ].join('\n')

    const blocks = parseThemeBlocks(src)
    expect(blocks.map(b => b.name)).toEqual(['royal', 'ocean'])
    expect(blocks[0]!.tokens).toEqual([
      { key: 'surface', value: '#1a1428', isHexColor: true },
      { key: 'border', value: '#d4af37', isHexColor: true },
      { key: 'note', value: 'serif', isHexColor: false },
    ])
    expect(extractThemeNames([src, '@theme amber { surface = "#221100" }'])).toEqual([
      'amber',
      'ocean',
      'royal',
    ])

    const updated = updateThemeToken(src, 'royal', 'surface', '#2b1218')
    expect(updated).toContain('surface = "#2b1218" // deep plum')
    expect(updated).toContain('// Main palette')
    expect(updated).toContain('border = "#d4af37"')
    expect(updated).toContain('surface = "#0a2233"')

    const inserted = updateThemeToken(updated, 'ocean', 'accent', '#38bdf8')
    expect(inserted).toContain('@theme ocean {\n  surface = "#0a2233"\n  accent = "#38bdf8"\n}')
    expect(toColorPickerHex('#abc')).toBe('#aabbcc')
    expect(toColorPickerHex('#11223380')).toBe('#112233')
  })
})
