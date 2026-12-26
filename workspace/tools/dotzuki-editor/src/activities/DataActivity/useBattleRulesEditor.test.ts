import { createPinia, setActivePinia } from 'pinia'
import { nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useProjectStore } from '@/stores/project'
import {
  resetBattleRulesDraftCacheForTests,
  useBattleRulesEditor,
} from './useBattleRulesEditor'

interface RecordedCall {
  url: string
  method: string
  body?: string
}

const SAMPLE_RON_A = `(
  stats: ["hp", "atk", "def", "spd"],
  types: ["Fire", "Grass"],
  resources: ["mp"],
  type_chart: [],
  effects: [],
)`

const SAMPLE_PARSED_A = {
  stats: ['hp', 'atk', 'def', 'spd'],
  types: ['Fire', 'Grass'],
  resources: ['mp'],
  type_chart: [],
  effects: [],
}

describe('useBattleRulesEditor project-switch isolation & pending matrix Ctrl+S', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    resetBattleRulesDraftCacheForTests()
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('clears previous draft immediately on project switch and blocks cross-project save while loading or on load failure', async () => {
    const calls: RecordedCall[] = []
    const editorEvents: Array<{ doc: string; mode: string }> = []
    let resolveProjectBGet!: (resp: Response) => void

    vi.stubGlobal(
      'fetch',
      vi.fn((input: any, init?: any) => {
        const url = String(input)
        const method = init?.method ?? 'GET'
        calls.push({ url, method, body: init?.body })

        if (url === 'api/rules' && method === 'GET') {
          const project = useProjectStore()
          if (project.projectRoot === '/proj-a') {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  path: 'data/rules.ron',
                  exists: true,
                  content: SAMPLE_RON_A,
                  parsed: SAMPLE_PARSED_A,
                  diagnostics: [],
                }),
                { status: 200 },
              ),
            )
          }
          // Project B GET stays pending until we explicitly resolve/fail it!
          return new Promise<Response>(resolve => {
            resolveProjectBGet = resolve
          })
        }
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true }), { status: 200 }),
        )
      }),
    )

    const project = useProjectStore()
    project.projectRoot = '/proj-a'
    project.config = { name: 'Alpha', dataRoot: 'data', activities: [] } as any

    const rules = useBattleRulesEditor({
      getActive: () => true,
      syncEditorDoc: (doc, mode) => editorEvents.push({ doc, mode }),
    })

    await rules.loadRules()
    expect(rules.isCurrentProjectLoaded.value).toBe(true)
    expect(rules.content.value).toBe(SAMPLE_RON_A)

    // Make an unsaved edit in Project A
    const dirtyDraftA = `${SAMPLE_RON_A}\n// Project A unsaved draft`
    rules.onEditorUserInput(dirtyDraftA)
    expect(rules.dirty.value).toBe(true)
    expect(rules.hasUnsavedWork.value).toBe(true)

    // Switch to Project B: watcher fires `loadRules()`, whose GET is still in flight.
    project.projectRoot = '/proj-b'
    project.config = { name: 'Beta', dataRoot: 'data', activities: [] } as any
    await nextTick()

    // Stale Project A content MUST already be cleared and editor destroyed while Project B loads!
    expect(rules.loadingRules.value).toBe(true)
    expect(rules.isCurrentProjectLoaded.value).toBe(false)
    expect(rules.content.value).toBe('')
    expect(rules.hasUnsavedWork.value).toBe(false)
    expect(editorEvents.at(-1)).toEqual({ doc: '', mode: 'destroy' })

    // Attempting `saveRules()` or `Ctrl+S` during the in-flight GET window MUST NOT send PUT!
    const savedDuringLoad = await rules.saveRules()
    expect(savedDuringLoad).toBe(false)
    let prevented = false
    rules.handleKeydown({
      ctrlKey: true,
      metaKey: false,
      key: 's',
      preventDefault: () => {
        prevented = true
      },
    })
    expect(prevented).toBe(true)
    expect(calls.filter(c => c.method === 'PUT')).toHaveLength(0)

    // Fail Project B's GET (500): editor and save MUST remain locked indefinitely!
    resolveProjectBGet(
      new Response(JSON.stringify({ error: 'Disk read error on Beta' }), {
        status: 500,
      }),
    )
    await new Promise(r => setTimeout(r, 10))
    expect(rules.loadingRules.value).toBe(false)
    expect(rules.isCurrentProjectLoaded.value).toBe(false)
    expect(rules.content.value).toBe('')
    expect(rules.errorMsg.value).toContain('Disk read error on Beta')

    // User typing callback or Save after failed GET must still do nothing.
    rules.onEditorUserInput('// forged edit while unloaded')
    expect(rules.content.value).toBe('')
    expect(await rules.saveRules()).toBe(false)
    expect(calls.filter(c => c.method === 'PUT')).toHaveLength(0)

    // Switching back to Project A restores Project A's cached unsaved draft intact!
    project.projectRoot = '/proj-a'
    project.config = { name: 'Alpha', dataRoot: 'data', activities: [] } as any
    await nextTick()
    await nextTick()
    expect(rules.isCurrentProjectLoaded.value).toBe(true)
    expect(rules.content.value).toBe(dirtyDraftA)
    expect(rules.dirty.value).toBe(true)

    rules.dispose()
  })

  it('saves pending Type Matrix mutation on the first Ctrl+S before /api/rules/update-chart resolves', async () => {
    const calls: RecordedCall[] = []
    let resolveChartUpdate!: (resp: Response) => void
    const updatedRon = SAMPLE_RON_A.replace(
      'type_chart: []',
      'type_chart: [(atk: "Fire", def: "Grass", mult: (2, 1))]',
    )

    vi.stubGlobal(
      'fetch',
      vi.fn((input: any, init?: any) => {
        const url = String(input)
        const method = init?.method ?? 'GET'
        calls.push({ url, method, body: init?.body })

        if (url === 'api/rules' && method === 'GET') {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                path: 'data/rules.ron',
                exists: true,
                content: SAMPLE_RON_A,
                parsed: SAMPLE_PARSED_A,
                diagnostics: [],
              }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/rules/update-chart' && method === 'POST') {
          return new Promise<Response>(resolve => {
            resolveChartUpdate = resolve
          })
        }
        if (url === 'api/rules' && method === 'PUT') {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                ok: true,
                parsed: {
                  ...SAMPLE_PARSED_A,
                  type_chart: [{ atk: 'Fire', def: 'Grass', mult: [2, 1] }],
                },
              }),
              { status: 200 },
            ),
          )
        }
        return Promise.resolve(new Response('{}', { status: 200 }))
      }),
    )

    const project = useProjectStore()
    project.projectRoot = '/proj-a'
    project.config = { name: 'Alpha', dataRoot: 'data', activities: [] } as any

    const rules = useBattleRulesEditor({ getActive: () => true })
    await rules.loadRules()

    // Clean existing file: dirty is false, hasUnsavedWork is false.
    expect(rules.exists.value).toBe(true)
    expect(rules.dirty.value).toBe(false)
    expect(rules.hasUnsavedWork.value).toBe(false)

    // Click a multiplier cell: `/api/rules/update-chart` is now in flight, so
    // `dirty` is STILL false, while `pendingChartMutations` is 1!
    const clickPromise = rules.cycleMultiplier('Fire', 'Grass')
    expect(rules.dirty.value).toBe(false)
    expect(rules.pendingChartMutations.value).toBe(1)
    expect(rules.hasUnsavedWork.value).toBe(true)

    // Immediately press Ctrl+S BEFORE `/api/rules/update-chart` returns!
    let prevented = false
    rules.handleKeydown({
      ctrlKey: true,
      metaKey: false,
      key: 's',
      preventDefault: () => {
        prevented = true
      },
    })
    expect(prevented).toBe(true)
    expect(rules.saving.value).toBe(true)

    // Now resolve the in-flight `/api/rules/update-chart` response.
    await nextTick()
    resolveChartUpdate(
      new Response(
        JSON.stringify({
          ok: true,
          content: updatedRon,
          parsed: {
            ...SAMPLE_PARSED_A,
            type_chart: [{ atk: 'Fire', def: 'Grass', mult: [2, 1] }],
          },
          diagnostics: [],
        }),
        { status: 200 },
      ),
    )

    await clickPromise
    await new Promise(r => setTimeout(r, 10))

    // The first Ctrl+S MUST have awaited `chartSyncChain` and persisted `updatedRon` via PUT!
    const putCalls = calls.filter(c => c.url === 'api/rules' && c.method === 'PUT')
    expect(putCalls).toHaveLength(1)
    expect(JSON.parse(putCalls[0]!.body!).content).toBe(updatedRon)
    expect(rules.dirty.value).toBe(false)
    expect(rules.hasUnsavedWork.value).toBe(false)

    rules.dispose()
  })

  it('isolates unsaved drafts between same-named projects loaded through project.loadConfig()', async () => {
    let serverRoot = '/workspace/game-copy-1'
    const SAMPLE_RON_B = SAMPLE_RON_A.replace(
      'types: ["Fire", "Grass"]',
      'types: ["Water", "Electric"]',
    )
    const SAMPLE_PARSED_B = {
      ...SAMPLE_PARSED_A,
      types: ['Water', 'Electric'],
    }

    vi.stubGlobal(
      'fetch',
      vi.fn(async (input: any) => {
        const url = String(input)
        if (url === 'api/project') {
          // Both projects intentionally share the EXACT same `config.name`!
          return new Response(
            JSON.stringify({
              name: 'My Shared RPG Title',
              dataRoot: './data',
              activities: [],
            }),
            { status: 200 },
          )
        }
        if (url === 'api/project/root') {
          // Matches `server/api/routes/project.ts` (`{ projectRoot: getProjectRoot() }`).
          return new Response(
            JSON.stringify({ projectRoot: serverRoot }),
            { status: 200 },
          )
        }
        if (url === 'api/rules') {
          const isFirst = serverRoot === '/workspace/game-copy-1'
          return new Response(
            JSON.stringify({
              path: 'data/rules.ron',
              exists: true,
              content: isFirst ? SAMPLE_RON_A : SAMPLE_RON_B,
              parsed: isFirst ? SAMPLE_PARSED_A : SAMPLE_PARSED_B,
              diagnostics: [],
            }),
            { status: 200 },
          )
        }
        return new Response('{}', { status: 200 })
      }),
    )

    const project = useProjectStore()
    await project.loadConfig()
    expect(project.projectRoot).toBe('/workspace/game-copy-1')

    const rules = useBattleRulesEditor({ getActive: () => true })
    await rules.loadRules()
    expect(rules.content.value).toBe(SAMPLE_RON_A)

    const dirtyCopy1 = `${SAMPLE_RON_A}\n// Draft specific to copy-1`
    rules.onEditorUserInput(dirtyCopy1)
    expect(rules.dirty.value).toBe(true)

    // Switch server root to `/workspace/game-copy-2` (with identical `config.name`)
    // and reload through `project.loadConfig()`!
    serverRoot = '/workspace/game-copy-2'
    await project.loadConfig()
    expect(project.projectRoot).toBe('/workspace/game-copy-2')
    await new Promise(r => setTimeout(r, 10))

    expect(rules.isCurrentProjectLoaded.value).toBe(true)
    expect(rules.content.value).toBe(SAMPLE_RON_B)
    expect(rules.dirty.value).toBe(false)

    // Switch back to `/workspace/game-copy-1`: copy-1's unsaved draft is preserved!
    serverRoot = '/workspace/game-copy-1'
    await project.loadConfig()
    await new Promise(r => setTimeout(r, 10))
    expect(rules.content.value).toBe(dirtyCopy1)
    expect(rules.dirty.value).toBe(true)

    rules.dispose()
  })

  it('sends expectedContent on PUT api/rules and blocks stale draft saves and simulations on 409 conflict', async () => {
    let diskContent = SAMPLE_RON_A
    const putPayloads: any[] = []
    let simCalled = false

    vi.stubGlobal(
      'fetch',
      vi.fn((input: any, init?: any) => {
        const url = String(input)
        const method = init?.method ?? 'GET'
        if (url === 'api/rules' && method === 'GET') {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                path: 'data/rules.ron',
                exists: true,
                content: diskContent,
                parsed: SAMPLE_PARSED_A,
                diagnostics: [],
              }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/rules/validate' && method === 'POST') {
          return Promise.resolve(
            new Response(
              JSON.stringify({ ok: true, parsed: SAMPLE_PARSED_A, diagnostics: [] }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/rules' && method === 'PUT') {
          const payload = JSON.parse(String(init?.body ?? '{}'))
          putPayloads.push(payload)
          if ('expectedContent' in payload && payload.expectedContent !== diskContent) {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  ok: false,
                  conflict: true,
                  error: 'rules.ron changed on disk since this draft was loaded.',
                }),
                { status: 409 },
              ),
            )
          }
          diskContent = payload.content
          return Promise.resolve(
            new Response(
              JSON.stringify({ ok: true, path: 'data/rules.ron', parsed: SAMPLE_PARSED_A, diagnostics: [] }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/studio/simulate-battle') {
          simCalled = true
          return Promise.resolve(new Response(JSON.stringify({ ok: true, runs: 50 }), { status: 200 }))
        }
        return Promise.resolve(new Response('[]', { status: 200 }))
      }),
    )

    const project = useProjectStore()
    project.projectRoot = '/proj-conflict'
    project.config = { name: 'ConflictGame', dataRoot: 'data', activities: [] } as any

    const rules = useBattleRulesEditor({ getActive: () => true })
    await rules.loadRules()

    // User edits draft locally, while an assistant proposal updates `diskContent` externally!
    const userDraft = `${SAMPLE_RON_A}\n// local edit`
    rules.onEditorUserInput(userDraft)
    diskContent = `${SAMPLE_RON_A}\n// newer assistant edit on disk`

    // 1. Direct save fails with 409 conflict and leaves `dirty === true` + external disk edit intact!
    const saved = await rules.saveRules()
    expect(saved).toBe(false)
    expect(putPayloads[0]).toEqual({
      content: userDraft,
      expectedContent: SAMPLE_RON_A,
    })
    expect(rules.dirty.value).toBe(true)
    expect(rules.errorMsg.value).toContain('changed on disk')

    // 2. Clear `errorMsg` and attempt `runSimulation()`: auto-save also hits 409 and blocks simulation!
    rules.errorMsg.value = ''
    rules.simEncounter.value = 'slime'
    await rules.runSimulation()
    expect(simCalled).toBe(false)
    expect(rules.simError.value).toContain('changed on disk')
    expect(diskContent).toContain('newer assistant edit on disk')

    // 3. Confirmed reload (`reloadRulesFromDisk`) respects cancellation, then picks up the newer disk version cleanly!
    expect(rules.hasDiskConflict.value).toBe(true)
    const cancelled = await rules.reloadRulesFromDisk(() => false)
    expect(cancelled).toBe(false)
    expect(rules.content.value).toBe(userDraft)
    expect(rules.hasDiskConflict.value).toBe(true)

    const confirmed = await rules.reloadRulesFromDisk(() => true)
    expect(confirmed).toBe(true)
    expect(rules.content.value).toBe(diskContent)
    expect(rules.dirty.value).toBe(false)
    expect(rules.hasDiskConflict.value).toBe(false)

    rules.dispose()
  })

  it('clears stale simulation reports when inputs or rules change, on failed runs, and ignores superseded in-flight responses', async () => {
    let resolveInFlightSim!: (resp: Response) => void
    let simCallIndex = 0

    vi.stubGlobal(
      'fetch',
      vi.fn((input: any, init?: any) => {
        const url = String(input)
        const method = init?.method ?? 'GET'
        if (url === 'api/rules' && method === 'GET') {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                path: 'data/rules.ron',
                exists: true,
                content: SAMPLE_RON_A,
                parsed: SAMPLE_PARSED_A,
                diagnostics: [],
              }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/rules/validate' && method === 'POST') {
          return Promise.resolve(
            new Response(
              JSON.stringify({ ok: true, parsed: SAMPLE_PARSED_A, diagnostics: [] }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/rules' && method === 'PUT') {
          return Promise.resolve(
            new Response(
              JSON.stringify({ ok: true, path: 'data/rules.ron', parsed: SAMPLE_PARSED_A, diagnostics: [] }),
              { status: 200 },
            ),
          )
        }
        if (url === 'api/studio/simulate-battle' && method === 'POST') {
          simCallIndex++
          if (simCallIndex === 1) {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  win_rate: 0.75,
                  turns_avg: 3.2,
                  turns_p95: 5,
                  avg_remaining_hp_pct: 64.0,
                }),
                { status: 200 },
              ),
            )
          }
          if (simCallIndex === 2) {
            return Promise.resolve(
              new Response(
                JSON.stringify({ error: 'Unknown encounter id' }),
                { status: 400 },
              ),
            )
          }
          return new Promise<Response>(resolve => {
            resolveInFlightSim = resolve
          })
        }
        return Promise.resolve(new Response('[]', { status: 200 }))
      }),
    )

    const project = useProjectStore()
    project.projectRoot = '/proj-sim-freshness'
    project.config = { name: 'SimFreshness', dataRoot: 'data', activities: [] } as any

    const rules = useBattleRulesEditor({ getActive: () => true })
    await rules.loadRules()

    // 1. Successful simulation populates `simReport` & `simReportContext`.
    rules.simEncounter.value = 'slime'
    rules.simRuns.value = 100
    await nextTick()
    await rules.runSimulation()
    expect(rules.simReport.value?.win_rate).toBe(0.75)
    expect(rules.simReportContext.value?.encounter).toBe('slime')
    expect(rules.simReportContext.value?.runs).toBe(100)

    // 2. Changing `simRuns` clears the stale report immediately!
    rules.simRuns.value = 250
    await nextTick()
    expect(rules.simReport.value).toBeNull()
    expect(rules.simReportContext.value).toBeNull()

    // 3. Failed simulation (#2) leaves `simReport` null alongside `simError`.
    await rules.runSimulation()
    expect(rules.simReport.value).toBeNull()
    expect(rules.simError.value).toContain('Unknown encounter id')

    // 4. Start simulation #3 (in-flight), then change `simEncounter` (or rules) BEFORE it resolves:
    //    the late response for the old encounter MUST NOT populate `simReport`!
    const sim3Promise = rules.runSimulation()
    await nextTick()
    rules.simEncounter.value = 'dragon_boss'
    await nextTick()
    expect(rules.simulating.value).toBe(false)
    resolveInFlightSim(
      new Response(
        JSON.stringify({
          win_rate: 0.99,
          turns_avg: 1.5,
          turns_p95: 2,
          avg_remaining_hp_pct: 95.0,
        }),
        { status: 200 },
      ),
    )
    await sim3Promise
    expect(rules.simReport.value).toBeNull()
    expect(rules.simReportContext.value).toBeNull()

    rules.dispose()
  })
})
