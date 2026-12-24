import { defineStore } from 'pinia'
import { ref, computed } from 'vue'

export interface ScriptFile {
  name: string
  isDir: boolean
  size: number
  path: string
  displayPath: string
}

export const useScriptActivity = defineStore('scriptActivity', () => {
  const files = ref<ScriptFile[]>([])
  const activeFile = ref<string>('')
  /** A file (relative path) to open on next mount — set by cross-activity jumps. */
  const pendingFile = ref<string>('')
  const content = ref<string>('')
  const originalContent = ref<string>('')
  const loading = ref(false)
  const saving = ref(false)
  const error = ref<string | null>(null)

  let loadId = 0

  const dirty = computed(() => content.value !== originalContent.value)

  const activeFileName = computed(() => {
    if (!activeFile.value) return ''
    const lastSlash = activeFile.value.lastIndexOf('/')
    return lastSlash >= 0 ? activeFile.value.slice(lastSlash + 1) : activeFile.value
  })

  function apiUrl(file?: string): string {
    const params = new URLSearchParams({ scope: 'project' })
    if (file) params.set('file', file)
    return 'api/scripts?' + params
  }

  async function fetchFiles(): Promise<void> {
    loading.value = true
    error.value = null
    try {
      const resp = await fetch(apiUrl())
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      const raw = await resp.json() as ScriptFile[]
      files.value = raw.filter(f => !f.isDir)
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to list scripts'
      files.value = []
    } finally {
      loading.value = false
    }
  }

  async function loadFile(path: string): Promise<void> {
    const request = ++loadId
    loading.value = true
    error.value = null
    try {
      const resp = await fetch(apiUrl(path))
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      const text = await resp.text()
      if (request !== loadId) return
      activeFile.value = path
      originalContent.value = text
      content.value = text
    } catch (e) {
      if (request !== loadId) return
      error.value = e instanceof Error ? e.message : 'Failed to load script'
    } finally {
      if (request === loadId) loading.value = false
    }
  }

  async function saveFile(path: string, body: string): Promise<boolean> {
    saving.value = true
    error.value = null
    try {
      const resp = await fetch(apiUrl(path), {
        method: 'PUT',
        headers: { 'Content-Type': 'text/plain' },
        body,
      })
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      if (activeFile.value === path) originalContent.value = body
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to save script'
      return false
    } finally {
      saving.value = false
    }
  }

  function buildStarterForPath(relPath: string): string | undefined {
    if (/\.js$/i.test(relPath)) {
      return [
        'export async function storyline_main() {',
        '  await game.showText(game.t("Hello!", "你好！"));',
        '}',
        '',
      ].join('\n')
    }
    if (/\.scene$/i.test(relPath)) {
      const parts = relPath.replace(/\\/g, '/').split('/').filter(Boolean)
      let rawStem = (parts[parts.length - 1] ?? 'NewScene').replace(/\.[^.]+$/, '')
      if (rawStem.toLowerCase() === 'script' && parts.length >= 2) {
        rawStem = parts[parts.length - 2]!
      }
      const cleaned = rawStem.replace(/[^A-Za-z0-9_]/g, '_') || 'NewScene'
      const ident = /^[A-Za-z_]/.test(cleaned) ? cleaned : `Scene_${cleaned}`
      return [
        `game_scene ${ident} {`,
        '  @storylines {',
        '    @speaker("Guide") {',
        '      @t("Hello!", "你好！")',
        '    }',
        '  }',
        '}',
        '',
      ].join('\n')
    }
    return undefined
  }

  async function createFile(rawName: string): Promise<boolean> {
    const rel = rawName.trim().replace(/^\/+/, '')
    if (!rel) return false
    saving.value = true
    error.value = null
    try {
      const starter = buildStarterForPath(rel)
      const resp = await fetch('api/scripts-create?scope=project', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(starter !== undefined ? { name: rel, body: starter } : { name: rel }),
      })
      const body = await resp.json().catch(() => ({}))
      if (!resp.ok || !body.ok) {
        throw new Error(body.error ?? 'Failed to create script')
      }
      const createdPath: string = body.path
      await fetchFiles()
      await loadFile(createdPath)
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to create script'
      return false
    } finally {
      saving.value = false
    }
  }

  async function renameFile(fromPath: string, rawTo: string): Promise<boolean> {
    let to = rawTo.trim().replace(/^\/+/, '')
    if (!to) return false
    if (!/\.(scene|js)$/i.test(to)) {
      const ext = /\.js$/i.test(fromPath) ? '.js' : '.scene'
      to += ext
    }
    if (!to.includes('/') && fromPath.includes('/')) {
      to = fromPath.slice(0, fromPath.lastIndexOf('/') + 1) + to
    }
    if (to === fromPath) return false
    error.value = null
    try {
      const resp = await fetch('api/scripts-rename?scope=project', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ from: fromPath, to }),
      })
      const body = await resp.json().catch(() => ({}))
      if (!resp.ok || !body.ok) throw new Error(body.error ?? 'Failed to rename script')
      await fetchFiles()
      if (activeFile.value === fromPath) activeFile.value = body.to ?? to
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to rename script'
      return false
    }
  }

  async function deleteFile(filePath: string): Promise<boolean> {
    error.value = null
    try {
      const resp = await fetch('api/scripts-delete?scope=project', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ file: filePath }),
      })
      const body = await resp.json().catch(() => ({}))
      if (!resp.ok || !body.ok) throw new Error(body.error ?? 'Failed to delete script')
      if (activeFile.value === filePath) {
        activeFile.value = ''
        content.value = ''
        originalContent.value = ''
      }
      await fetchFiles()
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to delete script'
      return false
    }
  }

  return {
    files,
    activeFile,
    pendingFile,
    activeFileName,
    content,
    originalContent,
    dirty,
    loading,
    saving,
    error,
    apiUrl,
    fetchFiles,
    loadFile,
    saveFile,
    createFile,
    renameFile,
    deleteFile,
  }
})
