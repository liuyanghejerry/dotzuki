// ───────────────────────────────────────────────────────────────────────────
// Shared catalog of the 8 standard dotzuki-runner system `.gui` screen slots
// and helpers for parsing / updating `@theme <name> { ... }` stylesheets.
// ───────────────────────────────────────────────────────────────────────────

export type SystemGuiSlotId =
  | 'Title'
  | 'DialogBox'
  | 'ChoiceBox'
  | 'PauseMenu'
  | 'PartyMenu'
  | 'BagMenu'
  | 'ShopMenu'
  | 'BattleHud'

export interface SystemGuiSlotDef {
  slot: SystemGuiSlotId
  fileName: string
  aliases: string[]
  label: { en: string; zh: string }
  description: { en: string; zh: string }
  bindings: string[]
  starterTemplate: string
  mockData: Record<string, unknown>
}

export const SYSTEM_GUI_SLOTS: readonly SystemGuiSlotDef[] = [
  {
    slot: 'Title',
    fileName: 'title.gui',
    aliases: ['Title', 'title'],
    label: { en: 'Title Screen', zh: '标题画面' },
    description: {
      en: 'Boot title overlay drawn over the title background image.',
      zh: '启动标题覆盖层，叠加在标题背景图之上。',
    },
    bindings: ['title', 'items', 'options', 'cursor', 'view', 'is_root', 'note', 'has_note'],
    starterTemplate: `screen Title {
  panel {
    rect = {tx: 2, ty: 2, tw: 36, th: 4}
    text("{title}") {
      rect = {tx: 4, ty: 3, tw: 32, th: 2}
    }
  }
  panel {
    rect = {tx: 11, ty: 15, tw: 18, th: 11}
    list("{items}") {
      rect = {tx: 13, ty: 17, tw: 14, th: 7}
      selected = "{cursor}"
    }
  }
}
`,
    mockData: {
      title: 'Chronicles of Dawn',
      items: ['New Game', 'Continue', 'Options'],
      options: ['New Game', 'Continue', 'Options'],
      cursor: 0,
      view: 'root',
      is_root: true,
      note: '',
      has_note: false,
    },
  },
  {
    slot: 'DialogBox',
    fileName: 'dialog_box.gui',
    aliases: ['DialogBox', 'dialog_box'],
    label: { en: 'Dialog Box', zh: '对话框' },
    description: {
      en: 'Bottom narration, dialogue, and note textbox.',
      zh: '底部旁白、对话与提示文本框。',
    },
    bindings: ['text', 'line1', 'line2', 'portrait', 'has_portrait'],
    starterTemplate: `screen DialogBox {
  panel {
    rect = {tx: 0, ty: 22, tw: 40, th: 8}
    text("{text}") {
      rect = {tx: 2, ty: 23, tw: 36, th: 6}
      wrap = "word"
    }
  }
}
`,
    mockData: {
      text: 'Guide: Welcome, traveler! The eastern shrine awaits.',
      line1: 'Guide: Welcome, traveler!',
      line2: 'The eastern shrine awaits.',
      portrait: '',
      has_portrait: false,
    },
  },
  {
    slot: 'ChoiceBox',
    fileName: 'choice_box.gui',
    aliases: ['ChoiceBox', 'choice_box'],
    label: { en: 'Choice Box', zh: '选项框' },
    description: {
      en: 'Branching choice prompt and selectable option list.',
      zh: '分支剧情提示与可选列表。',
    },
    bindings: ['prompt', 'text', 'has_prompt', 'options', 'items', 'cursor'],
    starterTemplate: `screen ChoiceBox {
  panel {
    rect = {tx: 20, ty: 12, tw: 19, th: 10}
    list("{options}") {
      rect = {tx: 22, ty: 14, tw: 15, th: 6}
      selected = "{cursor}"
    }
  }
}
`,
    mockData: {
      prompt: 'Where will you go?',
      text: 'Where will you go?',
      has_prompt: true,
      options: ['Visit Shop', 'Enter Forest', 'Rest at Inn'],
      items: ['Visit Shop', 'Enter Forest', 'Rest at Inn'],
      cursor: 0,
    },
  },
  {
    slot: 'PauseMenu',
    fileName: 'pause_menu.gui',
    aliases: ['PauseMenu', 'pause_menu'],
    label: { en: 'Pause Menu', zh: '暂停菜单' },
    description: {
      en: 'Overworld Start menu and save-slot selector.',
      zh: '大地图开始菜单与存档槽选择器。',
    },
    bindings: ['items', 'rows', 'cursor', 'prompt', 'has_prompt'],
    starterTemplate: `screen PauseMenu {
  panel {
    rect = {tx: 25, ty: 1, tw: 14, th: 13}
    list("{items}") {
      rect = {tx: 27, ty: 3, tw: 10, th: 9}
      selected = "{cursor}"
    }
  }
}
`,
    mockData: {
      items: ['Party', 'Bag', 'Save', 'Load', 'Close'],
      rows: ['Party', 'Bag', 'Save', 'Load', 'Close'],
      cursor: 0,
      prompt: '',
      has_prompt: false,
    },
  },
  {
    slot: 'PartyMenu',
    fileName: 'party_menu.gui',
    aliases: ['PartyMenu', 'party_menu'],
    label: { en: 'Party Menu', zh: '队伍界面' },
    description: {
      en: 'Party roster, selected member stats, item target, and equip view.',
      zh: '队伍列表、选中成员属性、道具目标与装备界面。',
    },
    bindings: [
      'items',
      'rows',
      'cursor',
      'party_count',
      'members',
      'party_rows',
      'detail_lines',
      'all_detail_lines',
      'selected_name',
      'selected_level',
      'selected_hp',
      'selected_max_hp',
      'selected_mp',
      'selected_max_mp',
      'selected_attack',
      'selected_defense',
      'selected_speed',
      'selected_status',
      'prompt',
      'has_prompt',
    ],
    starterTemplate: `screen PartyMenu {
  panel {
    rect = {tx: 1, ty: 1, tw: 38, th: 28}
    text("{selected_name} Lv{selected_level}") {
      rect = {tx: 3, ty: 2, tw: 24, th: 2}
    }
    list("{items}") {
      rect = {tx: 3, ty: 5, tw: 34, th: 11}
      selected = "{cursor}"
    }
    list("{detail_lines}") {
      rect = {tx: 3, ty: 17, tw: 34, th: 10}
    }
  }
}
`,
    mockData: {
      items: ['Aria Lv5 HP 84/90 MP 22/30', 'Kael Lv4 HP 72/72 MP 18/18'],
      rows: ['Aria Lv5 HP 84/90 MP 22/30', 'Kael Lv4 HP 72/72 MP 18/18'],
      party_rows: ['Aria Lv5 HP 84/90 MP 22/30', 'Kael Lv4 HP 72/72 MP 18/18'],
      detail_lines: ['ATK 18  DEF 12  SPD 14', 'Weapon: Iron Blade', 'Skill: Slash'],
      all_detail_lines: ['ATK 18  DEF 12  SPD 14', 'Weapon: Iron Blade', 'Skill: Slash'],
      members: [
        ['Aria', 'Lv5', 'HP 84/90', 'MP 22/30', ''],
        ['Kael', 'Lv4', 'HP 72/72', 'MP 18/18', ''],
      ],
      party_count: 2,
      cursor: 0,
      selected_name: 'Aria',
      selected_level: 5,
      selected_hp: 84,
      selected_max_hp: 90,
      selected_mp: 22,
      selected_max_mp: 30,
      selected_attack: 18,
      selected_defense: 12,
      selected_speed: 14,
      selected_status: '',
      prompt: '',
      has_prompt: false,
    },
  },
  {
    slot: 'BagMenu',
    fileName: 'bag_menu.gui',
    aliases: ['BagMenu', 'bag_menu'],
    label: { en: 'Bag Menu', zh: '背包界面' },
    description: {
      en: 'Inventory item list and quantity table.',
      zh: '背包道具列表与数量表。',
    },
    bindings: ['items', 'rows', 'bag_table', 'cursor', 'prompt', 'has_prompt'],
    starterTemplate: `screen BagMenu {
  panel {
    rect = {tx: 8, ty: 2, tw: 30, th: 20}
    list("{items}") {
      rect = {tx: 10, ty: 4, tw: 26, th: 16}
      selected = "{cursor}"
    }
  }
}
`,
    mockData: {
      items: ['Potion ×3', 'Ether ×1', 'Smoke Bomb ×2'],
      rows: ['Potion ×3', 'Ether ×1', 'Smoke Bomb ×2'],
      bag_table: [
        ['Potion', '×3'],
        ['Ether', '×1'],
        ['Smoke Bomb', '×2'],
      ],
      cursor: 0,
      prompt: '',
      has_prompt: false,
    },
  },
  {
    slot: 'ShopMenu',
    fileName: 'shop_menu.gui',
    aliases: ['ShopMenu', 'shop_menu'],
    label: { en: 'Shop Menu', zh: '商店界面' },
    description: {
      en: 'Buy / sell merchant screen with currency balance.',
      zh: '买卖商店界面与货币余额显示。',
    },
    bindings: [
      'view',
      'mode',
      'cursor',
      'items',
      'rows',
      'prompt',
      'text',
      'note',
      'has_note',
      'money_label',
      'currency',
    ],
    starterTemplate: `screen ShopMenu {
  panel {
    rect = {tx: 3, ty: 2, tw: 34, th: 22}
    text("{money_label}") {
      rect = {tx: 5, ty: 3, tw: 16, th: 2}
    }
    list("{items}") {
      rect = {tx: 5, ty: 6, tw: 30, th: 12}
      selected = "{cursor}"
    }
    text("{prompt}") {
      rect = {tx: 5, ty: 19, tw: 30, th: 3}
      wrap = "word"
    }
  }
}
`,
    mockData: {
      view: 'buy',
      mode: 'buy',
      cursor: 0,
      items: ['Potion 30G', 'Ether 60G', 'Iron Blade 120G'],
      rows: ['Potion 30G', 'Ether 60G', 'Iron Blade 120G'],
      prompt: 'What would you like to buy?',
      text: 'What would you like to buy?',
      note: '',
      has_note: false,
      money_label: '250G',
      currency: 'G',
    },
  },
  {
    slot: 'BattleHud',
    fileName: 'battle_hud.gui',
    aliases: ['BattleHud', 'battle_hud'],
    label: { en: 'Battle HUD', zh: '战斗界面' },
    description: {
      en: 'Turn-based combat status panels, narration prompt, and command menu.',
      zh: '回合制战斗状态栏、叙述提示与指令菜单。',
    },
    bindings: [
      'phase',
      'in_menu',
      'is_narrating',
      'prompt',
      'message',
      'text',
      'cursor',
      'items',
      'menu_items',
      'player_name',
      'player_level',
      'player_hp',
      'player_max_hp',
      'player_hp_pct',
      'player_mp',
      'player_max_mp',
      'has_player_status',
      'player_status',
      'enemy_name',
      'enemy_level',
      'enemy_hp',
      'enemy_max_hp',
      'enemy_hp_pct',
      'has_enemy_status',
      'enemy_status',
      'enemy_element',
    ],
    starterTemplate: `screen BattleHud {
  panel {
    rect = {tx: 1, ty: 1, tw: 18, th: 5}
    text("{enemy_name} Lv{enemy_level}") {
      rect = {tx: 2, ty: 2, tw: 16, th: 1}
    }
    text("HP {enemy_hp}/{enemy_max_hp}") {
      rect = {tx: 2, ty: 4, tw: 16, th: 1}
    }
  }
  panel {
    rect = {tx: 21, ty: 13, tw: 18, th: 7}
    text("{player_name} Lv{player_level}") {
      rect = {tx: 22, ty: 14, tw: 16, th: 1}
    }
    text("HP {player_hp}/{player_max_hp}") {
      rect = {tx: 22, ty: 16, tw: 16, th: 1}
    }
    text("MP {player_mp}/{player_max_mp}") {
      rect = {tx: 22, ty: 18, tw: 16, th: 1}
    }
  }
  panel {
    rect = {tx: 0, ty: 21, tw: 40, th: 9}
    text("{message}") {
      rect = {tx: 2, ty: 23, tw: 20, th: 5}
      wrap = "word"
    }
    list("{items}") {
      rect = {tx: 24, ty: 22, tw: 14, th: 6}
      selected = "{cursor}"
    }
  }
}
`,
    mockData: {
      phase: 'root',
      in_menu: true,
      is_narrating: false,
      prompt: 'Choose an action.',
      message: 'Choose an action.',
      text: 'Choose an action.',
      cursor: 0,
      items: ['Fight', 'Party', 'Item', 'Run'],
      menu_items: ['Fight', 'Party', 'Item', 'Run'],
      player_name: 'Aria',
      player_level: 5,
      player_hp: 84,
      player_max_hp: 90,
      player_hp_pct: 93,
      player_mp: 22,
      player_max_mp: 30,
      has_player_status: false,
      player_status: '',
      enemy_name: 'Slime',
      enemy_level: 3,
      enemy_hp: 24,
      enemy_max_hp: 30,
      enemy_hp_pct: 80,
      has_enemy_status: false,
      enemy_status: '',
      enemy_element: 'water',
    },
  },
]

