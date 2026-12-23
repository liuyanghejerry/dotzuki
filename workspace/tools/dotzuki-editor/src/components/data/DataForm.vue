<template>
  <form @submit.prevent="handleSave" class="flex flex-col h-full">
    <div class="flex items-center justify-between px-4 py-3 border-b border-border bg-surface shrink-0">
      <h3 class="text-sm font-semibold text-ink-secondary">
        {{ isNew ? $t('data.newRecord') : $t('data.editRecord') }}
      </h3>
      <button
        type="button"
        @click="$emit('cancel')"
        class="text-ink-faint hover:text-ink-body text-lg leading-none"
        :aria-label="$t('common.close')"
      >&times;</button>
    </div>

    <div class="flex-1 overflow-y-auto px-4 py-3 space-y-4">
      <div
        v-for="field in fields"
        :key="field.key"
        class="space-y-1"
        :class="field.width ? `col-span-${field.width}` : ''"
        @focusin="focusedField = field"
      >
        <div class="flex items-center justify-between gap-2">
          <label :for="`field-${field.key}`" class="block text-xs font-medium text-ink-muted">
            {{ localize(field.label) }}
            <span v-if="field.required" class="text-danger-ink ml-0.5">*</span>
          </label>
          <div v-if="fkTargetFor(field) && field.type === 'array'" class="flex items-center gap-1.5">
            <span class="text-micro text-accent-ink">{{ $t('data.foreignKeyTable', { table: fkTargetFor(field) }) }}</span>
            <button
              type="button"
              @click="toggleRawJsonMode(field)"
              class="text-micro px-1.5 py-0.5 rounded-control bg-raised hover:bg-overlay text-ink-secondary"
            >{{ rawJsonMode[field.key] ? $t('data.pickerMode') : $t('data.rawJsonMode') }}</button>
          </div>
        </div>

        <!-- string (with optional foreign-key datalist) -->
        <template v-if="field.type === 'string'">
          <input
            :id="`field-${field.key}`"
            v-model="local[field.key]"
            type="text"
            :list="fkTargetFor(field) ? `fk-list-${field.key}` : undefined"
            :required="field.required"
            class="w-full px-3 py-2 bg-surface border border-border rounded-control text-ink text-sm
                   placeholder-ink-faint focus:outline-none focus:border-accent-strong focus:ring-1 focus:ring-accent-strong/30"
          />
          <datalist v-if="fkTargetFor(field)" :id="`fk-list-${field.key}`">
            <option v-for="opt in fkOptionsFor(field)" :key="opt.id" :value="opt.id">{{ opt.label }}</option>
          </datalist>
        </template>

        <!-- number -->
        <input
          v-else-if="field.type === 'number'"
          :id="`field-${field.key}`"
          v-model.number="local[field.key]"
          type="number"
          :required="field.required"
          class="w-full px-3 py-2 bg-surface border border-border rounded-control text-ink text-sm
                 placeholder-ink-faint focus:outline-none focus:border-accent-strong focus:ring-1 focus:ring-accent-strong/30"
        />

        <!-- boolean -->
        <label
          v-else-if="field.type === 'boolean'"
          class="flex items-center gap-2 cursor-pointer"
        >
          <input
            :id="`field-${field.key}`"
            v-model="local[field.key]"
            type="checkbox"
            class="w-4 h-4 rounded-control border-border-strong bg-surface text-accent-strong
                   focus:ring-accent-strong/30 focus:ring-offset-0"
          />
          <span class="text-sm text-ink-muted">{{ local[field.key] ? $t('common.yes') : $t('common.no') }}</span>
        </label>

        <!-- select -->
        <select
          v-else-if="field.type === 'select'"
          :id="`field-${field.key}`"
          v-model="local[field.key]"
          :required="field.required"
          class="w-full px-3 py-2 bg-surface border border-border rounded-control text-ink text-sm
                 focus:outline-none focus:border-accent-strong focus:ring-1 focus:ring-accent-strong/30"
        >
          <option value="" disabled>{{ $t('data.selectPlaceholder') }}</option>
          <option v-for="opt in field.options" :key="opt" :value="opt">{{ opt }}</option>
        </select>

        <!-- multiselect -->
        <div v-else-if="field.type === 'multiselect'" class="space-y-1 pl-1">
          <label
            v-for="opt in field.options"
            :key="opt"
            class="flex items-center gap-2 cursor-pointer"
          >
            <input
              type="checkbox"
              :checked="(local[field.key] as unknown[])?.includes(opt)"
              @change="toggleMulti(field.key, opt)"
              class="w-4 h-4 rounded-control border-border-strong bg-surface text-accent-strong
                     focus:ring-accent-strong/30 focus:ring-offset-0"
            />
            <span class="text-sm text-ink-body">{{ opt }}</span>
          </label>
        </div>

        <!-- Foreign-key relational array picker (e.g. skills, enemies) -->
        <div
          v-else-if="field.type === 'array' && fkTargetFor(field) && !rawJsonMode[field.key]"
          class="rounded-control border border-border bg-surface p-2.5 space-y-2"
          :data-testid="`fk-picker-${field.key}`"
        >
          <!-- Current ordered items (supports duplicate entries for encounter enemy lists!) -->
          <div v-if="fkArrayValues(field.key).length" class="flex flex-wrap gap-1.5">
            <span
              v-for="(item, idx) in fkArrayValues(field.key)"
              :key="`${item}-${idx}`"
              class="inline-flex items-center gap-1 px-2 py-0.5 rounded-pill text-xs font-mono border"
              :class="isKnownFkId(field, item)
                ? 'bg-accent-surface border-accent-deep/40 text-accent-ink-strong'
                : 'bg-warning-surface border-warning-deep/40 text-warning-ink-strong'"
            >
              <span>{{ item }}</span>
              <button
                type="button"
                @click="removeFkAt(field.key, idx)"
                class="text-ink-faint hover:text-danger-ink leading-none"
                :aria-label="$t('common.delete')"
              >&times;</button>
            </span>
          </div>
          <div v-else class="text-xs text-ink-faint">{{ $t('common.none') }}</div>

          <!-- Add from linked table -->
          <div class="flex items-center gap-1.5">
            <select
              v-model="pendingFkPick[field.key]"
              @change="addPendingFk(field.key)"
              class="flex-1 bg-inset border border-border rounded-control px-2 py-1 text-xs text-ink focus:outline-none focus:border-accent-strong"
            >
              <option value="">{{ $t('data.addRefPlaceholder') }}</option>
              <option v-for="opt in fkOptionsFor(field)" :key="opt.id" :value="opt.id">
                {{ opt.id }}{{ opt.label && opt.label !== opt.id ? ` — ${opt.label}` : '' }}
              </option>
            </select>
          </div>
        </div>

        <!-- array / object / json → validated textarea -->
        <div v-else-if="jsonTypes.includes(field.type)" class="space-y-1">
          <textarea
            :id="`field-${field.key}`"
            v-model="local[field.key]"
            rows="5"
            @input="validateSingleField(field)"
            class="w-full px-3 py-2 bg-surface border rounded-control text-ink text-sm font-mono
                   focus:outline-none resize-y"
            :class="jsonErrors[field.key]
              ? 'border-danger focus:border-danger'
              : 'border-border focus:border-accent-strong focus:ring-1 focus:ring-accent-strong/30'"
          />
          <p
            v-if="jsonErrors[field.key]"
            :data-testid="`json-error-${field.key}`"
            class="text-xs text-danger-ink"
          >{{ $t('data.invalidJson', { error: jsonErrors[field.key] }) }}</p>
        </div>
      </div>

      <!-- Field description -->
      <p
        v-if="focusedField?.description"
        class="text-xs text-ink-faint mt-3 border-t border-border-subtle pt-3"
      >{{ localize(focusedField.description) }}</p>
    </div>

    <!-- Footer -->
    <div class="flex items-center justify-between px-4 py-3 border-t border-border bg-surface shrink-0">
      <button
        v-if="!isNew"
        type="button"
        @click="$emit('delete')"
        class="px-3 py-1.5 text-sm rounded-control text-danger-ink hover:text-danger-ink-strong hover:bg-danger-surface transition-colors"
      >
        {{ $t('data.delete') }}
      </button>
      <span v-else />

      <div class="flex items-center gap-2">
        <button
          type="button"
          @click="$emit('cancel')"
          class="px-3 py-1.5 text-sm rounded-control text-ink-muted hover:text-ink-secondary transition-colors"
        >
          {{ $t('data.cancel') }}
        </button>
        <button
          type="submit"
          :disabled="saving || hasJsonErrors"
          class="px-4 py-1.5 text-sm rounded-control bg-accent text-white font-medium
                 hover:bg-accent-strong disabled:opacity-50 disabled:cursor-not-allowed
                 transition-colors inline-flex items-center gap-2"
        >
          <span
            v-if="saving"
            class="inline-block w-3 h-3 border-2 border-white/30 border-t-white rounded-pill animate-spin"
          />
          {{ saving ? $t('data.saving') : $t('data.save') }}
        </button>
      </div>
    </div>
  </form>
