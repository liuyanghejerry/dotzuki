import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { extractThemeNames } from '@/lib/systemGuiCatalog'

/** Derive a valid PascalCase `screen <Name>` identifier from a `.gui` filename. */
export function deriveGuiScreenIdentifier(fileName: string): string {
  const stem = fileName
    .replace(/^.*[\\/]/, '')
    .replace(/\.(gui|theme|style)$/i, '')
  const parts = stem.split(/[^A-Za-z0-9]+/).filter(Boolean)
  if (parts.length === 0) return 'Main'
  const pascal = parts
    .map(p => p.charAt(0).toUpperCase() + p.slice(1))
    .join('')
  return /^[0-9]/.test(pascal) ? `Screen${pascal}` : pascal
}

/** Pinia store backing the UI-layout (`.gui`) activity — shared between the
 *  sidebar (file list) and the main editor. Mirrors `useScriptActivity` but
 *  talks to the `/api/gui` endpoints (resolved server-side against `guiRoot`). */
export const useGuiActivity = defineStore('guiActivity', () => {
  const files = ref<string[]>([])
  const activeFile = ref<string>('')
  const content = ref<string>('')
  const originalContent = ref<string>('')
  const loading = ref(false)
  const saving = ref(false)
  const error = ref<string | null>(null)
  const themeSourceCache = new Map<string, string>()

  let loadId = 0

  const dirty = computed(() => content.value !== originalContent.value)

  async function fetchThemeEntries(): Promise<Array<{ path: string; source: string }>> {
    try {
      const resp = await fetch('api/gui/themes')
      if (resp.ok) {
        const data = (await resp.json()) as { sources?: string[]; byFile?: Record<string, string> }
        if (data.byFile && typeof data.byFile === 'object') {
          const nextByFile: Record<string, string> = { ...data.byFile }
          if (activeFile.value && /\.theme$/i.test(activeFile.value)) {
            const matchKey = Object.keys(nextByFile).find(
              k => k === activeFile.value || k.endsWith('/' + activeFile.value),
            )
            if (matchKey) nextByFile[matchKey] = content.value
            else nextByFile[activeFile.value] = content.value
          }
          return Object.keys(nextByFile)
            .sort((a, b) => a.localeCompare(b))
            .map(k => ({ path: k, source: nextByFile[k]! }))
        }
        if (Array.isArray(data.sources)) {
          return data.sources.map((source, i) => ({ path: `theme_${i}.theme`, source }))
        }
      }
    } catch {
      // fall back to direct /api/gui listing below
    }
    let list = files.value
    if (list.length === 0) {
      try {
        const resp = await fetch('api/gui')
        if (resp.ok) list = ((await resp.json()) as string[]).slice().sort()
      } catch {
        return []
      }
    }
    const themeFiles = list.filter(f => f.endsWith('.theme'))
    const out: Array<{ path: string; source: string }> = []
    for (const name of themeFiles) {
      if (activeFile.value === name) {
        out.push({ path: name, source: content.value })
        continue
      }
      const cached = themeSourceCache.get(name)
      if (cached !== undefined) {
        out.push({ path: name, source: cached })
        continue
      }
      try {
        const resp = await fetch(`api/gui/${encodeURIComponent(name)}`)
        if (resp.ok) {
          const txt = await resp.text()
          themeSourceCache.set(name, txt)
          out.push({ path: name, source: txt })
        }
      } catch {
        // ignore unreadable theme file in preview
      }
    }
    return out
  }

  async function fetchThemeSources(): Promise<string[]> {
    return (await fetchThemeEntries()).map(e => e.source)
  }

  async function fetchFiles(): Promise<void> {
    loading.value = true
    error.value = null
    try {
      const resp = await fetch('api/gui')
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      files.value = (await resp.json() as string[]).slice().sort()
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to list layouts'
      files.value = []
    } finally {
      loading.value = false
    }
  }

  async function loadFile(name: string): Promise<void> {
    const request = ++loadId
    loading.value = true
    error.value = null
    try {
      const resp = await fetch(`api/gui/${encodeURIComponent(name)}`)
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      const text = await resp.text()
      if (request !== loadId) return
      activeFile.value = name
      originalContent.value = text
      content.value = text
    } catch (e) {
      if (request !== loadId) return
      error.value = e instanceof Error ? e.message : 'Failed to load layout'
    } finally {
      if (request === loadId) loading.value = false
    }
  }

  async function saveFile(name: string, body: string): Promise<void> {
    saving.value = true
    error.value = null
    try {
      const resp = await fetch(`api/gui/${encodeURIComponent(name)}`, {
        method: 'PUT',
        headers: { 'Content-Type': 'text/plain' },
        body,
      })
      if (!resp.ok) {
        const msg = await resp.json().then(j => j.error).catch(() => 'Unknown error')
        throw new Error(msg)
      }
      // Only update the saved baseline when `name` is still the active document,
      // and never overwrite newer edits typed while the PUT was in flight.
      if (activeFile.value === name) {
        originalContent.value = body
      }
      if (/\.theme$/i.test(name)) {
        themeSourceCache.set(name, body)
      }
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to save layout'
    } finally {
      saving.value = false
    }
  }

  async function fetchAvailableThemes(): Promise<string[]> {
    const sources = await fetchThemeSources()
    return extractThemeNames(sources)
  }

  async function createFile(rawName: string, initialBody?: string): Promise<boolean> {
    let name = rawName.trim().replace(/^\/+/, '')
    if (!name) return false
    if (!/\.(gui|theme|style)$/i.test(name)) name += '.gui'
    const screenId = deriveGuiScreenIdentifier(name)
    const starter = initialBody ?? (name.endsWith('.theme')
      ? '@theme default {\n  surface = "#10141c"\n  border = "#475569"\n  text = "#f8fafc"\n  muted = "#94a3b8"\n  accent = "#38bdf8"\n}\n'
      : name.endsWith('.style')
        ? '@style card {\n  padding = 6\n}\n'
        : `screen ${screenId} {\n  text(@t("Hello", "你好")) {\n    rect = {tx: 1, ty: 1}\n  }\n}\n`)
    saving.value = true
    error.value = null
    try {
      const resp = await fetch('api/gui-create', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, body: starter }),
      })
      const body = await resp.json().catch(() => ({}))
      if (!resp.ok || !body.ok) {
        throw new Error(body.error ?? 'Failed to create layout')
      }
      const createdName: string = body.name ?? name
      await fetchFiles()
      await loadFile(createdName)
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to create layout'
      return false
    } finally {
      saving.value = false
    }
  }

  async function renameFile(from: string, rawTo: string): Promise<boolean> {
    let to = rawTo.trim().replace(/^\/+/, '')
    if (!to || to === from) return false
    if (!/\.(gui|theme|style)$/i.test(to)) {
      const extMatch = /\.(gui|theme|style)$/i.exec(from)
      to += extMatch ? extMatch[0] : '.gui'
    }
    error.value = null
    try {
      const resp = await fetch('api/gui-rename', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ from, to }),
      })
      const body = await resp.json().catch(() => ({}))
      if (!resp.ok || !body.ok) throw new Error(body.error ?? 'Failed to rename file')
      await fetchFiles()
      if (activeFile.value === from) activeFile.value = body.to ?? to
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to rename file'
      return false
    }
  }

  async function deleteFile(name: string): Promise<boolean> {
    error.value = null
    try {
      const resp = await fetch('api/gui-delete', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ file: name }),
      })
      const body = await resp.json().catch(() => ({}))
      if (!resp.ok || !body.ok) throw new Error(body.error ?? 'Failed to delete file')
      if (activeFile.value === name) {
        activeFile.value = ''
        content.value = ''
        originalContent.value = ''
      }
      themeSourceCache.delete(name)
      await fetchFiles()
      return true
    } catch (e) {
      error.value = e instanceof Error ? e.message : 'Failed to delete file'
      return false
    }
  }

  return {
    files, activeFile, content, originalContent, dirty, loading, saving, error,
    fetchFiles, fetchThemeEntries, fetchThemeSources, fetchAvailableThemes, loadFile, saveFile, createFile, renameFile, deleteFile,
  }
})
