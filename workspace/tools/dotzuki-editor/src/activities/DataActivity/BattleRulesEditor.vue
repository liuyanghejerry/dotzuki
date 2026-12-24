<template>
  <div class="h-full flex flex-col bg-canvas text-ink">
    <!-- Top toolbar -->
    <div class="flex flex-wrap items-center gap-3 px-4 py-2.5 border-b border-border bg-surface shrink-0">
      <div class="min-w-0">
        <div class="flex items-center gap-2">
          <span class="text-sm font-semibold text-ink-body">⚔ {{ $t('data.rulesTitle') }}</span>
          <span class="text-xs font-mono text-ink-faint">{{ rulesPath }}</span>
          <span v-if="dirty" class="text-micro px-1.5 py-0.5 rounded-control bg-warning-surface text-warning-ink font-medium">
            {{ $t('script.unsaved') }}
          </span>
        </div>
        <p class="text-tiny text-ink-faint truncate">{{ $t('data.rulesSubtitle') }}</p>
      </div>

      <div class="flex-1" />

      <!-- Live RON validation badge -->
      <span
        data-testid="rules-validation-badge"
        class="text-xs px-2 py-0.5 rounded-pill font-medium"
        :class="diagnostics.length === 0
          ? 'bg-success-surface text-success-ink-strong'
          : 'bg-danger-surface text-danger-ink-strong'"
      >
        {{ diagnostics.length === 0 ? `✓ ${$t('data.validRules')}` : `⚠ ${$t('data.invalidRules', { n: diagnostics.length })}` }}
      </span>

      <button
        @click="runDeepCheck"
        :disabled="checkingProject"
        data-testid="rules-deep-check"
        class="px-3 py-1 text-xs rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-50"
      >🔍 {{ checkingProject ? $t('data.checkingProject') : $t('data.checkProject') }}</button>

      <button
        @click="saveRules"
        :disabled="saving || diagnostics.length > 0 || (!dirty && exists)"
        data-testid="rules-save"
        class="px-3.5 py-1 text-xs font-medium rounded-control bg-accent text-white hover:bg-accent-strong disabled:opacity-40"
      >{{ saving ? $t('data.saving') : $t('data.save') }}</button>
    </div>

    <!-- Error / diagnostics strip -->
    <div
      v-if="errorMsg || diagnostics.length > 0"
      class="px-4 py-2 border-b border-border bg-danger-surface text-xs text-danger-ink space-y-0.5 max-h-28 overflow-y-auto shrink-0"
    >
      <div v-if="errorMsg" class="font-medium">{{ errorMsg }}</div>
      <div v-for="(d, i) in diagnostics" :key="i" class="font-mono text-tiny">• {{ d }}</div>
    </div>

    <!-- Deep project check summary -->
    <div
      v-if="projectCheckReport"
      class="px-4 py-2 border-b border-border bg-surface-deep text-xs flex items-start gap-2 max-h-32 overflow-y-auto shrink-0"
    >
      <div class="flex-1 space-y-0.5">
        <div :class="projectCheckReport.ok ? 'text-success-ink font-medium' : 'text-danger-ink font-medium'">
          {{ projectCheckReport.ok
            ? `✓ Deep Check passed (${projectCheckReport.total_warnings ?? 0} warnings)`
            : `✗ Deep Check found ${projectCheckReport.total_errors} error(s)` }}
        </div>
        <div
          v-for="(msg, idx) in flattenedCheckMessages"
          :key="idx"
          class="font-mono text-micro text-ink-muted"
        >{{ msg }}</div>
      </div>
      <button @click="projectCheckReport = null" class="text-ink-faint hover:text-ink-body">✕</button>
    </div>

    <!-- Main studio split: Left = Visual Type Matrix + Monte Carlo Simulator, Right = .ron CodeMirror -->
    <div class="flex-1 flex min-h-0 overflow-hidden">
      <!-- Left visual column -->
      <div class="w-1/2 min-w-[340px] border-r border-border overflow-y-auto p-4 space-y-5 bg-surface/40">
        <!-- Type-Chart Multiplier Matrix -->
        <section class="rounded-card border border-border bg-surface p-3.5 space-y-3">
          <div class="flex items-center justify-between gap-2">
            <div>
              <h3 class="text-xs font-semibold text-ink-body uppercase tracking-wider">{{ $t('data.typeMatrix') }}</h3>
              <p class="text-micro text-ink-faint mt-0.5">{{ $t('data.cycleHint') }}</p>
            </div>
            <form @submit.prevent="addType" class="flex items-center gap-1.5">
              <input
                v-model="newTypeName"
                :placeholder="$t('data.newTypePlaceholder')"
                class="w-32 px-2 py-1 text-xs bg-inset border border-border rounded-control text-ink placeholder-ink-faint focus:outline-none focus:border-accent-strong"
              />
              <button
                type="submit"
                :disabled="!newTypeName.trim()"
                class="px-2.5 py-1 text-xs rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-40"
              >＋ {{ $t('data.addType') }}</button>
            </form>
          </div>

          <div v-if="types.length === 0" class="text-xs text-ink-faint py-3 text-center">
            {{ $t('common.none') }}
          </div>
          <div v-else class="overflow-x-auto">
            <table class="border-collapse text-xs">
              <thead>
                <tr>
                  <th class="p-1.5 text-micro font-mono text-ink-faint text-left border-b border-border">ATK \ DEF</th>
                  <th
                    v-for="defT in types"
                    :key="defT"
                    class="p-1.5 text-tiny font-medium text-ink-secondary border-b border-border text-center min-w-[52px]"
                  >
                    <div class="inline-flex items-center gap-1">
                      <span>{{ defT }}</span>
                      <button
                        type="button"
                        @click="removeType(defT)"
                        class="text-ink-disabled hover:text-danger-ink text-micro leading-none"
                        :title="$t('common.delete')"
                      >×</button>
                    </div>
                  </th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="atkT in types" :key="atkT">
                  <td class="p-1.5 text-tiny font-medium text-ink-secondary border-r border-border whitespace-nowrap">
                    {{ atkT }}
                  </td>
                  <td
                    v-for="defT in types"
                    :key="defT"
                    class="p-0.5 text-center"
                  >
                    <button
                      type="button"
                      :data-testid="`matrix-cell-${atkT}-${defT}`"
                      @click="cycleMultiplier(atkT, defT)"
                      class="w-full px-1.5 py-1 rounded-control text-tiny font-mono border transition-colors"
                      :class="cellBadgeClass(getMult(atkT, defT))"
                      :title="`${atkT} → ${defT}`"
                    >{{ formatMult(getMult(atkT, defT)) }}</button>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>

          <!-- Declared stats / resources / effects summary pills -->
          <div class="flex flex-wrap gap-2 pt-2 border-t border-border-subtle text-micro text-ink-muted">
            <span>stats: <strong class="font-mono text-ink-body">{{ stats.join(', ') || '—' }}</strong></span>
            <span>·</span>
            <span>resources: <strong class="font-mono text-ink-body">{{ resources.join(', ') || '—' }}</strong></span>
            <span>·</span>
            <span>effects: <strong class="font-mono text-ink-body">{{ effectsCount }}</strong></span>
          </div>
        </section>

        <!-- Monte Carlo Battle Balance Simulator -->
        <section class="rounded-card border border-border bg-surface p-3.5 space-y-3">
          <h3 class="text-xs font-semibold text-ink-body uppercase tracking-wider">🎲 {{ $t('data.simTitle') }}</h3>
          <form @submit.prevent="runSimulation" class="flex flex-wrap items-center gap-2">
            <input
              v-model="simEncounter"
              list="rules-sim-encounters"
              :placeholder="$t('data.simEncounterPlaceholder')"
              class="flex-1 min-w-[140px] px-2.5 py-1 text-xs bg-inset border border-border rounded-control text-ink placeholder-ink-faint font-mono focus:outline-none focus:border-accent-strong"
            />
            <datalist id="rules-sim-encounters">
              <option v-for="c in encounterCandidates" :key="c" :value="c" />
            </datalist>
            <label class="flex items-center gap-1 text-xs text-ink-muted">
              {{ $t('data.simRuns') }}
              <input
                v-model.number="simRuns"
                type="number"
                min="10"
                max="2000"
                class="w-16 px-1.5 py-1 text-xs bg-inset border border-border rounded-control text-ink text-right"
              />
            </label>
            <button
              type="submit"
              :disabled="simulating || !simEncounter.trim()"
              data-testid="run-battle-sim"
              class="px-3 py-1 text-xs font-medium rounded-control bg-accent text-white hover:bg-accent-strong disabled:opacity-40"
            >{{ simulating ? $t('data.simRunning') : $t('data.simRunBtn') }}</button>
          </form>

          <p v-if="simError" class="text-xs text-danger-ink">{{ simError }}</p>

          <div v-if="simReport" class="space-y-2 pt-1">
            <div class="grid grid-cols-3 gap-2">
              <div class="rounded-control bg-canvas p-2 border border-border-subtle">
                <div class="text-micro text-ink-faint">{{ $t('data.simWinRate') }}</div>
                <div
                  class="text-sm font-semibold tabular-nums"
                  :class="simReport.win_rate >= 0.5 ? 'text-success-ink' : 'text-warning-ink'"
                >{{ (simReport.win_rate * 100).toFixed(1) }}%</div>
              </div>
              <div class="rounded-control bg-canvas p-2 border border-border-subtle">
                <div class="text-micro text-ink-faint">{{ $t('data.simAvgTurns') }}</div>
                <div class="text-sm font-semibold text-ink tabular-nums">
                  {{ Number(simReport.turns_avg).toFixed(1) }}
                  <span class="text-micro font-normal text-ink-faint">(p95 {{ simReport.turns_p95 }})</span>
                </div>
              </div>
              <div class="rounded-control bg-canvas p-2 border border-border-subtle">
                <div class="text-micro text-ink-faint">{{ $t('data.simHpLeft') }}</div>
                <div class="text-sm font-semibold text-ink tabular-nums">
                  {{ Number(simReport.avg_remaining_hp_pct).toFixed(1) }}%
                </div>
              </div>
            </div>

            <div
              v-if="simReport.balance_warnings?.length"
              class="rounded-control bg-warning-surface border border-warning-deep/30 p-2 space-y-0.5 text-tiny text-warning-ink-strong"
            >
              <div v-for="(w, wi) in simReport.balance_warnings" :key="wi">⚠ {{ w }}</div>
            </div>

            <div v-if="Object.keys(simReport.skill_usage_counts ?? {}).length" class="text-micro text-ink-muted font-mono">
              skills:
              <span
                v-for="([sk, cnt]) in Object.entries(simReport.skill_usage_counts)"
                :key="sk"
                class="inline-block mr-2 px-1.5 py-0.5 rounded-control bg-raised text-ink-secondary"
              >{{ sk }} ×{{ cnt }}</span>
            </div>
          </div>
        </section>
      </div>

      <!-- Right column: CodeMirror `.ron` editor -->
      <div class="flex-1 min-w-0 flex flex-col overflow-hidden">
        <div ref="editorContainer" class="flex-1 overflow-hidden" />
      </div>
    </div>
  </div>
