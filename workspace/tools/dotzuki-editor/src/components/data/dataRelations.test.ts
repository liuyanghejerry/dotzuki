import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it, beforeEach } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import {
  extractForeignKeyOptions,
  extractRuntimeRecordIds,
  isRuntimeBackedForeignKey,
  resolveForeignKeyTable,
  parseAndValidateJsonField,
  validateJsonFields,
  parseRecordForSave,
  prepareRecordForForm,
} from './dataRelations'
import { validateDataSave } from '../../../server/api/dataValidate'
import { useProjectStore } from '@/stores/project'
import type { FieldDef, FieldType, TableDef } from '@/types'

const TABLES: TableDef[] = [
  { id: 'heroes', label: 'Heroes', dir: 'heroes', fields: [] },
  { id: 'monsters', label: 'Monsters', dir: 'monsters', fields: [] },
  { id: 'spells', label: 'Spells', dir: 'spells', fields: [] },
  { id: 'items', label: 'Items', dir: 'items', fields: [] },
  { id: 'encounters', label: 'Encounters', dir: 'encounters', fields: [] },
]

const BATTLE_CFG = {
  party: { table: 'heroes' },
  enemies: { table: 'monsters' },
  skills: { table: 'spells' },
  items: { table: 'items' },
  encounters: { table: 'encounters' },
}

