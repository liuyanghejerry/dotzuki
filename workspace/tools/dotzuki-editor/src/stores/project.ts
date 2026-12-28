import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import type { ProjectConfig, ActivityDef } from '@/types'

const BUILTIN_SETTINGS_ACTIVITY: ActivityDef = {
  id: 'settings',
  label: { en: 'Settings', zh: '设置' },
  icon: 'settings',
  type: 'settings',
  enabled: true,
  config: {},
}

export const useProjectStore = defineStore('project', () => {
  const config = ref<ProjectConfig | null>(null)
  const projectRoot = ref('')
  const loading = ref(false)
  const error = ref<string | null>(null)

  const enabledActivities = computed<ActivityDef[]>(() => {
    if (!config.value) return []
    const list = config.value.activities.filter(a => a.enabled !== false)
    if (!list.some(a => a.type === 'settings')) {
      const fallbackId = config.value.activities.some(a => a.id === 'settings')
        ? '__builtin_settings__'
        : 'settings'
      return [...list, { ...BUILTIN_SETTINGS_ACTIVITY, id: fallbackId }]
    }
    return list
  })

  async function loadConfig() {
    loading.value = true
    error.value = null
    try {
      const [resp, rootResp] = await Promise.all([
        fetch('api/project'),
        fetch('api/project/root').catch(() => null),
      ])
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      const nextConfig = await resp.json()
      let nextRoot = ''
      if (rootResp && rootResp.ok) {
        const rj = await rootResp.json().catch(() => null)
        nextRoot =
          typeof rj?.projectRoot === 'string'
            ? rj.projectRoot
            : typeof rj?.root === 'string'
              ? rj.root
              : ''
      }
      projectRoot.value = nextRoot
      config.value = nextConfig
    } catch (e) {
      config.value = null
      projectRoot.value = ''
      error.value = e instanceof Error ? e.message : 'Failed to load project config'
    } finally {
      loading.value = false
    }
  }

  let themeSeq = 0
  let themeChain: Promise<void> = Promise.resolve()

  function setGameTheme(theme: string | null): Promise<boolean> {
    const seq = ++themeSeq
    const normalized = theme && theme.trim() ? theme.trim() : null
    error.value = null
    let resolveResult!: (ok: boolean) => void
    const resultPromise = new Promise<boolean>((resolve) => {
      resolveResult = resolve
    })
    themeChain = themeChain.then(async () => {
      try {
        const resp = await fetch('api/project/game-theme', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ theme: normalized }),
        })
        const body = await resp.json().catch(() => ({}))
        if (!resp.ok || !body.ok) {
          throw new Error(body.error ?? 'Failed to update game theme')
        }
        // Serialized execution guarantees server write order equals click order,
        // so every settled success reflects the authoritative on-disk config.
        if (body.config) {
          config.value = body.config
        } else if (config.value) {
          const nextGame = { ...(config.value.game ?? {}) }
          if (body.theme) nextGame.theme = body.theme
          else delete nextGame.theme
          config.value = { ...config.value, game: nextGame }
        }
        resolveResult(true)
      } catch (e) {
        if (seq === themeSeq) {
          error.value = e instanceof Error ? e.message : 'Failed to update game theme'
        }
        resolveResult(false)
      }
    })
    return resultPromise
  }

  function getActivity(id: string): ActivityDef | undefined {
    return config.value?.activities.find(a => a.id === id)
      ?? enabledActivities.value.find(a => a.id === id)
  }

  return { config, projectRoot, loading, error, enabledActivities, loadConfig, setGameTheme, getActivity }
})