</template>

<script lang="ts">
interface CachedRulesDraft {
  rulesPath: string
  exists: boolean
  content: string
  savedContent: string
  parsed: any
  diagnostics: string[]
  parsedInSync: boolean
}
// Persist unsaved rules.ron drafts across activity navigation (keyed by project root).
const rulesDraftCache = new Map<string, CachedRulesDraft>()
</script>

<script setup lang="ts">
import { ref, computed, watch, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { basicSetup } from 'codemirror'
import { lightCodeTheme } from '@/composables/codeTheme'
import { ronLanguage, ronFold } from '@/composables/useRonMode'
import { useProjectStore } from '@/stores/project'

interface TypeEdge {
  atk: string
  def: string
  mult: [number, number]
}

const props = withDefaults(defineProps<{ active?: boolean }>(), {
  active: true,
})

const project = useProjectStore()

const rulesPath = ref('data/rules.ron')
const exists = ref(false)
const content = ref('')
const savedContent = ref('')
const saving = ref(false)
const errorMsg = ref('')

const stats = ref<string[]>([])
const types = ref<string[]>([])
const resources = ref<string[]>([])
const edges = ref<TypeEdge[]>([])
const effectsCount = ref(0)
const diagnostics = ref<string[]>([])

const newTypeName = ref('')

// Deep check state
const checkingProject = ref(false)
const projectCheckReport = ref<any | null>(null)
const flattenedCheckMessages = computed<string[]>(() => {
  const r = projectCheckReport.value
  if (!r) return []
  return [
    ...(r.dsl_diagnostics ?? []),
    ...(r.battle_diagnostics ?? []),
    ...(r.data_diagnostics ?? []),
    ...(r.map_diagnostics ?? []),
    ...(r.scene_diagnostics ?? []),
    ...(r.warnings ?? []).map((w: string) => `warn: ${w}`),
  ].slice(0, 20)
})

// Simulator state
const encounterCandidates = ref<string[]>([])
const simEncounter = ref('')
const simRuns = ref(200)
const simulating = ref(false)
const simError = ref('')
const simReport = ref<any | null>(null)

const dirty = computed(() => content.value !== savedContent.value)

const editorContainer = ref<HTMLElement | null>(null)
let cmView: EditorView | null = null
let validateTimer: ReturnType<typeof setTimeout> | null = null
let docRevision = 0
let parsedRevision = 0
let loadGeneration = 0
let applyingExternalDoc = false
let chartSyncChain: Promise<void> = Promise.resolve()

function cacheKey(): string {
  return `${project.projectRoot}::${project.config?.name ?? '__default__'}`
}

function snapshotToCache(targetKey = cacheKey()) {
  if (targetKey !== cacheKey()) return
  rulesDraftCache.set(targetKey, {
    rulesPath: rulesPath.value,
    exists: exists.value,
    content: content.value,
    savedContent: savedContent.value,
    parsed: {
      stats: stats.value,
      types: types.value,
      resources: types.value ? resources.value : [],
      type_chart: edges.value,
      effects: new Array(effectsCount.value).fill({}),
    },
    diagnostics: diagnostics.value,
    parsedInSync: parsedRevision === docRevision,
  })
}

function applyParsed(parsed: any, diags?: string[], rev = docRevision, targetKey = cacheKey()) {
  if (targetKey !== cacheKey()) return
  if (parsed) {
    stats.value = Array.isArray(parsed.stats) ? parsed.stats : []
    types.value = Array.isArray(parsed.types) ? parsed.types : []
    resources.value = Array.isArray(parsed.resources) ? parsed.resources : []
    edges.value = Array.isArray(parsed.type_chart) ? parsed.type_chart : []
    effectsCount.value = Array.isArray(parsed.effects) ? parsed.effects.length : 0
    parsedRevision = rev
  }
  if (Array.isArray(diags)) diagnostics.value = diags
  snapshotToCache(targetKey)
}

function getMult(atk: string, def: string): [number, number] {
  const hit = edges.value.find(e => e.atk === atk && e.def === def)
  return hit ? hit.mult : [1, 1]
}

function formatMult(mult: [number, number]): string {
  const [n, d] = mult
  if (n === 0) return '0×'
  if (n === d) return '1×'
  if (n === 1 && d === 2) return '½×'
  if (d === 1) return `${n}×`
  return `${n}/${d}×`
}

function cellBadgeClass(mult: [number, number]): string {
  const [n, d] = mult
  if (n === 0) return 'bg-danger-surface border-danger-deep/40 text-danger-ink-strong font-semibold'
  if (n > d) return 'bg-success-surface border-success-deep/40 text-success-ink-strong font-semibold'
  if (n < d) return 'bg-warning-surface border-warning-deep/40 text-warning-ink-strong font-semibold'
  return 'bg-canvas border-border text-ink-faint hover:border-border-strong'
}

async function validateNow(): Promise<boolean> {
  if (validateTimer) {
    clearTimeout(validateTimer)
    validateTimer = null
  }
  const reqGen = loadGeneration
  const reqKey = cacheKey()
  const reqRev = docRevision
  const reqContent = content.value
  try {
    const resp = await fetch('api/rules/validate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ content: reqContent }),
    })
    if (!resp.ok || reqGen !== loadGeneration || reqKey !== cacheKey() || reqRev !== docRevision) {
      return false
    }
    const body = await resp.json()
    if (reqGen !== loadGeneration || reqKey !== cacheKey() || reqRev !== docRevision) {
      return false
    }
    applyParsed(body.parsed, body.diagnostics, reqRev, reqKey)
    return body.ok !== false && (!Array.isArray(body.diagnostics) || body.diagnostics.length === 0)
  } catch {
    return false
  }
}

