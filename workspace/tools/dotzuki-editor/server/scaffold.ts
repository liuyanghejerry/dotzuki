// ───────────────────────────────────────────────────────────────────────────
// Project scaffolding — turns a template into a fresh dotzuki-editor project.
//
// The create route (server/api/routes/project.ts) is a thin shell over this
// module: it validates the request, resolves the target directory, then calls
// scaffoldProject(). Kept separate so it is unit-testable without HTTP and so
// the template catalog is shared with /api/project/templates (which localizes
// name/description via ?lang=).
//
// A scaffolded project is pure editor content — no Rust workspace, no build
// system: just .dotzuki-editor.json + data/gfx folders and starter content (demo
// map + tileset, sample records, story seeds — see server/starterContent.ts).
// ───────────────────────────────────────────────────────────────────────────
import path from 'path'
import fs from 'fs'
import { starterFiles } from './starterContent'
import { scaffoldSkeletonViaWasm } from './rulesEngine'

export interface TemplateField {
  key: string
  type: string
  label: string
  required?: boolean
  options?: string[]
  default?: unknown
}

export interface TemplateTable {
  id: string
  label: string
  dir: string
  icon: string
  idField: string
  fields: TemplateField[]
}

export interface ProjectTemplate {
  id: string
  /** Per-locale display name; the templates endpoint picks one via ?lang=. */
  name: Record<string, string>
  /** Per-locale blurb; falls back to `en` for unknown languages. */
  description: Record<string, string>
  icon: string
  /** Data-table schemas — both the data activity config and /api/project/templates. */
  tables: TemplateTable[]
  /** Map activity config. */
  map: Record<string, unknown>
  /** Assets activity config. */
  assets: Record<string, unknown>
  /** Optional manifest `battle` section (see docs/game-project-spec.md). */
  battle?: Record<string, unknown>
  /** Optional manifest `shop` section (currency + starting money). */
  shop?: Record<string, unknown>
}

const WUXIA_TABLES: TemplateTable[] = [
  { id: 'characters', label: 'Characters', dir: 'characters', icon: 'user', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'sect', type: 'select', label: 'Sect', options: ['Shaolin', 'Wudang', 'Emei', 'Gaibang', 'Mojiao', 'Sanxian'], required: true },
      { key: 'hp', type: 'number', label: 'HP', default: 100 },
      { key: 'neigong', type: 'number', label: 'Internal Energy', default: 50 },
      { key: 'waigong', type: 'number', label: 'External Power', default: 50 },
      { key: 'shenfa', type: 'number', label: 'Agility', default: 50 },
      { key: 'element', type: 'select', label: 'Element', options: ['Metal', 'Wood', 'Water', 'Fire', 'Earth'], required: true },
      { key: 'description', type: 'string', label: 'Description' },
    ] },
  { id: 'skills', label: 'Skills', dir: 'skills', icon: 'sword', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'type', type: 'select', label: 'Type', options: ['Internal', 'External', 'Lightness', 'Hardness', 'Special'] },
      { key: 'element', type: 'select', label: 'Element', options: ['Metal', 'Wood', 'Water', 'Fire', 'Earth', 'None'] },
      { key: 'power', type: 'number', label: 'Power', default: 0 },
      { key: 'cost', type: 'number', label: 'Qi Cost', default: 0 },
      { key: 'accuracy', type: 'number', label: 'Accuracy', default: 100 },
      { key: 'target', type: 'select', label: 'Target', options: ['Self', 'SingleEnemy', 'AllEnemies', 'SingleAlly', 'AllAllies'] },
      { key: 'description', type: 'string', label: 'Description' },
    ] },
  { id: 'items', label: 'Items', dir: 'items', icon: 'package', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'category', type: 'select', label: 'Category', options: ['Medicine', 'Weapon', 'Manual', 'Material', 'Key', 'Other'] },
      { key: 'effect', type: 'string', label: 'Effect' },
      { key: 'value', type: 'number', label: 'Value', default: 0 },
      { key: 'price', type: 'number', label: 'Price', default: 0 },
      { key: 'description', type: 'string', label: 'Description' },
    ] },
  { id: 'status', label: 'Status Effects', dir: 'status', icon: 'alert', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'type', type: 'select', label: 'Type', options: ['Buff', 'Debuff', 'Damage', 'Control'] },
      { key: 'duration', type: 'number', label: 'Duration (turns)', default: 3 },
      { key: 'statAffected', type: 'string', label: 'Stat Affected' },
      { key: 'modifier', type: 'number', label: 'Modifier %', default: 0 },
      { key: 'description', type: 'string', label: 'Description' },
    ] },
]

