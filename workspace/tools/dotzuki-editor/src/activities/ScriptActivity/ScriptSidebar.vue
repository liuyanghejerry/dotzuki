<script setup lang="ts">
import { ref, computed, nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import { storeToRefs } from 'pinia'
import { useScriptActivity, type ScriptFile } from '@/composables/useScriptActivity'

const { t } = useI18n()
const store = useScriptActivity()
const { files, activeFile, loading, error } = storeToRefs(store)

const search = ref('')
const dialogMode = ref<'create' | 'rename' | null>(null)
const dialogValue = ref('')
const renameTarget = ref<ScriptFile | null>(null)
const dialogInput = ref<HTMLInputElement | null>(null)

const filteredFiles = computed(() => {
  const q = search.value.toLowerCase().trim()
  if (!q) return files.value
  return files.value.filter(f => f.path.toLowerCase().includes(q))
})

function displayName(file: ScriptFile): string {
  const noExt = file.displayPath.replace(/\.[^./]+$/, '')
  return noExt.replace(/\/script$/, '') || file.name
}

function isActive(file: ScriptFile): boolean {
  return file.path === activeFile.value
}

async function ensureSavedBeforeSwitch(): Promise<boolean> {
  if (store.dirty && store.activeFile) {
    if (window.confirm(t('script.confirmSwitch'))) {
      if (!await store.saveFile(store.activeFile, store.content)) return false
    }
  }
  return true
}

async function handleSelect(path: string) {
  if (store.activeFile === path || store.saving) return
  if (!await ensureSavedBeforeSwitch()) return
  await store.loadFile(path)
}

async function onCreate() {
  if (store.saving) return
  dialogMode.value = 'create'
  renameTarget.value = null
  dialogValue.value = 'NewScene.scene'
  await nextTick()
  dialogInput.value?.focus()
  dialogInput.value?.select()
}

async function onRename(file: ScriptFile) {
  if (store.saving) return
  dialogMode.value = 'rename'
  renameTarget.value = file
  dialogValue.value = file.displayPath
  await nextTick()
  dialogInput.value?.focus()
  dialogInput.value?.select()
}

function closeDialog() {
  dialogMode.value = null
  renameTarget.value = null
  dialogValue.value = ''
}

async function submitDialog() {
  const val = dialogValue.value.trim()
  const mode = dialogMode.value
  const target = renameTarget.value
  if (!val || !mode) {
    closeDialog()
    return
  }
  if (mode === 'create') {
    if (!await ensureSavedBeforeSwitch()) return
    const ok = await store.createFile(val)
    if (ok) closeDialog()
  } else if (mode === 'rename' && target) {
    if (val === target.displayPath) {
      closeDialog()
      return
    }
    const ok = await store.renameFile(target.path, val)
    if (ok) closeDialog()
  }
}

async function onDelete(file: ScriptFile) {
  if (!window.confirm(t('script.deleteConfirm', { name: file.displayPath }))) return
  await store.deleteFile(file.path)
}
</script>

<template>
  <div class="flex flex-col h-full bg-surface">
    <div class="px-4 py-4 border-b border-border shrink-0">
      <div class="flex items-center justify-between mb-2">
        <h2 class="text-sm font-semibold text-ink-secondary">{{ $t('script.title') }}</h2>
        <div class="flex items-center gap-1">
          <button
            class="text-xs text-ink-secondary hover:text-ink transition-colors px-1.5 py-0.5 rounded-control bg-raised hover:bg-overlay"
            :title="$t('script.newFile')"
            @click="onCreate"
          >＋</button>
          <button
            class="text-xs text-ink-faint hover:text-ink-body transition-colors px-1.5 py-0.5 rounded-control hover:bg-raised"
            :title="$t('script.refresh')"
            @click="store.fetchFiles()"
          >↻</button>
        </div>
      </div>
      <div v-if="dialogMode" class="mb-2 p-2 rounded-control bg-raised border border-border space-y-1.5">
        <div class="text-micro text-ink-muted">
          {{ dialogMode === 'create' ? $t('script.newFilePrompt') : $t('script.renamePrompt') }}
        </div>
        <input
          ref="dialogInput"
          v-model="dialogValue"
          type="text"
          class="w-full bg-inset border border-border rounded-control text-xs px-2 py-1 text-ink focus:outline-none focus:border-accent-strong/50"
          @keydown.enter.prevent="submitDialog"
          @keydown.esc.prevent="closeDialog"
        />
        <div class="flex justify-end gap-1">
          <button
            type="button"
            class="px-2 py-0.5 text-xs rounded-control bg-surface hover:bg-overlay text-ink-muted"
            @click="closeDialog"
          >{{ $t('common.cancel') }}</button>
          <button
            type="button"
            class="px-2 py-0.5 text-xs rounded-control bg-accent text-white hover:opacity-90"
            @click="submitDialog"
          >{{ $t('common.confirm') }}</button>
        </div>
      </div>
      <div class="relative">
        <input
          v-model="search"
          type="text"
          :placeholder="$t('script.search')"
          class="w-full bg-inset border border-border rounded-control text-xs px-2.5 py-1.5 text-ink-secondary placeholder-ink-faint
                 focus:outline-none focus:border-accent-strong/50 transition-colors"
        />
        <span
          v-if="search"
          class="absolute right-2 top-1/2 -translate-y-1/2 text-ink-disabled cursor-pointer text-xs hover:text-ink-muted"
          @click="search = ''"
        >×</span>
      </div>
    </div>

    <div class="flex-1 overflow-y-auto">
      <div v-if="loading" class="flex items-center justify-center py-8 text-xs text-ink-faint">
        {{ $t('script.loading') }}
      </div>
      <div v-else-if="error" class="px-3 py-4 text-xs text-danger-ink">
        {{ error }}
      </div>
      <div v-else-if="filteredFiles.length === 0" class="px-3 py-4 text-xs text-ink-faint">
        <template v-if="search">{{ $t('script.noMatch', { query: search }) }}</template>
        <template v-else>{{ $t('script.noScripts') }}</template>
      </div>
      <div v-else class="py-1">
        <div
          v-for="file in filteredFiles"
          :key="file.path"
          class="group relative"
        >
          <button
            class="w-full text-left pr-12 py-2 text-xs font-mono transition-colors truncate block hover:bg-raised/50"
            :class="isActive(file) ? 'bg-accent/20 text-accent-ink border-l-2 border-accent-ink pl-2.5' : 'text-ink-muted border-l-2 border-transparent pl-2.5'"
            @click="handleSelect(file.path)"
          >
            {{ displayName(file) }}
          </button>
          <button
            @click.stop="onRename(file)"
            class="absolute right-6 top-1/2 -translate-y-1/2 px-1 text-xs rounded-control opacity-0 group-hover:opacity-100 text-ink-faint hover:bg-raised hover:text-ink-secondary"
            :title="$t('script.rename')"
          >✎</button>
          <button
            @click.stop="onDelete(file)"
            class="absolute right-1 top-1/2 -translate-y-1/2 px-1 text-xs rounded-control opacity-0 group-hover:opacity-100 text-ink-faint hover:bg-danger-surface hover:text-danger-ink"
            :title="$t('script.delete')"
          >🗑</button>
        </div>
      </div>
    </div>

    <div class="px-4 py-2.5 border-t border-border text-micro text-ink-disabled shrink-0">
      {{ files.length }} {{ $t('script.files') }}
    </div>
  </div>
</template>