function enqueueChartMutation(
  computeNext: () => { nextTypes: string[]; nextEdges: TypeEdge[] } | null,
): Promise<void> {
  chartSyncChain = chartSyncChain.then(async () => {
    errorMsg.value = ''
    // Ensure `types` and `edges` reflect any pending manual CodeMirror edits
    // before computing the next matrix mutation, so stale debounced state
    // can never revert in-flight text edits.
    if (parsedRevision !== docRevision) {
      const ok = await validateNow()
      if (!ok || parsedRevision !== docRevision) {
        if (diagnostics.value.length > 0) {
          errorMsg.value = 'Fix RON validation errors before editing the Type Matrix.'
        }
        return
      }
    }
    if (diagnostics.value.length > 0) {
      errorMsg.value = 'Fix RON validation errors before editing the Type Matrix.'
      return
    }
    const baseRev = docRevision
    const baseContent = content.value
    const mutation = computeNext()
    if (!mutation) return
    try {
      const resp = await fetch('api/rules/update-chart', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          content: baseContent,
          types: mutation.nextTypes,
          type_chart: mutation.nextEdges,
        }),
      })
      const body = await resp.json()
      if (!resp.ok || !body.ok) throw new Error(body.error ?? 'Failed to update type chart')
      // Guard against overwriting keystrokes made while the request was in flight.
      if (docRevision !== baseRev || content.value !== baseContent) {
        scheduleValidate()
        return
      }
      docRevision++
      content.value = body.content
      setEditorDoc(body.content)
      applyParsed(body.parsed, body.diagnostics, docRevision)
    } catch (e) {
      errorMsg.value = (e as Error).message
    }
  })
  return chartSyncChain
}