describe('DataForm relational foreign-key resolution & JSON validation', () => {
  it('resolves foreign-key tables from battle config, explicit refTable, and conventions', () => {
    const skillsField: FieldDef = { key: 'skills', label: 'Skills', type: 'array' }
    expect(resolveForeignKeyTable(skillsField, TABLES, BATTLE_CFG, 'heroes')).toBe('spells')

    const enemiesField: FieldDef = { key: 'enemies', label: 'Enemies', type: 'array' }
    expect(resolveForeignKeyTable(enemiesField, TABLES, BATTLE_CFG, 'encounters')).toBe('monsters')

    const heldItemField: FieldDef = { key: 'heldItem', label: 'Held Item', type: 'string' }
    expect(resolveForeignKeyTable(heldItemField, TABLES, BATTLE_CFG, 'heroes')).toBe('items')

    const explicitField: FieldDef = { key: 'rewardRef', label: 'Reward', type: 'string', refTable: 'items' }
    expect(resolveForeignKeyTable(explicitField, TABLES, null, 'encounters')).toBe('items')
  })

  it('uses string filename stems for runtime-backed foreign-key options while preserving numeric custom non-runtime idFields', () => {
    const skillsField: FieldDef = { key: 'skills', label: 'Skills', type: 'array' }
    const target = resolveForeignKeyTable(skillsField, TABLES, BATTLE_CFG, 'heroes')
    expect(target).toBe('spells')
    expect(isRuntimeBackedForeignKey(skillsField, target, BATTLE_CFG)).toBe(true)

    const spellRows = [
      // Edited inner `id` ('flame') diverged from `fire.json` — runtime `Records::read` resolves `<dir>/fire.json`!
      { _file: 'fire.json', id: 'flame', name: 'Flame' },
      // Even when `1.json` has numeric `{ id: 1 }`, runtime battle relations MUST emit string `"1"` (never numeric `1`)!
      { _file: '1.json', id: 1, name: 'Slash' },
    ]
    const runtimeOpts = extractForeignKeyOptions(
      spellRows,
      TABLES.find(t => t.id === 'spells'),
      true,
    )
    expect(runtimeOpts).toEqual([
      { value: 'fire', id: 'fire', label: 'Flame' },
      { value: '1', id: '1', label: 'Slash' },
    ])

    // Custom non-runtime refTable in a non-runner Rust project (no `battleConfig`) honors custom `idField` AND numeric values
    const customTables: TableDef[] = [
      { id: 'npcs', label: 'NPCs', dir: 'npcs', idField: 'slug', fields: [] },
      { id: 'stages', label: 'Stages', dir: 'stages', idField: 'id', fields: [] },
    ]
    const mentorField: FieldDef = { key: 'mentor', label: 'Mentor', type: 'string', refTable: 'npcs' }
    const customTarget = resolveForeignKeyTable(mentorField, customTables, null, 'quests')
    expect(customTarget).toBe('npcs')
    expect(isRuntimeBackedForeignKey(mentorField, customTarget, null)).toBe(false)
    const customOpts = extractForeignKeyOptions(
      [{ _file: 'npc_01.json', slug: 'elder_lin', name: 'Elder Lin' }],
      customTables[0],
      false,
    )
    expect(customOpts).toEqual([{ value: 'elder_lin', id: 'elder_lin', label: 'Elder Lin' }])

    const stageIdsField: FieldDef = { key: 'stageIds', label: 'Stages', type: 'array', refTable: 'stages' }
    const stageTarget = resolveForeignKeyTable(stageIdsField, customTables, null, 'quests')
    expect(isRuntimeBackedForeignKey(stageIdsField, stageTarget, null)).toBe(false)
    const numericCustomOpts = extractForeignKeyOptions(
      [{ _file: '1.json', id: 1, name: 'Stage One' }],
      customTables[1],
      false,
    )
    expect(numericCustomOpts).toEqual([{ value: 1, id: '1', label: 'Stage One' }])

    // Map & Battle Rules encounter candidate extraction uses filename stems first
    expect(
      extractRuntimeRecordIds(
        [
          { _file: 'goblin_pack.json', id: 'pack_1' },
          { _file: 'slime_ambush.json' },
          { slug: 'fallback_slug' },
          { _file: 'broken.json', _error: 'parse error' },
        ],
        'slug',
      ),
    ).toEqual(['goblin_pack', 'slime_ambush', 'fallback_slug'])
  })

  it('catches malformed JSON and root-shape mismatches instead of silently swallowing errors', () => {
    const arrField: FieldDef = { key: 'skills', label: 'Skills', type: 'array' }
    const objField: FieldDef = { key: 'meta', label: 'Meta', type: 'object' }

    const badSyntax = parseAndValidateJsonField(arrField, '["slash", ')
    expect(badSyntax.ok).toBe(false)

    const wrongRootArr = parseAndValidateJsonField(arrField, '{"not":"an array"}')
    expect(wrongRootArr).toEqual({ ok: false, error: 'Expected a JSON array ([...])' })

    const wrongRootObj = parseAndValidateJsonField(objField, '[1, 2, 3]')
    expect(wrongRootObj).toEqual({ ok: false, error: 'Expected a JSON object ({...})' })

    const errors = validateJsonFields([arrField, objField], {
      skills: '["slash", "fire-bolt"]',
      meta: '{broken',
    })
    expect(errors.skills).toBeUndefined()
    expect(errors.meta).toBeTruthy()

    const refused = parseRecordForSave([arrField, objField], {
      skills: '["slash"]',
      meta: '{broken',
    })
    expect(refused.ok).toBe(false)

    const accepted = parseRecordForSave([arrField, objField], {
      skills: ['slash', 'fire-bolt'],
      meta: '{"tier": 2}',
    })
    expect(accepted).toEqual({
      ok: true,
      record: {
        skills: ['slash', 'fire-bolt'],
        meta: { tier: 2 },
      },
    })

    // Required `type: 'json'` fields reject `null`, `'null'`, `''`, and untouched defaults,
    // while optional `type: 'json'` fields still allow `null`!
    const reqJson: FieldDef = { key: 'config', label: 'Config', type: 'json', required: true }
    const optJson: FieldDef = { key: 'extra', label: 'Extra', type: 'json', required: false }
    const blankPrepared = prepareRecordForForm([reqJson, optJson], {})
    expect(blankPrepared.values.config).toBe('')
    expect(blankPrepared.values.extra).toBe('null')
    expect(parseRecordForSave([reqJson, optJson], blankPrepared.values).ok).toBe(false)
    expect(parseAndValidateJsonField(reqJson, 'null')).toEqual({
      ok: false,
      error: 'Required JSON field cannot be null',
    })
    expect(parseAndValidateJsonField(reqJson, null)).toEqual({
      ok: false,
      error: 'Required JSON field cannot be null',
    })
    expect(parseAndValidateJsonField(reqJson, '0')).toEqual({ ok: true, value: 0 })
    expect(parseAndValidateJsonField(reqJson, 'false')).toEqual({ ok: true, value: false })
    expect(parseAndValidateJsonField(optJson, 'null')).toEqual({ ok: true, value: null })
  })

  it('preserves numeric foreign-key arrays and quotes primitive JSON strings when preparing records for DataForm', () => {
    const fields: FieldDef[] = [
      { key: 'id', label: 'ID', type: 'string', required: true },
      { key: 'name', label: 'Name', type: 'string', required: true },
      { key: 'skills', label: 'Skills', type: 'array' },
      { key: 'payloadText', label: 'Payload Text', type: 'json' },
      { key: 'payloadBoolStr', label: 'Payload Bool String', type: 'json' },
      { key: 'payloadNumStr', label: 'Payload Num String', type: 'json' },
      { key: 'payloadNum', label: 'Payload Number', type: 'json' },
    ]

    const prepared = prepareRecordForForm(
      fields,
      {
        id: 'hero_1',
        name: 'Hero',
        skills: [1, 2],
        payloadText: 'hello',
        payloadBoolStr: 'true',
        payloadNumStr: '123',
        payloadNum: 42,
      },
      f => Boolean(resolveForeignKeyTable(f, TABLES, BATTLE_CFG, 'heroes')),
    )

    // Numeric FK IDs remain numbers `[1, 2]`, never coerced to `["1", "2"]`
    expect(prepared.rawJsonMode.skills).toBe(false)
    expect(prepared.values.skills).toEqual([1, 2])
    // JSON string values are serialized with quotes so JSON.parse preserves their string type!
    expect(prepared.values.payloadText).toBe('"hello"')
    expect(prepared.values.payloadBoolStr).toBe('"true"')
    expect(prepared.values.payloadNumStr).toBe('"123"')
    expect(prepared.values.payloadNum).toBe('42')

    // Editing an unrelated field and saving preserves `[1, 2]` AND all JSON primitive types!
    prepared.values.name = 'Hero Updated'
    const saved = parseRecordForSave(fields, prepared.values)
    expect(saved).toEqual({
      ok: true,
      record: {
        id: 'hero_1',
        name: 'Hero Updated',
        skills: [1, 2],
        payloadText: 'hello',
        payloadBoolStr: 'true',
        payloadNumStr: '123',
        payloadNum: 42,
      },
    })
  })

  it('validates that vertical-slice .dotzuki-editor.json uses valid editor FieldDefs and round-trips every starter record', () => {
    const validTypes = new Set<FieldType>([
      'string',
      'number',
      'boolean',
      'select',
      'multiselect',
      'array',
      'object',
      'json',
    ])
    const vsRoot = path.resolve(__dirname, '../../../../../examples/vertical-slice')
    const manifest = JSON.parse(
      fs.readFileSync(path.join(vsRoot, '.dotzuki-editor.json'), 'utf8'),
    )
    const dataAct = manifest.activities.find((a: any) => a.type === 'data')
    expect(dataAct).toBeTruthy()
    const tables: TableDef[] = dataAct.config.tables
    expect(tables.length).toBeGreaterThanOrEqual(5)

    for (const table of tables) {
      const idField = table.idField ?? 'id'
      expect(table.fields.some(f => f.key === idField)).toBe(true)
      for (const f of table.fields) {
        expect(typeof f.key).toBe('string')
        expect(f.key.length).toBeGreaterThan(0)
        expect((f as any).id).toBeUndefined()
        expect(validTypes.has(f.type)).toBe(true)
      }

      const tableDir = path.join(vsRoot, 'data', table.dir)
      const files = fs.readdirSync(tableDir).filter(fn => fn.endsWith('.json'))
      expect(files.length).toBeGreaterThan(0)
      for (const fileName of files) {
        const diskRec = JSON.parse(fs.readFileSync(path.join(tableDir, fileName), 'utf8'))
        const prepared = prepareRecordForForm(
          table.fields,
          diskRec,
          f => Boolean(resolveForeignKeyTable(f, tables, manifest.battle, table.id)),
        )
        const parsed = parseRecordForSave(table.fields, prepared.values)
        expect(parsed.ok).toBe(true)
        if (!parsed.ok) continue
        const validated = validateDataSave({
          idField,
          fileName,
          body: JSON.stringify(parsed.record),
          existing: [],
        })
        expect(validated.ok).toBe(true)
        if (validated.ok) {
          expect(validated.json).toEqual(diskRec)
        }
      }
    }
  })
})