const DOTZUKI_TABLES: TemplateTable[] = [
  { id: 'heroes', label: 'Heroes', dir: 'heroes', icon: 'user', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'job', type: 'select', label: 'Job', options: ['Warrior', 'Mage', 'Rogue', 'Cleric', 'Ranger'] },
      { key: 'hp', type: 'number', label: 'HP', default: 100 },
      { key: 'mp', type: 'number', label: 'MP', default: 50 },
      { key: 'atk', type: 'number', label: 'ATK', default: 20 },
      { key: 'def', type: 'number', label: 'DEF', default: 15 },
      { key: 'spd', type: 'number', label: 'SPD', default: 10 },
      { key: 'element', type: 'select', label: 'Element', options: ['Fire', 'Ice', 'Lightning', 'Light', 'Dark', 'None'] },
      { key: 'skills', type: 'array', label: 'Skills' },
      // RON hooks (rules.ron): `ability` names a `kind: Ability` record
      // (fires on switch-in + per-action events), `heldItem` a `kind: Item`
      // record (its Residual hooks run after the holder's actions).
      { key: 'ability', type: 'string', label: 'Ability' },
      { key: 'heldItem', type: 'string', label: 'Held Item' },
    ] },
  { id: 'monsters', label: 'Monsters', dir: 'monsters', icon: 'ghost', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'hp', type: 'number', label: 'HP', default: 50 },
      { key: 'mp', type: 'number', label: 'MP', default: 10 },
      { key: 'atk', type: 'number', label: 'ATK', default: 15 },
      { key: 'def', type: 'number', label: 'DEF', default: 10 },
      { key: 'spd', type: 'number', label: 'SPD', default: 8 },
      { key: 'element', type: 'select', label: 'Element', options: ['Fire', 'Ice', 'Lightning', 'Light', 'Dark', 'None'] },
      { key: 'exp', type: 'number', label: 'EXP Reward', default: 10 },
      { key: 'gold', type: 'number', label: 'Gold Drop', default: 5 },
      { key: 'skills', type: 'array', label: 'Skills' },
    ] },
  { id: 'encounters', label: 'Encounters', dir: 'encounters', icon: 'swords', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'enemies', type: 'array', label: 'Enemies' },
      { key: 'trainer', type: 'boolean', label: 'Trainer', default: false },
      { key: 'money', type: 'number', label: 'Money', default: 0 },
    ] },
  { id: 'spells', label: 'Spells', dir: 'spells', icon: 'magic', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'type', type: 'select', label: 'Type', options: ['Attack', 'Heal', 'Buff', 'Debuff', 'Status'] },
      { key: 'element', type: 'select', label: 'Element', options: ['Fire', 'Ice', 'Lightning', 'Light', 'Dark', 'None'] },
      { key: 'power', type: 'number', label: 'Power', default: 30 },
      { key: 'mpCost', type: 'number', label: 'MP Cost', default: 5 },
      { key: 'target', type: 'select', label: 'Target', options: ['Self', 'SingleEnemy', 'AllEnemies', 'SingleAlly', 'AllAllies'] },
      { key: 'description', type: 'string', label: 'Description' },
    ] },
  { id: 'items', label: 'Items', dir: 'items', icon: 'package', idField: 'id',
    fields: [
      { key: 'id', type: 'string', label: 'ID', required: true },
      { key: 'name', type: 'string', label: 'Name', required: true },
      { key: 'type', type: 'select', label: 'Type', options: ['Potion', 'Equipment', 'Key', 'Treasure', 'Other'] },
      { key: 'healHp', type: 'number', label: 'Heal HP', default: 0 },
      { key: 'effect', type: 'string', label: 'Effect' },
      { key: 'value', type: 'number', label: 'Value', default: 0 },
      { key: 'price', type: 'number', label: 'Price', default: 10 },
    ] },
]