async function cycleMultiplier(atk: string, def: string) {
  await enqueueChartMutation(() => {
    const [n, d] = getMult(atk, def)
    let next: [number, number]
    if (n === d) next = [2, 1]
    else if (n === 2 && d === 1) next = [1, 2]
    else if (n === 1 && d === 2) next = [0, 1]
    else next = [1, 1]

    const filtered = edges.value.filter(e => !(e.atk === atk && e.def === def))
    if (!(next[0] === 1 && next[1] === 1)) {
      filtered.push({ atk, def, mult: next })
    }
    return { nextTypes: types.value, nextEdges: filtered }
  })
}

async function addType() {
  const nm = newTypeName.value.trim()
  newTypeName.value = ''
  if (!nm) return
  await enqueueChartMutation(() => {
    if (types.value.includes(nm)) return null
    return { nextTypes: [...types.value, nm], nextEdges: edges.value }
  })
}

async function removeType(target: string) {
  await enqueueChartMutation(() => {
    const nextTypes = types.value.filter(t => t !== target)
    const nextEdges = edges.value.filter(e => e.atk !== target && e.def !== target)
    return { nextTypes, nextEdges }
  })
}

function scheduleValidate() {
  if (validateTimer) clearTimeout(validateTimer)
  validateTimer = setTimeout(() => {
    validateTimer = null
    void validateNow()
  }, 250)
}