describe('useProjectStore built-in fallback Settings activity', () => {
  beforeEach(() => setActivePinia(createPinia()))

  it('injects a fallback settings activity when an older .dotzuki-editor.json omits settings', () => {
    const store = useProjectStore()
    store.config = {
      name: 'LegacyProject',
      dataRoot: './data',
      activities: [
        { id: 'maps', label: 'Maps', icon: 'map', type: 'map', enabled: true, config: { mapsDir: 'maps' } },
      ],
    }
    expect(store.enabledActivities.map(a => a.type)).toEqual(['map', 'settings'])
    expect(store.getActivity('settings')?.type).toBe('settings')
  })

  it('does not duplicate settings when the project already has an enabled settings activity', () => {
    const store = useProjectStore()
    store.config = {
      name: 'ModernProject',
      dataRoot: './data',
      activities: [
        { id: 'maps', label: 'Maps', icon: 'map', type: 'map', enabled: true, config: { mapsDir: 'maps' } },
        { id: 'cfg', label: 'Config', icon: 'settings', type: 'settings', enabled: true, config: {} },
      ],
    }
    expect(store.enabledActivities.filter(a => a.type === 'settings')).toHaveLength(1)
    expect(store.enabledActivities.find(a => a.type === 'settings')?.id).toBe('cfg')
  })
})