/** The create-a-project template catalog (ids are stable; the API matches by id). */
export const PROJECT_TEMPLATES: ProjectTemplate[] = [
  {
    id: 'empty',
    name: { en: 'Empty Project', zh: '空白项目' },
    description: {
      en: 'Start from scratch. Add your own tables and activities.',
      zh: '从零开始，自定义添加数据表和功能。',
    },
    icon: 'blank',
    tables: [],
    map: { mapsDir: 'maps', objects: 'objects.json' },
    assets: { roots: ['gfx'] },
  },
  {
    id: 'wuxia',
    name: { en: 'Wuxia RPG', zh: '武侠 RPG' },
    description: {
      en: 'Martial arts world with sects, internal/external skills, and five elements.',
      zh: '武林江湖，包含门派、内外功、五行相克。',
    },
    icon: 'sword',
    tables: WUXIA_TABLES,
    map: { mapsDir: 'maps', tileSize: 16, blockSize: 4, objects: 'objects.json' },
    assets: { roots: ['gfx'], extensions: ['.png', '.jpg', '.gif'] },
  },
  {
    id: 'dotzuki',
    name: { en: 'Generic JRPG', zh: '经典 JRPG' },
    description: {
      en: 'Classic turn-based RPG with heroes, monsters, spells, and equipment.',
      zh: '传统回合制 RPG，包含英雄、怪物、魔法、装备。',
    },
    icon: 'star',
    tables: DOTZUKI_TABLES,
    map: { mapsDir: 'maps', tileSize: 16, blockSize: 4, objects: 'objects.json' },
    assets: { roots: ['gfx'], extensions: ['.png', '.jpg', '.gif'] },
    // Battle-ready out of the box: Aria + Bryn (the whole heroes table is
    // the party, with switching) vs. any monster via
    // `@command("startBattle", "slime")` in a scene, and a stocked Item menu
    // (3 Potions). The `encounters` block arms enemy parties + trainer
    // battles: `@command("startBattle", "bug-catcher")` fights the seeded
    // trainer (Run blocked, pays 32 G on a win). The `levels` block arms
    // EXP/level growth (+5% per level,
    // 8·L³ curve): the seeded Slime pays 8 EXP on a win, heroes start at
    // level 1 (no `level` field on their records). Defaults cover
    // stats/skills fields — see docs/game-project-spec.md#what-jrpg-run-does.
    battle: {
      party: { table: 'heroes' },
      enemies: { table: 'monsters' },
      encounters: { table: 'encounters' },
      skills: { table: 'spells' },
      resource: 'mp',
      rules: 'data/rules.ron',
      items: { table: 'items', healField: 'healHp', starting: { potion: 3 } },
      levels: {
        expField: 'exp',
        levelField: 'level',
        curve: { base: 8, exponent: 3 },
        growth: 0.05,
        maxLevel: 100,
      },
    },
    // Shop-ready too: 100 G starting money (the seeded Potion costs 20 G) —
    // `@command("openShop", ["potion"])` opens a Buy/Sell shop in `dotzuki run`
    // (selling pays half the record price, floored).
    shop: { currency: 'G', startMoney: 100 },
  },
]

/**
 * Activity list written into `.dotzuki-editor.json`, delegated to the shared
 * Rust `dotzuki_runner::scaffold::build_project_skeleton` SSOT via WASM.
 */
export interface ScaffoldActivity {
  id: string
  type: string
  label: string
  icon: string
  enabled: boolean
  config: Record<string, unknown>
}

export function activitiesFor(tpl: ProjectTemplate): ScaffoldActivity[] {
  return scaffoldSkeletonViaWasm({
    name: tpl.id,
    tables: tpl.tables,
    map: tpl.map,
    assets: tpl.assets,
    creator: 'the Dotzuki Editor',
  }).config.activities as ScaffoldActivity[]
}

/** Default folder name derived from a game name ("My Game!" → "my-game"). */
export function slugify(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9-]/g, '-').replace(/^-+|-+$/g, '')
}

// A minimal scene so a fresh project has something openable on day one.
const MAIN_SCENE = `// main.scene — your game's first scene, written in the jrpg Game DSL.
// Scenes compile to JavaScript and run on the dotzuki-engine runtime.
//
// Where to look next:
//   - Maps pane → StartTown: a demo town map with its own tileset; its
//     script.scene shows up in the Scripts pane (per-map scenes live
//     next to their map under data/maps/).
//   - Story pane: your narrative bible (characters, quests, graph).
//   - Ask the in-editor AI assistant (✨) to sketch characters, quests
//     and scenes for you.

game_scene Main {
    @storylines {
        @speaker("Guide") {
            "Welcome to your new JRPG project!"
            "Open the StartTown map to see the demo content."
        }
    }
}
`