function createEditor(doc: string) {
  cmView?.destroy()
  cmView = null
  if (!editorContainer.value) return
  const updateListener = EditorView.updateListener.of((u) => {
    if (u.docChanged && !applyingExternalDoc) {
      docRevision++
      content.value = u.state.doc.toString()
      snapshotToCache()
      scheduleValidate()
    }
  })
  cmView = new EditorView({
    state: EditorState.create({
      doc,
      extensions: [
        basicSetup,
        ronLanguage(),
        ronFold(),
        lightCodeTheme,
        updateListener,
        EditorView.theme({
          '&': { height: '100%' },
          '.cm-scroller': { overflow: 'auto' },
        }),
      ],
    }),
    parent: editorContainer.value,
  })
}

function setEditorDoc(text: string) {
  if (!cmView) return
  const cur = cmView.state.doc.toString()
  if (cur === text) return
  applyingExternalDoc = true
  try {
    cmView.dispatch({ changes: { from: 0, to: cur.length, insert: text } })
  } finally {
    applyingExternalDoc = false
  }
}

async function loadRules(forceDisk = false) {
  const reqGen = ++loadGeneration
  const reqKey = cacheKey()
  errorMsg.value = ''
  if (validateTimer) {
    clearTimeout(validateTimer)
    validateTimer = null
  }
  const cached = !forceDisk ? rulesDraftCache.get(reqKey) : undefined
  if (cached && cached.content !== cached.savedContent) {
    docRevision++
    rulesPath.value = cached.rulesPath
    exists.value = cached.exists
    content.value = cached.content
    savedContent.value = cached.savedContent
    stats.value = Array.isArray(cached.parsed?.stats) ? cached.parsed.stats : []
    types.value = Array.isArray(cached.parsed?.types) ? cached.parsed.types : []
    resources.value = Array.isArray(cached.parsed?.resources) ? cached.parsed.resources : []
    edges.value = Array.isArray(cached.parsed?.type_chart) ? cached.parsed.type_chart : []
    effectsCount.value = Array.isArray(cached.parsed?.effects) ? cached.parsed.effects.length : 0
    diagnostics.value = Array.isArray(cached.diagnostics) ? cached.diagnostics : []
    // Only mark the cached matrix as current when it was already validated
    // against `cached.content`; if the user left mid-debounce, keep
    // `parsedRevision !== docRevision` so `enqueueChartMutation` awaits
    // fresh `validateNow()` before applying any Type Matrix edit.
    parsedRevision = cached.parsedInSync ? docRevision : -1
    await nextTick()
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
    createEditor(content.value)
    if (!cached.parsedInSync) {
      void validateNow()
    }
    return
  }
  try {
    const resp = await fetch('api/rules')
    const body = await resp.json()
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
    if (!resp.ok) throw new Error(body.error ?? 'Failed to load rules.ron')
    docRevision++
    rulesPath.value = body.path ?? 'data/rules.ron'
    exists.value = !!body.exists
    content.value = body.content ?? ''
    savedContent.value = exists.value ? content.value : ''
    applyParsed(body.parsed, body.diagnostics, docRevision, reqKey)
    await nextTick()
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
    createEditor(content.value)
  } catch (e) {
    if (reqGen === loadGeneration && reqKey === cacheKey()) {
      errorMsg.value = (e as Error).message
    }
  }
}

