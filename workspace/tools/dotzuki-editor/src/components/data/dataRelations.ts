// ───────────────────────────────────────────────────────────────────────────
// dataRelations.ts — Pure relational foreign-key resolution and strict JSON
// field validation for schema-driven Data tables (`DataForm.vue`).
// ───────────────────────────────────────────────────────────────────────────
import type { FieldDef, FieldType, TableDef } from '@/types'

export const JSON_FIELD_TYPES: readonly FieldType[] = ['array', 'object', 'json']

const CONVENTIONAL_RELATIONS: Record<string, { battleKey?: string; fallbacks: string[] }> = {
  skills: { battleKey: 'skills', fallbacks: ['skills', 'spells', 'moves'] },
  skillIds: { battleKey: 'skills', fallbacks: ['skills', 'spells', 'moves'] },
  moves: { battleKey: 'skills', fallbacks: ['moves', 'skills', 'spells'] },
  enemies: { battleKey: 'enemies', fallbacks: ['enemies', 'monsters'] },
  enemyIds: { battleKey: 'enemies', fallbacks: ['enemies', 'monsters'] },
  monsters: { battleKey: 'enemies', fallbacks: ['monsters', 'enemies'] },
  party: { battleKey: 'party', fallbacks: ['party', 'heroes', 'characters'] },
  members: { battleKey: 'party', fallbacks: ['party', 'heroes', 'characters'] },
  heroes: { battleKey: 'party', fallbacks: ['heroes', 'party', 'characters'] },
  items: { battleKey: 'items', fallbacks: ['items'] },
  item: { battleKey: 'items', fallbacks: ['items'] },
  heldItem: { battleKey: 'items', fallbacks: ['items'] },
  drops: { battleKey: 'items', fallbacks: ['items'] },
  encounter: { battleKey: 'encounters', fallbacks: ['encounters'] },
  encounters: { battleKey: 'encounters', fallbacks: ['encounters'] },
}

export interface FkOption {
  value: string | number
  id: string
  label: string
}

/**
 * Determine whether a foreign-key relationship is backed by `dotzuki-runner`'s
 * `Records::read`, which resolves references by filename stem (`<dir>/<stem>.json`)
 * rather than internal `record[idField]`.
 */
export function isRuntimeBackedForeignKey(
  field: FieldDef,
  targetTableId: string | null,
  battleConfig?: Record<string, any> | null,
): boolean {
  if (!targetTableId) return false
  // Any zero-Rust runner project (declaring `battle` in `.dotzuki-editor.json`)
  // indexes all runtime data tables by `<dir>/<stem>.json`.
  if (battleConfig && typeof battleConfig === 'object') {
    return true
  }
  // Conventional runtime relation fields (`skills`, `enemies`, `heldItem`, …)
  return Boolean(CONVENTIONAL_RELATIONS[field.key])
}

/**
 * Build foreign-key picker options from `/api/data/list/:table` rows.
 * For runtime-backed relationships (`preferFileStem = true`), the string
 * filename stem (`fire.json` → `"fire"`, `1.json` → `"1"`) is always emitted
 * because `dotzuki-runner` reads foreign keys as strings via `as_str()` and
 * `dotzuki check` rejects numeric entries. Non-runtime custom relationships
 * (`preferFileStem = false`) preserve numeric `r[idField]` values (`1`).
 */
export function extractForeignKeyOptions(
  rows: Array<Record<string, any>>,
  tableDef: TableDef | undefined,
  preferFileStem: boolean,
  localize: (val: any) => string = v => String(v),
): FkOption[] {
  const idKey = tableDef?.idField ?? 'id'
  return rows
    .filter(r => r && !r._error)
    .map(r => {
      const fileStem =
        typeof r._file === 'string' && r._file.endsWith('.json')
          ? r._file.slice(0, -5)
          : ''
      const fieldVal = r[idKey]
      let rawId: unknown
      if (preferFileStem && fileStem) {
        rawId = fileStem
      } else {
        rawId =
          fieldVal !== undefined && fieldVal !== null && fieldVal !== ''
            ? fieldVal
            : fileStem
      }
      const value: string | number = preferFileStem
        ? String(rawId ?? '')
        : typeof rawId === 'number'
          ? rawId
          : String(rawId ?? '')
      const id = String(value)
      const rawName = r.name ?? r.title ?? id
      const label =
        typeof rawName === 'object' && rawName !== null
          ? localize(rawName)
          : String(rawName)
      return { value, id, label }
    })
    .filter(o => o.id.length > 0)
}

