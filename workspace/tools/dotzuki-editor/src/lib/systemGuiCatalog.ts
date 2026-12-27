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

/** Match a `.gui` filename against the 8 standard system screen slots. */
export function findSystemGuiSlotByFile(fileName: string): SystemGuiSlotDef | undefined {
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
}

export interface ParsedThemeBlock {
  name: string
  tokens: ParsedThemeToken[]
  /** Offset of opening `{` in the original source. */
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

/** Parse all `@theme <name> { ... }` blocks from a `.theme` or `.scene` source. */
export function parseThemeBlocks(source: string): ParsedThemeBlock[] {
  const blocks: ParsedThemeBlock[] = []
  const headerRe = /@theme\s+([A-Za-z_][A-Za-z0-9_-]*)\s*\{/g
  let m: RegExpExecArray | null
  while ((m = headerRe.exec(source)) !== null) {
    const name = m[1]!
    const bodyStart = m.index + m[0].length
    let depth = 1
    let i = bodyStart
    while (i < source.length && depth > 0) {
      const ch = source[i]
      if (ch === '{') depth++
      else if (ch === '}') depth--
      i++
    }
    if (depth !== 0) break
    const bodyEnd = i - 1
    const body = source.slice(bodyStart, bodyEnd)
    const tokens: ParsedThemeToken[] = []
    const entryRe = /^[ \t]*([A-Za-z_][A-Za-z0-9_.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\r\n/#]+))/gm
    let em: RegExpExecArray | null
    while ((em = entryRe.exec(body)) !== null) {
      const key = em[1]!
      const value = (em[2] ?? em[3] ?? em[4] ?? '').trim()
      tokens.push({ key, value, isHexColor: isHexColor(value) })
    }
    blocks.push({ name, tokens, bodyStart, bodyEnd })
    headerRe.lastIndex = i
  }
  return blocks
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
 * Update (or insert) `key = "value"` inside the named `@theme` block while
 * preserving comments and surrounding formatting verbatim.
 */
export function updateThemeToken(
  source: string,
  themeName: string,
  key: string,
  value: string,
): string {
  const block = parseThemeBlocks(source).find(b => b.name === themeName)
  if (!block) return source
  const body = source.slice(block.bodyStart, block.bodyEnd)
  const escapedKey = key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const lineRe = new RegExp(`^([ \\t]*${escapedKey}\\s*=\\s*)(?:"[^"]*"|'[^']*'|[^\\r\\n/#]+)`, 'm')
  const quoted = `"${value}"`
  if (lineRe.test(body)) {
    const nextBody = body.replace(lineRe, `$1${quoted}`)
    return source.slice(0, block.bodyStart) + nextBody + source.slice(block.bodyEnd)
  }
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