/** Extract the first top-level `screen <Name>` identifier from a `.gui` file,
 *  ignoring line/block comments and string literals. */
export function extractDeclaredScreenName(source: string): string | undefined {
  let i = 0
  let depth = 0
  while (i < source.length) {
    const ch = source[i]!
    const next = source[i + 1]
    if (ch === '/' && next === '/') {
      i = skipLineComment(source, i + 2)
      continue
    }
    if (ch === '/' && next === '*') {
      i = skipBlockComment(source, i + 2)
      continue
    }
    if (ch === '"' || ch === "'") {
      i = scanQuotedString(source, i).end
      continue
    }
    if (ch === '{') {
      depth++
      i++
      continue
    }
    if (ch === '}') {
      if (depth > 0) depth--
      i++
      continue
    }
    if (depth === 0 && source.startsWith('screen', i)) {
      const prev = i > 0 ? source[i - 1]! : ''
      const after = source[i + 6] ?? ''
      if (!isIdentContinue(prev) && /\s/.test(after)) {
        let j = i + 6
        while (j < source.length && /\s/.test(source[j]!)) j++
        const m = /^([\p{L}_][\p{L}\p{N}_.-]*)/u.exec(source.slice(j))
        if (m && !RESERVED_DSL_KEYWORDS.has(m[1]!)) return m[1]
      }
    }
    i++
  }
  return undefined
}