export interface ScaffoldOptions {
  /** Display name stored in .dotzuki-editor.json. */
  name: string
  /** Template id — must match PROJECT_TEMPLATES. */
  templateId: string
  /** Game data root, relative to the project dir (default './data'). */
  dataRoot?: string
  /** Graphics root, relative to the project dir (default './gfx'). */
  gfxRoot?: string
}

export interface ScaffoldResult {
  /** The config written to .dotzuki-editor.json. */
  config: {
    name: string
    dataRoot: string
    gfxRoot: string
    activities: ReturnType<typeof activitiesFor>
  }
  /** Sorted project-relative paths of every file written (not dirs). */
  files: string[]
}

/** Lay out a fresh project in `targetDir`; delegates the base skeleton to
 *  `dotzuki_runner::scaffold` via WASM and layers editor starter content. */
export function scaffoldProject(targetDir: string, opts: ScaffoldOptions): ScaffoldResult {
  const tpl = PROJECT_TEMPLATES.find(t => t.id === opts.templateId)
  if (!tpl) throw new Error(`Unknown template: ${opts.templateId}`)
  const dataRoot = opts.dataRoot ?? './data'
  const gfxRoot = opts.gfxRoot ?? './gfx'

  const skeleton = scaffoldSkeletonViaWasm({
    name: opts.name,
    dataRoot,
    gfxRoot,
    tables: tpl.tables,
    map: tpl.map,
    assets: tpl.assets,
    battle: tpl.battle,
    shop: tpl.shop,
    creator: 'the Dotzuki Editor',
    mainScene: MAIN_SCENE,
  })

  const config = skeleton.config as ScaffoldResult['config']

  const rootAbs = path.resolve(targetDir)
  fs.mkdirSync(rootAbs, { recursive: true })
  const realRoot = fs.realpathSync(rootAbs)

  const assertContained = (rel: string): string => {
    if (path.isAbsolute(rel) || /^[A-Za-z]:/.test(rel) || rel.includes('\\')) {
      throw new Error(`Scaffold path must be relative: ${rel}`)
    }
    const abs = path.resolve(rootAbs, rel)
    const diff = path.relative(rootAbs, abs)
    if (!diff || diff === '..' || diff.startsWith('..' + path.sep) || path.isAbsolute(diff)) {
      throw new Error(`Scaffold path escapes target directory: ${rel}`)
    }
    // Check every existing path component via lstat so dangling symlinks are rejected too.
    const parts = diff.split(path.sep).filter(Boolean)
    let cur = rootAbs
    for (const part of parts) {
      cur = path.join(cur, part)
      let st: fs.Stats
      try {
        st = fs.lstatSync(cur)
      } catch {
        break
      }
      if (st.isSymbolicLink()) {
        throw new Error(`Scaffold path must not traverse symbolic link: ${rel}`)
      }
    }
    return abs
  }

  const files: string[] = []
  const write = (rel: string, content: string | Buffer) => {
    const abs = assertContained(rel)
    const parent = path.dirname(abs)
    fs.mkdirSync(parent, { recursive: true })
    const realParent = fs.realpathSync(parent)
    const parentDiff = path.relative(realRoot, realParent)
    if (parentDiff === '..' || parentDiff.startsWith('..' + path.sep) || path.isAbsolute(parentDiff)) {
      throw new Error(`Scaffold parent resolves outside target directory: ${rel}`)
    }
    try {
      if (fs.lstatSync(abs).isSymbolicLink()) {
        throw new Error(`Scaffold target is a symbolic link: ${rel}`)
      }
    } catch (e: any) {
      if (e?.code !== 'ENOENT') throw e
    }
    fs.writeFileSync(abs, content)
    files.push(rel)
  }

  for (const dir of skeleton.dirs) {
    fs.mkdirSync(assertContained(dir), { recursive: true })
  }
  for (const f of skeleton.files) {
    write(f.path, f.content)
  }
  // Layer editor-specific starter content (demo map + tileset, sample records, story seeds).
  for (const f of starterFiles(tpl.id, dataRoot)) write(f.rel, f.content)

  return { config, files: files.sort() }
}
