import { describe, expect, it, beforeEach } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import {
  resolveForeignKeyTable,
  parseAndValidateJsonField,
  validateJsonFields,
  parseRecordForSave,
} from './dataRelations'
import { useProjectStore } from '@/stores/project'
import type { FieldDef, TableDef } from '@/types'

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