/** Match a `.gui` file against the 8 standard system screen slots.
 *  Matches `dotzuki-runner`'s `SystemUiCache` precedence: declared `screen`
 *  name first, then filename stem fallback. */
export function findSystemGuiSlotByFile(
  fileName: string,
  declaredScreenName?: string,
): SystemGuiSlotDef | undefined {
  if (declaredScreenName) {
    const lowerScreen = declaredScreenName.toLowerCase()
    const byScreen = SYSTEM_GUI_SLOTS.find(
      s => s.slot.toLowerCase() === lowerScreen || s.aliases.some(a => a.toLowerCase() === lowerScreen),
    )
    if (byScreen) return byScreen
  }
  const stem = fileName
    .replace(/^.*[\\/]/, '')
    .replace(/\.gui$/i, '')
  if (!stem) return undefined
  const lower = stem.toLowerCase()
  return SYSTEM_GUI_SLOTS.find(s => s.aliases.some(a => a.toLowerCase() === lower))
}

/** Build the system-screen contract section injected into the AI GUI prompt. */
export function formatSystemGuiPromptContext(fileName?: string): string {
  const active = fileName ? findSystemGuiSlotByFile(fileName) : undefined
  const lines = [
    'Standard dotzuki-runner system `.gui` screen slots (naming a file/screen after one overrides the built-in screen):',
    ...SYSTEM_GUI_SLOTS.map(s => `- ${s.slot} (${s.fileName}): bindings {${s.bindings.join('}, {')}}`),
  ]
  if (active) {
    lines.push(
      '',
      `You are currently authoring the system screen slot **${active.slot}** (${active.fileName}).`,
      `Use \`screen ${active.slot} { ... }\` and bind only these runtime variables: {${active.bindings.join('}, {')}}.`,
      'Prefer `@theme.<token>` references where colors are customized.',
    )
  }
  return lines.join('\n')
}