async function saveRules(): Promise<boolean> {
  if (saving.value) return false
  saving.value = true
  errorMsg.value = ''
  const reqGen = loadGeneration
  const reqKey = cacheKey()
  try {
    // Wait for any in-flight Type Matrix mutations and pending debounced
    // validation to settle before snapshotting `content.value`, so Save /
    // Ctrl+S right after clicking a multiplier cell persists the updated chart.
    await chartSyncChain
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return false
    if (!dirty.value && exists.value) return true
    if (parsedRevision !== docRevision) {
      await validateNow()
    }
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return false
    if (diagnostics.value.length > 0) {
      errorMsg.value = `Fix rules.ron errors before saving: ${diagnostics.value[0]}`
      return false
    }
    const savingSnapshot = content.value
    const resp = await fetch('api/rules', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ content: savingSnapshot }),
    })
    const body = await resp.json()
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return false
    if (!resp.ok || !body.ok) {
      if (Array.isArray(body.diagnostics)) diagnostics.value = body.diagnostics
      throw new Error(body.error ?? 'Failed to save rules.ron')
    }
    exists.value = true
    savedContent.value = savingSnapshot
    if (content.value === savingSnapshot) {
      applyParsed(body.parsed, [], docRevision, reqKey)
    } else {
      snapshotToCache(reqKey)
    }
    return content.value === savingSnapshot
  } catch (e) {
    if (reqGen === loadGeneration && reqKey === cacheKey()) {
      errorMsg.value = (e as Error).message
    }
    return false
  } finally {
    saving.value = false
  }
}

