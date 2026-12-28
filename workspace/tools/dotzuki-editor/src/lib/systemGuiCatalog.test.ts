import { describe, it, expect } from 'vitest'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import {
  SYSTEM_GUI_SLOTS,
  findSystemGuiSlotByFile,
  extractDeclaredScreenName,
  parseThemeBlocks,
  updateThemeToken,
  extractThemeNames,
  formatSystemGuiPromptContext,
  toColorPickerHex,
  mergeColorPickerHex,
  computeSwatchMuted,
} from './systemGuiCatalog'

const require = createRequire(import.meta.url)
const pkgNodePath = path.resolve(__dirname, '../../../../crates/dotzuki-web/pkg-node/dotzuki_web.js')
const wasmAvailable = fs.existsSync(pkgNodePath)
function loadWasm() {
  return require(pkgNodePath) as {
    compile_screen_source: (src: string) => string
  }
}

describe('systemGuiCatalog', () => {
  it.runIf(wasmAvailable)('defines all 8 standard dotzuki-runner system screen slots with valid compilable templates', () => {
    const wasm = loadWasm()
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

  it('matches declared screen names before filename stems', () => {
    const src = '// screen NotThis\nscreen Title {\n  text("hi") {}\n}\n'
    expect(extractDeclaredScreenName(src)).toBe('Title')
    expect(findSystemGuiSlotByFile('custom_menu.gui', extractDeclaredScreenName(src))?.slot).toBe('Title')
    expect(findSystemGuiSlotByFile('battle_hud.gui')?.slot).toBe('BattleHud')
  })

  it('injects all slot binding contracts into AI GUI prompt context', () => {
    const prompt = formatSystemGuiPromptContext('battle_hud.gui')
    expect(prompt).toContain('BattleHud')
    expect(prompt).toContain('{enemy_hp}')
    expect(prompt).toContain('{player_mp}')
    expect(prompt).toContain('You are currently authoring the system screen slot **BattleHud**')
  })

  it('parses and updates @theme tokens safely across comments, escapes, braces, and special $ sequences', () => {
    const src = [
      '// example: @theme fake { surface = "#ffffff" }',
      '/* @theme also_fake { surface = "#000000" } */',
      '@theme 123bad { surface = "#111111" }',
      '@theme dark-mode { surface = "#121212" }',
      '@theme royal {',
      '  /* ignored = "#999999" */',
      '  label = "}"',
      '  note = "a \\"b\\""',
      '  surface = "#1a1428" // deep plum',
      '  border = "#d4af37"',
      '}',
      '',
      '@theme ocean {',
      '  surface = "#0a2233" // comment tail',
      '}',
      '',
    ].join('\n')

    const blocks = parseThemeBlocks(src)
    expect(blocks.map(b => b.name)).toEqual(['dark-mode', 'royal', 'ocean'])
    const royal = blocks.find(b => b.name === 'royal')!
    expect(royal.tokens.map(t => ({ key: t.key, value: t.value, isHexColor: t.isHexColor }))).toEqual([
      { key: 'label', value: '}', isHexColor: false },
      { key: 'note', value: 'a "b"', isHexColor: false },
      { key: 'surface', value: '#1a1428', isHexColor: true },
      { key: 'border', value: '#d4af37', isHexColor: true },
    ])
    expect(extractThemeNames([src, '@theme amber { surface = "#221100" }'])).toEqual([
      'amber',
      'dark-mode',
      'ocean',
      'royal',
    ])

    const updatedNote = updateThemeToken(src, 'royal', 'note', '$&-x "quoted" \\ slash')
    expect(updatedNote).toContain('note = "$&-x \\"quoted\\" \\\\ slash"')
    const reparsed = parseThemeBlocks(updatedNote).find(b => b.name === 'royal')!.tokens.find(t => t.key === 'note')!
    expect(reparsed.value).toBe('$&-x "quoted" \\ slash')

    const updatedSurface = updateThemeToken(updatedNote, 'royal', 'surface', '#2b1218')
    expect(updatedSurface).toContain('surface = "#2b1218" // deep plum')
    expect(updatedSurface).toContain('border = "#d4af37"')
    expect(updatedSurface).toContain('surface = "#0a2233" // comment tail')

    // Insert into block ending with a comment line (must not land inside the comment).
    const inserted = updateThemeToken(updatedSurface, 'ocean', 'accent', '#38bdf8')
    expect(inserted).toContain('// comment tail\n  accent = "#38bdf8"\n}')
    expect(parseThemeBlocks(inserted).find(b => b.name === 'ocean')!.tokens.find(t => t.key === 'accent')?.value).toBe('#38bdf8')

    // Alpha preservation + muted mix fallback.
    expect(toColorPickerHex('#abc')).toBe('#aabbcc')
    expect(toColorPickerHex('#11223380')).toBe('#112233')
    expect(mergeColorPickerHex('#00000000', '#112233')).toBe('#11223300')
    expect(mergeColorPickerHex('#1238', '#abcdef')).toBe('#abcdef88')
    const mixBlock = parseThemeBlocks('@theme m { panel_bg = "#000000"\n ink = "#ffffff" }')[0]!
    expect(computeSwatchMuted(mixBlock)).toBe('#ababab')
    const bgOnlyBlock = parseThemeBlocks('@theme b { panel_bg = "#101020" }')[0]!
    expect(computeSwatchMuted(bgOnlyBlock)).toBe('#9b9ba1')
  })
})