export interface ParsedThemeToken {
  key: string
  value: string
  isHexColor: boolean
  /** Start index of the raw value literal (including quotes if quoted) in the original source. */
  valueStart: number
  /** Exclusive end index of the raw value literal in the original source. */
  valueEnd: number
}

export interface ParsedThemeBlock {
  name: string
  tokens: ParsedThemeToken[]
  /** Offset right after opening `{` in the original source. */
  bodyStart: number
  /** Offset of closing `}` in the original source. */
  bodyEnd: number
}

const HEX_COLOR_RE = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/

export function isHexColor(value: string): boolean {
  return HEX_COLOR_RE.test(value.trim())
}

/** Normalize `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` to `#rrggbb` for `<input type="color">`. */
export function toColorPickerHex(value: string): string {
  const v = value.trim()
  if (!HEX_COLOR_RE.test(v)) return '#000000'
  const hex = v.slice(1)
  if (hex.length === 3 || hex.length === 4) {
    return `#${hex[0]}${hex[0]}${hex[1]}${hex[1]}${hex[2]}${hex[2]}`.toLowerCase()
  }
  return `#${hex.slice(0, 6)}`.toLowerCase()
}

/** Preserve alpha suffix when updating an `#rgba` / `#rrggbbaa` token from `<input type="color">`. */
export function mergeColorPickerHex(original: string, pickedRgb: string): string {
  const orig = original.trim()
  const rgb = pickedRgb.trim().toLowerCase()
  if (!HEX_COLOR_RE.test(orig) || !/^#[0-9a-f]{6}$/.test(rgb)) return pickedRgb
  const hex = orig.slice(1)
  if (hex.length === 4) return `${rgb}${hex[3]}${hex[3]}`.toLowerCase()
  if (hex.length === 8) return `${rgb}${hex.slice(6, 8)}`.toLowerCase()
  return rgb
}

const RESERVED_DSL_KEYWORDS = new Set(['true', 'false', 'screen', 'game_scene', 'ui'])

function isIdentStart(ch: string): boolean {
  return ch.length === 1 && /^[\p{L}_]$/u.test(ch)
}

function isIdentContinue(ch: string): boolean {
  return ch.length === 1 && /^[\p{L}\p{N}_.-]$/u.test(ch)
}

function skipLineComment(src: string, pos: number): number {
  const nl = src.indexOf('\n', pos)
  return nl === -1 ? src.length : nl + 1
}

function skipBlockComment(src: string, pos: number): number {
  let i = pos
  let depth = 1
  while (i < src.length && depth > 0) {
    const ch = src[i]!
    const next = src[i + 1]
    if (ch === '/' && next === '*') {
      depth++
      i += 2
    } else if (ch === '*' && next === '/') {
      depth--
      i += 2
    } else {
      i++
    }
  }
  return i
}

function scanQuotedString(src: string, start: number): { value: string; end: number; closed: boolean } {
  const quote = src[start]!
  let i = start + 1
  let out = ''
  while (i < src.length) {
    const ch = src[i]!
    if (ch === '\\' && i + 1 < src.length) {
      const esc = src[i + 1]!
      switch (esc) {
        case '"': out += '"'; break
        case "'": out += "'"; break
        case '\\': out += '\\'; break
        case 'n': out += '\n'; break
        case 'r': out += '\r'; break
        case 't': out += '\t'; break
        default: out += esc; break
      }
      i += 2
      continue
    }
    if (ch === quote) {
      return { value: out, end: i + 1, closed: true }
    }
    out += ch
    i++
  }
  return { value: out, end: src.length, closed: false }
}

function skipWsAndComments(src: string, pos: number): number {
  let i = pos
  while (i < src.length) {
    const ch = src[i]!
    const next = src[i + 1]
    if (ch === ' ' || ch === '\t' || ch === '\r' || ch === '\n') {
      i++
    } else if (ch === '/' && next === '/') {
      i = skipLineComment(src, i + 2)
    } else if (ch === '/' && next === '*') {
      i = skipBlockComment(src, i + 2)
    } else {
      break
    }
  }
  return i
}

function escapeThemeString(value: string): string {
  const escaped = value
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    .replace(/\t/g, '\\t')
    .replace(/\r/g, '\\r')
    .replace(/\n/g, '\\n')
  return `"${escaped}"`
}

function parseHexToRgba(hex: string): [number, number, number, number] | null {
  const v = hex.trim()
  if (!HEX_COLOR_RE.test(v)) return null
  const raw = v.slice(1)
  if (raw.length === 3 || raw.length === 4) {
    const r = parseInt(raw[0]! + raw[0]!, 16)
    const g = parseInt(raw[1]! + raw[1]!, 16)
    const b = parseInt(raw[2]! + raw[2]!, 16)
    const a = raw.length === 4 ? parseInt(raw[3]! + raw[3]!, 16) : 255
    return [r, g, b, a]
  }
  const r = parseInt(raw.slice(0, 2), 16)
  const g = parseInt(raw.slice(2, 4), 16)
  const b = parseInt(raw.slice(4, 6), 16)
  const a = raw.length === 8 ? parseInt(raw.slice(6, 8), 16) : 255
  return [r, g, b, a]
}

/** Parse all `@theme <Ident> { ... }` blocks from a `.theme` or `.scene` source
 *  using a comment- and string-aware lexer matching `dotzuki-engine-dsl`'s Ident rules. */
export function parseThemeBlocks(source: string): ParsedThemeBlock[] {
  const blocks: ParsedThemeBlock[] = []
  let i = 0
  while (i < source.length) {
    const ch = source[i]!
    const next = source[i + 1]
    if (ch === '/' && next === '/') {
      i = skipLineComment(source, i + 2)
      continue
    }
    if (ch === '/' && next === '*') {
      i = skipBlockComment(source, i + 2)
      continue
    }
    if (ch === '"' || ch === "'") {
      i = scanQuotedString(source, i).end
      continue
    }
    if (source.startsWith('@theme', i) && !isIdentContinue(source[i + 6] ?? '')) {
      let j = skipWsAndComments(source, i + 6)
      if (!isIdentStart(source[j] ?? '')) {
        i += 6
        continue
      }
      const nameStart = j
      j++
      while (j < source.length && isIdentContinue(source[j]!)) j++
      const name = source.slice(nameStart, j)
      if (RESERVED_DSL_KEYWORDS.has(name)) {
        i = j
        continue
      }
      j = skipWsAndComments(source, j)
      if (source[j] !== '{') {
        i = j
        continue
      }
      const bodyStart = j + 1
      let k = bodyStart
      let depth = 1
      while (k < source.length && depth > 0) {
        const bc = source[k]!
        const bn = source[k + 1]
        if (bc === '/' && bn === '/') {
          k = skipLineComment(source, k + 2)
          continue
        }
        if (bc === '/' && bn === '*') {
          k = skipBlockComment(source, k + 2)
          continue
        }
        if (bc === '"' || bc === "'") {
          k = scanQuotedString(source, k).end
          continue
        }
        if (bc === '{') depth++
        else if (bc === '}') depth--
        k++
      }
      if (depth !== 0) break
      const bodyEnd = k - 1
      const tokens = parseThemeBodyTokens(source, bodyStart, bodyEnd)
      blocks.push({ name, tokens, bodyStart, bodyEnd })
      i = k
      continue
    }
    i++
  }
  return blocks
}

function parseThemeBodyTokens(source: string, bodyStart: number, bodyEnd: number): ParsedThemeToken[] {
  const tokens: ParsedThemeToken[] = []
  let i = bodyStart
  while (i < bodyEnd) {
    i = skipWsAndComments(source, i)
    if (i >= bodyEnd) break
    const ch = source[i]!
    if (ch === ';' || ch === ',') {
      i++
      continue
    }
    if (!isIdentStart(ch)) {
      if (ch === '"' || ch === "'") {
        i = Math.min(bodyEnd, scanQuotedString(source, i).end)
      } else {
        i++
      }
      continue
    }
    const keyStart = i
    i++
    while (i < bodyEnd && (isIdentContinue(source[i]!) || source[i] === '.' || source[i] === '-')) i++
    const key = source.slice(keyStart, i)
    i = skipWsAndComments(source, i)
    if (i >= bodyEnd || source[i] !== '=') continue
    i = skipWsAndComments(source, i + 1)
    if (i >= bodyEnd) break
    const valStart = i
    if (source[i] === '"' || source[i] === "'") {
      const scanned = scanQuotedString(source, i)
      const valEnd = Math.min(bodyEnd, scanned.end)
      if (!scanned.closed || scanned.end > bodyEnd) break
      const value = scanned.value
      tokens.push({
        key,
        value,
        isHexColor: isHexColor(value),
        valueStart: valStart,
        valueEnd: valEnd,
      })
      i = valEnd
      continue
    }
    // Bare token until comment, separator, or newline.
    let end = i
    while (end < bodyEnd) {
      const c = source[end]!
      const n = source[end + 1]
      if (c === '\r' || c === '\n' || c === ';' || c === ',') break
      if (c === '/' && (n === '/' || n === '*')) break
      end++
    }
    let trimEnd = end
    while (trimEnd > valStart && (source[trimEnd - 1] === ' ' || source[trimEnd - 1] === '\t')) {
      trimEnd--
    }
    if (trimEnd > valStart) {
      const value = source.slice(valStart, trimEnd)
      tokens.push({
        key,
        value,
        isHexColor: isHexColor(value),
        valueStart: valStart,
        valueEnd: trimEnd,
      })
    }
    i = end
  }
  return tokens
}

/** Extract unique sorted `@theme` names across one or more stylesheet/scene sources. */
export function extractThemeNames(sources: string[]): string[] {
  const seen = new Set<string>()
  for (const src of sources) {
    for (const block of parseThemeBlocks(src)) {
      seen.add(block.name)
    }
  }
  return [...seen].sort((a, b) => a.localeCompare(b))
}

/**
 * Update (or insert) `key = "value"` inside the named `@theme` block using
 * exact lexed literal spans (never regex replacement strings), preserving
 * comments and surrounding formatting verbatim.
 */
export function updateThemeToken(
  source: string,
  themeName: string,
  key: string,
  value: string,
): string {
  const block = parseThemeBlocks(source).find(b => b.name === themeName)
  if (!block) return source
  const quoted = escapeThemeString(value)
  const existing = block.tokens.find(t => t.key === key)
  if (existing) {
    return source.slice(0, existing.valueStart) + quoted + source.slice(existing.valueEnd)
  }
  const body = source.slice(block.bodyStart, block.bodyEnd)
  const sep = body.length === 0 || body.endsWith('\n') ? '' : '\n'
  const insertion = `${sep}  ${key} = ${quoted}\n`
  return source.slice(0, block.bodyEnd) + insertion + source.slice(block.bodyEnd)
}

/** Pick the first matching token value using the same fallback order as `dotzuki-runner`. */
export function pickThemePreviewColor(
  block: ParsedThemeBlock,
  keys: readonly string[],
  fallback: string,
): string {
  const map = new Map(block.tokens.map(t => [t.key.toLowerCase(), t.value]))
  for (const k of keys) {
    const v = map.get(k.toLowerCase())
    if (v && isHexColor(v)) return v
  }
  return fallback
}

/** Mirror `dotzuki_renderer::layout_engine::renderer::parse_bg_color`'s GB ink-ramp mapping. */
function parseBgColorToRgba(value: string): [number, number, number, number] | null {
  switch (value.trim().toLowerCase()) {
    case '#000000':
    case 'black':
      return [0x20, 0x20, 0x20, 255]
    case '#606060':
    case '#808080':
    case 'darkgray':
    case 'dark_gray':
      return [0x50, 0x50, 0x50, 255]
    case '#a0a0a0':
    case '#c0c0c0':
    case 'lightgray':
    case 'light_gray':
      return [0x90, 0x90, 0x90, 255]
    case '#ffffff':
    case '#e0e0e0':
    case 'white':
      return [0xf0, 0xf0, 0xf0, 255]
    default:
      return parseHexToRgba(value)
  }
}

/** Compute the muted text preview color matching `dotzuki-renderer`'s
 *  `resolve_ui_panel_palette` (explicit `text_muted`/`muted`, else
 *  `mix_rgba(panel_ink, panel_bg, 96)` whenever either ink or bg is set). */
export function computeSwatchMuted(block: ParsedThemeBlock): string {
  const explicit = pickThemePreviewColor(block, ['text_muted', 'muted'], '')
  if (explicit) return explicit
  const inkStr = pickThemePreviewColor(block, ['ink', 'text'], '')
  const bgStr = pickThemePreviewColor(block, ['panel_bg', 'surface', 'background', 'bg_color'], '')
  if (inkStr || bgStr) {
    const ink = parseHexToRgba(inkStr) ?? [0xf0, 0xf0, 0xf0, 255]
    const bg = parseBgColorToRgba(bgStr) ?? [0x28, 0x28, 0x38, 255]
    const r = Math.floor((ink[0] * 159 + bg[0] * 96) / 255)
    const g = Math.floor((ink[1] * 159 + bg[1] * 96) / 255)
    const b = Math.floor((ink[2] * 159 + bg[2] * 96) / 255)
    const toHex = (n: number) => n.toString(16).padStart(2, '0')
    return ink[3] === 255
      ? `#${toHex(r)}${toHex(g)}${toHex(b)}`
      : `#${toHex(r)}${toHex(g)}${toHex(b)}${toHex(ink[3])}`
  }
  return '#b8c2cc'
}