/**
 * Extract runtime-resolvable record IDs from `/api/data/list/:table` rows,
 * preferring the `.json` filename stem (`goblin_pack.json` → `"goblin_pack"`)
 * because `dotzuki-runner` resolves encounter, enemy, skill, hero, and item
 * records by filename stem, falling back to `row[idField]` (or `row.id`).
 */
export function extractRuntimeRecordIds(
  rows: Array<Record<string, unknown>>,
  idField = 'id',
): string[] {
  const out: string[] = []
  const seen = new Set<string>()
  for (const r of rows) {
    if (!r || r._error) continue
    const fileStem =
      typeof r._file === 'string' && r._file.endsWith('.json') ? r._file.slice(0, -5) : ''
    const fallbackVal = r[idField] ?? r.id
    const fallback =
      typeof fallbackVal === 'string'
        ? fallbackVal.trim()
        : typeof fallbackVal === 'number' && Number.isFinite(fallbackVal)
          ? String(fallbackVal)
          : ''
    const candidate = fileStem || fallback
    if (candidate && !seen.has(candidate)) {
      seen.add(candidate)
      out.push(candidate)
    }
  }
  return out
}

/**
 * Resolve which data table (if any) a field references as a foreign key.
 * Honors explicit `field.refTable`, then `project.battle` table wiring and
 * conventional JRPG relational field names (`skills`, `enemies`, `heldItem`, …).
 */
export function resolveForeignKeyTable(
  field: FieldDef,
  tables: TableDef[],
  battleConfig?: Record<string, any> | null,
  currentTableId?: string | null,
): string | null {
  if (field.type !== 'array' && field.type !== 'string') return null
  if (field.key === 'id') return null
  const known = new Set(tables.map(t => t.id))

  if (field.refTable && known.has(field.refTable)) {
    return field.refTable
  }

  const rule = CONVENTIONAL_RELATIONS[field.key]
  if (!rule) return null

  const candidates: string[] = []
  if (rule.battleKey && battleConfig?.[rule.battleKey]?.table) {
    candidates.push(String(battleConfig[rule.battleKey].table))
  }
  candidates.push(...rule.fallbacks)

  for (const cand of candidates) {
    if (known.has(cand) && !(field.type === 'string' && cand === currentTableId)) {
      return cand
    }
  }
  return null
}

/**
 * Validate a single JSON-typed field (`array` | `object` | `json`).
 * Returns `{ ok: true, value }` on valid JSON matching the expected root type,
 * or `{ ok: false, error }` instead of silently swallowing `JSON.parse` failures.
 */
export function parseAndValidateJsonField(
  field: FieldDef,
  raw: unknown,
): { ok: true; value: unknown } | { ok: false; error: string } {
  if (!JSON_FIELD_TYPES.includes(field.type)) {
    return { ok: true, value: raw }
  }

  if (typeof raw !== 'string') {
    if (raw === undefined || raw === null) {
      if (field.required && (field.type === 'json' || raw === null)) {
        return { ok: false, error: 'Required JSON field cannot be null' }
      }
      const fallback = field.type === 'array' ? [] : field.type === 'object' ? {} : null
      return { ok: true, value: fallback }
    }
    if (field.type === 'array' && !Array.isArray(raw)) {
      return { ok: false, error: 'Expected a JSON array ([...])' }
    }
    if (field.type === 'object' && (typeof raw !== 'object' || Array.isArray(raw))) {
      return { ok: false, error: 'Expected a JSON object ({...})' }
    }
    return { ok: true, value: raw }
  }

  const trimmed = raw.trim()
  if (!trimmed) {
    if (field.required) {
      return { ok: false, error: 'Required JSON field cannot be empty' }
    }
    const fallback = field.type === 'array' ? [] : field.type === 'object' ? {} : null
    return { ok: true, value: fallback }
  }

  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch (e) {
    return { ok: false, error: (e as Error).message }
  }

  if (parsed === null && field.required) {
    return { ok: false, error: 'Required JSON field cannot be null' }
  }
  if (field.type === 'array' && !Array.isArray(parsed)) {
    return { ok: false, error: 'Expected a JSON array ([...])' }
  }
  if (field.type === 'object' && (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed))) {
    return { ok: false, error: 'Expected a JSON object ({...})' }
  }
  return { ok: true, value: parsed }
}

