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
      const resp = await fetch('api/project')
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      config.value = await resp.json()
      try {
        const rootResp = await fetch('api/project/root')
        if (rootResp.ok) {
          const rj = await rootResp.json()
          projectRoot.value = typeof rj?.root === 'string' ? rj.root : ''
        }
      } catch { /* best-effort in isolated unit tests */ }
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to load project config'
    } finally {
      loading.value = false
    }
  }

  function getActivity(id: string): ActivityDef | undefined {
    return config.value?.activities.find(a => a.id === id)
      ?? enabledActivities.value.find(a => a.id === id)
  }

  return { config, projectRoot, loading, error, enabledActivities, loadConfig, getActivity }
})
