import { ref, computed, watch, nextTick } from 'vue'
import { useProjectStore } from '@/stores/project'
import { extractRuntimeRecordIds } from '@/components/data/dataRelations'

export interface TypeEdge {
  atk: string
  def: string
  mult: [number, number]
}

interface CachedRulesDraft {
  rulesPath: string
  exists: boolean
  content: string
  savedContent: string
  parsed: any
  diagnostics: string[]
  parsedInSync: boolean
}

// Persist unsaved rules.ron drafts across activity navigation (keyed by project root + name).
const rulesDraftCache = new Map<string, CachedRulesDraft>()

export function resetBattleRulesDraftCacheForTests() {
  rulesDraftCache.clear()
}

export interface BattleRulesEditorHooks {
  getActive?: () => boolean
  syncEditorDoc?: (doc: string, mode: 'create' | 'update' | 'destroy') => void
  confirmDiscard?: () => boolean
}

function normalizeSimRuns(val: unknown): number {
  return Math.max(10, Math.min(2000, Math.trunc(Number(val) || 200)))
}

export function useBattleRulesEditor(hooks: BattleRulesEditorHooks = {}) {
  const project = useProjectStore()

  const rulesPath = ref('data/rules.ron')
  const exists = ref(false)
  const content = ref('')
  const savedContent = ref('')
  const saving = ref(false)
  const loadingRules = ref(false)
  const loadedProjectKey = ref('')
  const pendingChartMutations = ref(0)
  const hasDiskConflict = ref(false)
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
  const simReportContext = ref<{ encounter: string; runs: number; rulesSnapshot: string } | null>(null)

  function cacheKey(): string {
    return `${project.projectRoot}::${project.config?.name ?? '__default__'}`
  }

  const isCurrentProjectLoaded = computed(
    () =>
      !loadingRules.value &&
      loadedProjectKey.value !== '' &&
      loadedProjectKey.value === cacheKey(),
  )

  const dirty = computed(
    () => isCurrentProjectLoaded.value && content.value !== savedContent.value,
  )

  const hasUnsavedWork = computed(
    () =>
      isCurrentProjectLoaded.value &&
      (dirty.value || !exists.value || pendingChartMutations.value > 0),
  )

  let validateTimer: ReturnType<typeof setTimeout> | null = null
  let docRevision = 0
  let parsedRevision = 0
  let loadGeneration = 0
  let simGeneration = 0
  let chartSyncChain: Promise<void> = Promise.resolve()

  function invalidateSimulationResults(clearError = true) {
    simGeneration++
    simulating.value = false
    simReport.value = null
    simReportContext.value = null
    if (clearError) {
      simError.value = ''
    }
  }

  function clearValidateTimer() {
    if (validateTimer) {
      clearTimeout(validateTimer)
      validateTimer = null
    }
  }

  function clearLoadedDocument() {
    loadedProjectKey.value = ''
    hooks.syncEditorDoc?.('', 'destroy')
    docRevision++
    parsedRevision = docRevision
    rulesPath.value = 'data/rules.ron'
    exists.value = false
    content.value = ''
    savedContent.value = ''
    stats.value = []
    types.value = []
    resources.value = []
    edges.value = []
    effectsCount.value = 0
    diagnostics.value = []
  }

  function snapshotToCache(targetKey = cacheKey()) {
    if (targetKey !== cacheKey() || loadedProjectKey.value !== targetKey) return
    rulesDraftCache.set(targetKey, {
      rulesPath: rulesPath.value,
      exists: exists.value,
      content: content.value,
      savedContent: savedContent.value,
      parsed: {
        stats: stats.value,
        types: types.value,
        resources: resources.value,
        type_chart: edges.value,
        effects: new Array(effectsCount.value).fill({}),
      },
      diagnostics: diagnostics.value,
      parsedInSync: parsedRevision === docRevision,
    })
  }

  function applyParsed(parsed: any, diags?: string[], rev = docRevision, targetKey = cacheKey()) {
    if (targetKey !== cacheKey() || loadedProjectKey.value !== targetKey) return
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

  function scheduleValidate() {
    clearValidateTimer()
    validateTimer = setTimeout(() => {
      validateTimer = null
      void validateNow()
    }, 250)
  }

  function onEditorUserInput(nextDoc: string) {
    if (!isCurrentProjectLoaded.value) return
    if (nextDoc !== content.value) {
      invalidateSimulationResults()
    }
    docRevision++
    content.value = nextDoc
    snapshotToCache()
    scheduleValidate()
  }

  async function validateNow(): Promise<boolean> {
    clearValidateTimer()
    if (!isCurrentProjectLoaded.value) return false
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
      if (
        !resp.ok ||
        reqGen !== loadGeneration ||
        reqKey !== cacheKey() ||
        loadedProjectKey.value !== reqKey ||
        reqRev !== docRevision
      ) {
        return false
      }
      const body = await resp.json()
      if (
        reqGen !== loadGeneration ||
        reqKey !== cacheKey() ||
        loadedProjectKey.value !== reqKey ||
        reqRev !== docRevision
      ) {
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
    if (!isCurrentProjectLoaded.value) return chartSyncChain
    const mutGen = loadGeneration
    const mutKey = cacheKey()
    pendingChartMutations.value++
    chartSyncChain = chartSyncChain.then(async () => {
      try {
        if (
          mutGen !== loadGeneration ||
          mutKey !== cacheKey() ||
          loadedProjectKey.value !== mutKey
        ) {
          return
        }
        errorMsg.value = ''
        // Ensure `types` and `edges` reflect any pending manual CodeMirror edits
        // before computing the next matrix mutation, so stale debounced state
        // can never revert in-flight text edits.
        if (parsedRevision !== docRevision) {
          const ok = await validateNow()
          if (
            mutGen !== loadGeneration ||
            mutKey !== cacheKey() ||
            loadedProjectKey.value !== mutKey
          ) {
            return
          }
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
        if (
          mutGen !== loadGeneration ||
          mutKey !== cacheKey() ||
          loadedProjectKey.value !== mutKey
        ) {
          return
        }
        if (!resp.ok || !body.ok) throw new Error(body.error ?? 'Failed to update type chart')
        // Guard against overwriting keystrokes made while the request was in flight.
        if (docRevision !== baseRev || content.value !== baseContent) {
          scheduleValidate()
          return
        }
        if (body.content !== content.value) {
          invalidateSimulationResults()
        }
        docRevision++
        content.value = body.content
        hooks.syncEditorDoc?.(body.content, 'update')
        applyParsed(body.parsed, body.diagnostics, docRevision, mutKey)
      } catch (e) {
        if (
          mutGen === loadGeneration &&
          mutKey === cacheKey() &&
          loadedProjectKey.value === mutKey
        ) {
          errorMsg.value = (e as Error).message
        }
      } finally {
        if (mutGen === loadGeneration) {
          pendingChartMutations.value = Math.max(0, pendingChartMutations.value - 1)
        }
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
    if (!isCurrentProjectLoaded.value) return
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

  async function loadRules(forceDisk = false) {
    const reqGen = ++loadGeneration
    const reqKey = cacheKey()
    pendingChartMutations.value = 0
    hasDiskConflict.value = false
    loadingRules.value = true
    errorMsg.value = ''
    invalidateSimulationResults()
    clearValidateTimer()
    if (forceDisk) {
      rulesDraftCache.delete(reqKey)
    }
    const cached = !forceDisk ? rulesDraftCache.get(reqKey) : undefined
    // Immediately clear any previous project's document and editor view so a
    // stale draft can never remain editable or be saved into the new project
    // while `GET api/rules` is in flight or if the load fails.
    clearLoadedDocument()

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
      loadedProjectKey.value = reqKey
      loadingRules.value = false
      await nextTick()
      if (reqGen !== loadGeneration || reqKey !== cacheKey() || loadedProjectKey.value !== reqKey) {
        return
      }
      hooks.syncEditorDoc?.(content.value, 'create')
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
      loadedProjectKey.value = reqKey
      loadingRules.value = false
      applyParsed(body.parsed, body.diagnostics, docRevision, reqKey)
      await nextTick()
      if (reqGen !== loadGeneration || reqKey !== cacheKey() || loadedProjectKey.value !== reqKey) {
        return
      }
      hooks.syncEditorDoc?.(content.value, 'create')
    } catch (e) {
      if (reqGen === loadGeneration && reqKey === cacheKey()) {
        clearLoadedDocument()
        loadingRules.value = false
        errorMsg.value = (e as Error).message
      }
    }
  }

  async function saveRules(): Promise<boolean> {
    if (saving.value || !isCurrentProjectLoaded.value) return false
    saving.value = true
    errorMsg.value = ''
    const reqGen = loadGeneration
    const reqKey = cacheKey()
    try {
      // Wait for any in-flight Type Matrix mutations and pending debounced
      // validation to settle before snapshotting `content.value`, so Save /
      // Ctrl+S right after clicking a multiplier cell persists the updated chart.
      await chartSyncChain
      if (reqGen !== loadGeneration || reqKey !== cacheKey() || loadedProjectKey.value !== reqKey) {
        return false
      }
      if (errorMsg.value) return false
      if (!dirty.value && exists.value) return true
      if (parsedRevision !== docRevision) {
        await validateNow()
      }
      if (reqGen !== loadGeneration || reqKey !== cacheKey() || loadedProjectKey.value !== reqKey) {
        return false
      }
      if (diagnostics.value.length > 0) {
        errorMsg.value = `Fix rules.ron errors before saving: ${diagnostics.value[0]}`
        return false
      }
      const savingSnapshot = content.value
      const expectedContent = exists.value ? savedContent.value : null
      const resp = await fetch('api/rules', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ content: savingSnapshot, expectedContent }),
      })
      const body = await resp.json()
      if (reqGen !== loadGeneration || reqKey !== cacheKey() || loadedProjectKey.value !== reqKey) {
        return false
      }
      if (!resp.ok || !body.ok) {
        if (resp.status === 409 || body.conflict === true) {
          hasDiskConflict.value = true
        }
        if (Array.isArray(body.diagnostics)) diagnostics.value = body.diagnostics
        throw new Error(body.error ?? 'Failed to save rules.ron')
      }
      hasDiskConflict.value = false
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

  async function reloadRulesFromDisk(confirmOverride?: () => boolean): Promise<boolean> {
    if (loadingRules.value || saving.value) return false
    if (hasUnsavedWork.value) {
      const confirmFn =
        confirmOverride ??
        hooks.confirmDiscard ??
        (() =>
          typeof window !== 'undefined' && typeof window.confirm === 'function'
            ? window.confirm(
                'Discard unsaved rules.ron changes and reload the latest file from disk?',
              )
            : true)
      if (!confirmFn()) {
        return false
      }
    }
    await loadRules(true)
    return isCurrentProjectLoaded.value
  }

  async function runDeepCheck() {
    if (checkingProject.value) return
    checkingProject.value = true
    const reqGen = loadGeneration
    const reqKey = cacheKey()
    try {
      const resp = await fetch('api/studio/check', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({}),
      })
      const body = await resp.json()
      if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
      projectCheckReport.value = body
    } catch (e) {
      if (reqGen === loadGeneration && reqKey === cacheKey()) {
        errorMsg.value = (e as Error).message
      }
    } finally {
      checkingProject.value = false
    }
  }

  async function loadEncounterCandidates() {
    const reqGen = loadGeneration
    const reqKey = cacheKey()
    encounterCandidates.value = []
    const battle = project.config?.battle
    const dataAct = project.config?.activities.find(a => a.type === 'data')
    const tables =
      ((dataAct?.config as { tables?: Array<{ id: string; idField?: string }> } | undefined)
        ?.tables ?? [])
    const tableById = new Map(tables.map(t => [t.id, t]))
    const tablesToRead = [
      battle?.encounters?.table,
      battle?.enemies?.table,
      'encounters',
      'enemies',
      'monsters',
    ].filter((x): x is string => typeof x === 'string' && tableById.has(x))
    const ids = new Set<string>()
    for (const tid of [...new Set(tablesToRead)]) {
      try {
        const resp = await fetch(`api/data/list/${encodeURIComponent(tid)}`)
        if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
        if (!resp.ok) continue
        const rows = (await resp.json()) as Array<Record<string, unknown>>
        if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
        const idField = tableById.get(tid)?.idField ?? 'id'
        for (const candidate of extractRuntimeRecordIds(rows, idField)) {
          ids.add(candidate)
        }
      } catch {
        /* ignore */
      }
    }
    if (reqGen !== loadGeneration || reqKey !== cacheKey()) return
    encounterCandidates.value = [...ids]
    if (
      (!simEncounter.value || !ids.has(simEncounter.value)) &&
      encounterCandidates.value.length > 0
    ) {
      simEncounter.value = encounterCandidates.value[0]!
    }
  }

  async function runSimulation() {
    if (!isCurrentProjectLoaded.value || !simEncounter.value.trim() || simulating.value) return
    if (saving.value) {
      simReport.value = null
      simReportContext.value = null
      simError.value = 'Wait for the current rules.ron save to complete before simulating.'
      return
    }
    const reqGen = loadGeneration
    const reqKey = cacheKey()
    const submittedGen = ++simGeneration
    simulating.value = true
    simReport.value = null
    simReportContext.value = null
    simError.value = ''
    try {
      await chartSyncChain
      if (
        reqGen !== loadGeneration ||
        reqKey !== cacheKey() ||
        loadedProjectKey.value !== reqKey ||
        submittedGen !== simGeneration
      ) {
        return
      }
      if (errorMsg.value) {
        throw new Error(errorMsg.value)
      }
      if (dirty.value || !exists.value) {
        if (diagnostics.value.length > 0) {
          throw new Error(`Fix rules.ron errors before simulating: ${diagnostics.value[0]}`)
        }
        const saved = await saveRules()
        if (!saved || dirty.value) {
          throw new Error(errorMsg.value || 'Save rules.ron cleanly before running simulation.')
        }
      }
      if (
        reqGen !== loadGeneration ||
        reqKey !== cacheKey() ||
        loadedProjectKey.value !== reqKey ||
        submittedGen !== simGeneration
      ) {
        return
      }
      const submittedEncounter = simEncounter.value.trim()
      if (!submittedEncounter) return
      const submittedRuns = normalizeSimRuns(simRuns.value)
      const submittedDocRev = docRevision
      const submittedContent = content.value
      const resp = await fetch('api/studio/simulate-battle', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          encounter: submittedEncounter,
          runs: submittedRuns,
        }),
      })
      const body = await resp.json()
      const stillCurrent =
        reqGen === loadGeneration &&
        reqKey === cacheKey() &&
        loadedProjectKey.value === reqKey &&
        submittedGen === simGeneration &&
        docRevision === submittedDocRev &&
        content.value === submittedContent &&
        simEncounter.value.trim() === submittedEncounter &&
        normalizeSimRuns(simRuns.value) === submittedRuns
      if (!stillCurrent) {
        return
      }
      if (!resp.ok) throw new Error(body.error ?? 'Battle simulation failed')
      simReport.value = body
      simReportContext.value = {
        encounter: submittedEncounter,
        runs: submittedRuns,
        rulesSnapshot: submittedContent,
      }
    } catch (e) {
      if (
        reqGen === loadGeneration &&
        reqKey === cacheKey() &&
        submittedGen === simGeneration
      ) {
        simReport.value = null
        simReportContext.value = null
        simError.value = (e as Error).message
      }
    } finally {
      if (submittedGen === simGeneration) {
        simulating.value = false
      }
    }
  }

  function handleKeydown(
    e: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey' | 'key' | 'preventDefault'>,
  ) {
    const active = hooks.getActive ? hooks.getActive() : true
    if (!active) return
    if ((e.metaKey || e.ctrlKey) && (e.key === 's' || e.key === 'S')) {
      e.preventDefault()
      if (hasUnsavedWork.value) {
        void saveRules()
      }
    }
  }

  const stopSimInputsWatch = watch(
    () => [simEncounter.value.trim(), normalizeSimRuns(simRuns.value)] as const,
    ([enc, runs], [prevEnc, prevRuns]) => {
      if (enc !== prevEnc || runs !== prevRuns) {
        invalidateSimulationResults()
      }
    },
    { flush: 'sync' },
  )

  const stopWatch = watch(
    () => [project.projectRoot, project.config?.name],
    () => {
      projectCheckReport.value = null
      invalidateSimulationResults()
      void loadRules()
      void loadEncounterCandidates()
    },
  )

  function dispose() {
    stopSimInputsWatch()
    stopWatch()
    clearValidateTimer()
  }

  return {
    rulesPath,
    exists,
    content,
    savedContent,
    saving,
    loadingRules,
    isCurrentProjectLoaded,
    dirty,
    hasUnsavedWork,
    hasDiskConflict,
    pendingChartMutations,
    errorMsg,
    stats,
    types,
    resources,
    edges,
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
    simReportContext,
    getMult,
    formatMult,
    cellBadgeClass,
    onEditorUserInput,
    validateNow,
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
  }
}