</template>

<script setup lang="ts">
import { ref, computed, watch, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useLocalize } from '@/composables/useLocalize'
import { useProjectStore } from '@/stores/project'
import { useDataActivity } from '@/composables/useDataActivity'
import {
  JSON_FIELD_TYPES,
  parseAndValidateJsonField,
  parseRecordForSave,
  resolveForeignKeyTable,
} from './dataRelations'
import type { FieldDef, FieldType } from '@/types'

interface FkOption { id: string; label: string }

const { t } = useI18n()
const { localize } = useLocalize()
const project = useProjectStore()
const { tables, selectedTableId } = useDataActivity()

const jsonTypes: readonly FieldType[] = JSON_FIELD_TYPES

const props = withDefaults(defineProps<{
  record: Record<string, unknown>
  fields: FieldDef[]
  saving?: boolean
  isNew?: boolean
}>(), {
  saving: false,
  isNew: false,
})

const emit = defineEmits<{
  save: [record: Record<string, unknown>]
  delete: []
  cancel: []
}>()

const local = ref<Record<string, any>>({})
const jsonErrors = ref<Record<string, string>>({})
const rawJsonMode = ref<Record<string, boolean>>({})
const pendingFkPick = ref<Record<string, string>>({})
const fkOptionsCache = ref<Record<string, FkOption[]>>({})
const focusedField = ref<FieldDef | null>(null)

