<template>
  <div class="h-full flex flex-col bg-canvas text-ink">
    <!-- Top toolbar -->
    <div class="flex flex-wrap items-center gap-3 px-4 py-2.5 border-b border-border bg-surface shrink-0">
      <div class="min-w-0">
        <div class="flex items-center gap-2">
          <span class="text-sm font-semibold text-ink-body">⚔ {{ $t('data.rulesTitle') }}</span>
          <span class="text-xs font-mono text-ink-faint">{{ rulesPath }}</span>
          <span v-if="hasUnsavedWork" class="text-micro px-1.5 py-0.5 rounded-control bg-warning-surface text-warning-ink font-medium">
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
        @click="onReloadClick"
        :disabled="loadingRules || saving"
        data-testid="rules-reload"
        class="px-3 py-1 text-xs rounded-control disabled:opacity-50"
        :class="hasDiskConflict
          ? 'bg-warning-surface hover:bg-overlay text-warning-ink-strong font-medium'
          : 'bg-raised hover:bg-overlay text-ink-secondary'"
      >↻ {{ loadingRules ? $t('data.reloadingRules') : $t('data.reloadRules') }}</button>

      <button
        @click="runDeepCheck"
        :disabled="checkingProject"
        data-testid="rules-deep-check"
        class="px-3 py-1 text-xs rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-50"
      >🔍 {{ checkingProject ? $t('data.checkingProject') : $t('data.checkProject') }}</button>

      <button
        @click="saveRules"
        :disabled="!isCurrentProjectLoaded || saving || diagnostics.length > 0 || !hasUnsavedWork"
        data-testid="rules-save"
        class="px-3.5 py-1 text-xs font-medium rounded-control bg-accent text-white hover:bg-accent-strong disabled:opacity-40"
      >{{ saving ? $t('data.saving') : $t('data.save') }}</button>
    </div>

    <!-- Error / diagnostics strip -->
    <div
      v-if="errorMsg || diagnostics.length > 0"
      class="px-4 py-2 border-b border-border bg-danger-surface text-xs text-danger-ink space-y-0.5 max-h-28 overflow-y-auto shrink-0"
    >
      <div v-if="errorMsg" class="flex items-center justify-between gap-2 font-medium">
        <span>{{ errorMsg }}</span>
        <button
          v-if="hasDiskConflict"
          type="button"
          @click="onReloadClick"
          :disabled="loadingRules || saving"
          data-testid="rules-conflict-reload"
          class="px-2.5 py-0.5 text-xs rounded-control bg-warning-surface text-warning-ink-strong hover:bg-overlay shrink-0 disabled:opacity-50"
        >↻ {{ $t('data.reloadRules') }}</button>
      </div>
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
                :disabled="!isCurrentProjectLoaded"
                :placeholder="$t('data.newTypePlaceholder')"
                class="w-32 px-2 py-1 text-xs bg-inset border border-border rounded-control text-ink placeholder-ink-faint focus:outline-none focus:border-accent-strong disabled:opacity-50"
              />
              <button
                type="submit"
                :disabled="!isCurrentProjectLoaded || !newTypeName.trim()"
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
              :disabled="!isCurrentProjectLoaded || simulating || !simEncounter.trim()"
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

<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { useI18n } from 'vue-i18n'
import { EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { basicSetup } from 'codemirror'
import { lightCodeTheme } from '@/composables/codeTheme'
import { ronLanguage, ronFold } from '@/composables/useRonMode'
import { useBattleRulesEditor } from './useBattleRulesEditor'

const props = withDefaults(defineProps<{ active?: boolean }>(), {
  active: true,
})
const { t } = useI18n()

const editorContainer = ref<HTMLElement | null>(null)
let cmView: EditorView | null = null
let applyingExternalDoc = false

function destroyEditor() {
  cmView?.destroy()
  cmView = null
}

function createEditor(doc: string) {
  destroyEditor()
  if (!editorContainer.value) return
  const updateListener = EditorView.updateListener.of((u) => {
    if (u.docChanged && !applyingExternalDoc) {
      onEditorUserInput(u.state.doc.toString())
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

const {
  rulesPath,
  saving,
  loadingRules,
  isCurrentProjectLoaded,
  hasUnsavedWork,
  hasDiskConflict,
  errorMsg,
  stats,
  types,
  resources,
  effectsCount,
  diagnostics,
  newTypeName,
  checkingProject,
  projectCheckReport,
  flattenedCheckMessages,
  encounterCandidates,
  simEncounter,
  simRuns,
  simulating,
  simError,
  simReport,
  getMult,
  formatMult,
  cellBadgeClass,
  onEditorUserInput,
  cycleMultiplier,
  addType,
  removeType,
  loadRules,
  reloadRulesFromDisk,
  saveRules,
  runDeepCheck,
  loadEncounterCandidates,
  runSimulation,
  handleKeydown,
  dispose,
} = useBattleRulesEditor({
  getActive: () => props.active,
  syncEditorDoc: (doc, mode) => {
    if (mode === 'destroy') destroyEditor()
    else if (mode === 'create') createEditor(doc)
    else setEditorDoc(doc)
  },
})

function onReloadClick() {
  void reloadRulesFromDisk(() => window.confirm(t('data.reloadRulesConfirm')))
}

function onKeydown(e: KeyboardEvent) {
  handleKeydown(e)
}

onMounted(() => {
  document.addEventListener('keydown', onKeydown)
  void loadRules()
  void loadEncounterCandidates()
})

onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown)
  dispose()
  destroyEditor()
})
</script>