/** Validate all JSON-typed fields in a draft form state (`key -> errorMessage`). */
export function validateJsonFields(
  fields: FieldDef[],
  values: Record<string, unknown>,
): Record<string, string> {
  const errors: Record<string, string> = {}
  for (const f of fields) {
    if (!JSON_FIELD_TYPES.includes(f.type)) continue
    const res = parseAndValidateJsonField(f, values[f.key])
    if (!res.ok) errors[f.key] = res.error
  }
  return errors
}

/**
 * Prepare a record's field values for `DataForm` local editing:
 * - Foreign-key `array` fields preserve original primitive element types
 *   (`string | number`) in picker mode so numeric IDs like `[1, 2]` are not
 *   rewritten as `["1", "2"]` on save.
 * - Non-null `array` / `object` / `json` textarea fields are always formatted
 *   with `JSON.stringify(raw, null, 2)` regardless of primitive type, so JSON
 *   strings like `"hello"`, `"true"`, or `"123"` remain quoted and round-trip
 *   losslessly through `JSON.parse`.
 */
export function prepareRecordForForm(
  fields: FieldDef[],
  record: Record<string, unknown>,
  hasForeignKey: (field: FieldDef) => boolean = () => false,
): { values: Record<string, any>; rawJsonMode: Record<string, boolean> } {
  const values: Record<string, any> = {}
  const rawJsonMode: Record<string, boolean> = {}

  for (const f of fields) {
    const raw = record[f.key]
    const fk = hasForeignKey(f)
    if (f.type === 'array' && fk) {
      if (Array.isArray(raw) && raw.every(x => typeof x === 'string' || typeof x === 'number')) {
        values[f.key] = [...raw]
        rawJsonMode[f.key] = false
      } else if (raw === undefined || raw === null) {
        values[f.key] = []
        rawJsonMode[f.key] = false
      } else {
        // Non-primitive array elements (e.g. structured drop objects) → open in Raw JSON mode.
        values[f.key] = JSON.stringify(raw, null, 2)
        rawJsonMode[f.key] = true
      }
    } else if (JSON_FIELD_TYPES.includes(f.type)) {
      if (raw === undefined || raw === null) {
        values[f.key] =
          f.type === 'array'
            ? '[]'
            : f.type === 'object'
              ? '{}'
              : raw === null
                ? 'null'
                : f.required
                  ? ''
                  : 'null'
      } else {
        values[f.key] = JSON.stringify(raw, null, 2)
      }
    } else {
      values[f.key] = raw
    }
  }

  return { values, rawJsonMode }
}

/** Build the clean record payload for save, refusing if any JSON field fails validation. */
export function parseRecordForSave(
  fields: FieldDef[],
  values: Record<string, unknown>,
): { ok: true; record: Record<string, unknown> } | { ok: false; errors: Record<string, string> } {
  const errors: Record<string, string> = {}
  const record: Record<string, unknown> = {}
  for (const f of fields) {
    const res = parseAndValidateJsonField(f, values[f.key])
    if (!res.ok) {
      errors[f.key] = res.error
    } else {
      record[f.key] = res.value
    }
  }
  if (Object.keys(errors).length > 0) return { ok: false, errors }
  return { ok: true, record }
}