async function runDeepCheck() {
  if (checkingProject.value) return
  checkingProject.value = true
  try {
    const resp = await fetch('api/studio/check', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({}),
    })
    projectCheckReport.value = await resp.json()
  } catch (e) {
    errorMsg.value = (e as Error).message
  } finally {
    checkingProject.value = false
  }
}

async function loadEncounterCandidates() {
  const reqGen = loadGeneration
  const reqKey = cacheKey()
  const battle = project.config?.battle
  const dataAct = project.config?.activities.find(a => a.type === 'data')
  const declared = new Set(((dataAct?.config as { tables?: Array<{ id: string }> } | undefined)?.tables ?? []).map(t => t.id))
  const tablesToRead = [
    battle?.encounters?.table,
    battle?.enemies?.table,
    'encounters',
    'enemies',
    'monsters',
  ].filter((x): x is string => typeof x === 'string' && declared.has(x))
  const ids = new Set<string>()
  for (const tid of [...new Set(tablesToRead)]) {
    try {
      const resp = await fetch(`api/data/list/${encodeURIComponent(tid)}`)
      if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
      if (!resp.ok) continue
      const rows = (await resp.json()) as Array<Record<string, unknown>>
      if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
      for (const r of rows) {
        if (!r || r._error) continue
        // `dotzuki-runner`'s `RecordStore` addresses encounter and enemy records
        // by filename stem (`_file` without `.json`), regardless of custom `idField`
        // or omitted/divergent `id` values inside the JSON body.
        const fileStem =
          typeof r._file === 'string' && r._file.endsWith('.json')
            ? r._file.slice(0, -5)
            : ''
        const candidate = fileStem || (typeof r.id === 'string' ? r.id : '')
        if (candidate) ids.add(candidate)
      }
    } catch { /* ignore */ }
  }
  if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
  encounterCandidates.value = [...ids]
  if ((!simEncounter.value || !ids.has(simEncounter.value)) && encounterCandidates.value.length > 0) {
    simEncounter.value = encounterCandidates.value[0]!
  }
}

async function runSimulation() {
  if (!simEncounter.value.trim() || simulating.value) return
  if (saving.value) {
    simError.value = 'Wait for the current rules.ron save to complete before simulating.'
    return
  }
  simulating.value = true
  simError.value = ''
  try {
    await chartSyncChain
    if (dirty.value || !exists.value) {
      if (diagnostics.value.length > 0) {
        throw new Error(`Fix rules.ron errors before simulating: ${diagnostics.value[0]}`)
      }
      const saved = await saveRules()
      if (!saved || dirty.value) {
        throw new Error(errorMsg.value || 'Save rules.ron cleanly before running simulation.')
      }
    }
    const resp = await fetch('api/studio/simulate-battle', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        encounter: simEncounter.value.trim(),
        runs: Math.max(10, Math.min(2000, Number(simRuns.value) || 200)),
      }),
    })
    const body = await resp.json()
    if (!resp.ok) throw new Error(body.error ?? 'Battle simulation failed')
    simReport.value = body
  } catch (e) {
    simError.value = (e as Error).message
  } finally {
    simulating.value = false
  }
}

watch(() => [project.projectRoot, project.config?.name], () => {
  projectCheckReport.value = null
  simReport.value = null
  simError.value = ''
  void loadRules()
  void loadEncounterCandidates()
})

function onKeydown(e: KeyboardEvent) {
  if (!props.active) return
  if ((e.metaKey || e.ctrlKey) && (e.key === 's' || e.key === 'S')) {
    e.preventDefault()
    if (dirty.value || !exists.value) {
      void saveRules()
    }
  }
}

onMounted(() => {
  document.addEventListener('keydown', onKeydown)
  void loadRules()
  void loadEncounterCandidates()
})

onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown)
  if (validateTimer) clearTimeout(validateTimer)
  cmView?.destroy()
  cmView = null
})
</script>