const hasJsonErrors = computed(() => Object.keys(jsonErrors.value).length > 0)

function fkTargetFor(field: FieldDef): string | null {
  return resolveForeignKeyTable(field, tables.value, project.config?.battle, selectedTableId.value)
}

function fkOptionsFor(field: FieldDef): FkOption[] {
  const target = fkTargetFor(field)
  return target ? (fkOptionsCache.value[target] ?? []) : []
}

function isKnownFkId(field: FieldDef, id: string): boolean {
  const opts = fkOptionsFor(field)
  return opts.length === 0 || opts.some(o => o.id === id)
}

async function ensureFkOptionsLoaded() {
  const targets = new Set<string>()
  for (const f of props.fields) {
    const target = fkTargetFor(f)
    if (target) targets.add(target)
  }
  for (const tableId of targets) {
    if (fkOptionsCache.value[tableId]) continue
    try {
      const resp = await fetch(`api/data/list/${encodeURIComponent(tableId)}`)
      if (!resp.ok) continue
      const rows = (await resp.json()) as Array<Record<string, any>>
      const tableDef = tables.value.find(tb => tb.id === tableId)
      const idKey = tableDef?.idField ?? 'id'
      fkOptionsCache.value[tableId] = rows
        .map(r => {
          const id = String(r[idKey] ?? String(r._file ?? '').replace(/\.json$/, ''))
          const rawName = r.name ?? r.title ?? id
          const label = typeof rawName === 'object' && rawName !== null
            ? localize(rawName)
            : String(rawName)
          return { id, label }
        })
        .filter(o => o.id)
    } catch { /* best effort */ }
  }
}

function syncLocal() {
  const copy: Record<string, any> = {}
  const nextRawMode: Record<string, boolean> = {}
  jsonErrors.value = {}
  for (const f of props.fields) {
    const raw = props.record[f.key]
    const fk = fkTargetFor(f)
    if (f.type === 'array' && fk) {
      if (Array.isArray(raw) && raw.every(x => typeof x === 'string' || typeof x === 'number')) {
        copy[f.key] = raw.map(String)
        nextRawMode[f.key] = false
      } else if (raw === undefined || raw === null) {
        copy[f.key] = []
        nextRawMode[f.key] = false
      } else {
        // Non-primitive array elements (e.g. structured drop objects) → open in Raw JSON mode.
        copy[f.key] = typeof raw === 'string' ? raw : JSON.stringify(raw, null, 2)
        nextRawMode[f.key] = true
      }
    } else if (jsonTypes.includes(f.type) && typeof raw === 'object' && raw !== null) {
      copy[f.key] = JSON.stringify(raw, null, 2)
    } else if (jsonTypes.includes(f.type) && (raw === undefined || raw === null)) {
      copy[f.key] = f.type === 'array' ? '[]' : f.type === 'object' ? '{}' : 'null'
    } else {
      copy[f.key] = raw
    }
  }
  rawJsonMode.value = nextRawMode
  local.value = copy
  void ensureFkOptionsLoaded()
}

onMounted(syncLocal)
watch(() => [props.record, props.fields], syncLocal, { deep: true })

function fkArrayValues(key: string): string[] {
  const cur = local.value[key]
  if (Array.isArray(cur)) return cur.map(String)
  return []
}

function addPendingFk(key: string) {
  const picked = pendingFkPick.value[key]
  if (!picked) return
  const cur = fkArrayValues(key)
  local.value[key] = [...cur, picked]
  pendingFkPick.value[key] = ''
}

function removeFkAt(key: string, idx: number) {
  const cur = fkArrayValues(key)
  cur.splice(idx, 1)
  local.value[key] = cur
}

function toggleRawJsonMode(field: FieldDef) {
  const key = field.key
  if (rawJsonMode.value[key]) {
    // Switching Raw JSON -> Picker: only switch if valid string/number array
    const res = parseAndValidateJsonField(field, local.value[key])
    if (!res.ok) {
      jsonErrors.value[key] = res.error
      return
    }
    if (Array.isArray(res.value) && res.value.every(x => typeof x === 'string' || typeof x === 'number')) {
      local.value[key] = res.value.map(String)
      delete jsonErrors.value[key]
      rawJsonMode.value[key] = false
    }
  } else {
    local.value[key] = JSON.stringify(fkArrayValues(key), null, 2)
    delete jsonErrors.value[key]
    rawJsonMode.value[key] = true
  }
}

function validateSingleField(field: FieldDef) {
  const res = parseAndValidateJsonField(field, local.value[field.key])
  if (!res.ok) {
    jsonErrors.value = { ...jsonErrors.value, [field.key]: res.error }
  } else if (jsonErrors.value[field.key]) {
    const next = { ...jsonErrors.value }
    delete next[field.key]
    jsonErrors.value = next
  }
}

function toggleMulti(key: string, opt: string) {
  const arr: unknown[] = local.value[key] ?? []
  const idx = arr.indexOf(opt)
  local.value[key] = idx >= 0 ? arr.filter((_, i) => i !== idx) : [...arr, opt]
}

function handleSave() {
  const parsed = parseRecordForSave(props.fields, local.value)
  if (!parsed.ok) {
    jsonErrors.value = parsed.errors
    return
  }
  jsonErrors.value = {}
  emit('save', parsed.record)
}
</script>
