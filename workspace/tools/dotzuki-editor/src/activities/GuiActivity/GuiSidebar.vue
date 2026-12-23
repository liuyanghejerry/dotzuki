<template>
  <div class="p-2 flex flex-col h-full">
    <div class="px-2 py-1 flex items-center justify-between">
      <span class="text-xs font-semibold text-ink-muted uppercase tracking-wide">
        {{ $t('gui.layouts') }}
      </span>
      <button
        @click="onCreate"
        :title="$t('gui.newFile')"
        class="px-1.5 py-0.5 text-xs rounded-control bg-raised hover:bg-overlay text-ink-secondary"
      >＋</button>
    </div>
    <div v-if="store.loading" class="px-2 py-2 text-xs text-ink-faint">{{ $t('app.loading') }}</div>
    <div v-else-if="!store.files.length" class="px-2 py-2 text-xs text-ink-faint">{{ $t('common.none') }}</div>
    <ul v-else class="mt-1 space-y-0.5 flex-1 overflow-y-auto">
      <li v-for="name in store.files" :key="name" class="group relative">
        <button
          @click="open(name)"
          :class="[
            'w-full text-left pl-2 pr-12 py-1 text-sm rounded-control truncate',
            store.activeFile === name ? 'bg-accent text-white' : 'text-ink-body hover:bg-raised',
          ]"
        >{{ iconFor(name) }} {{ name }}</button>
        <button
          @click.stop="onRename(name)"
          class="absolute right-6 top-1/2 -translate-y-1/2 px-1 text-xs rounded-control opacity-0 group-hover:opacity-100 text-ink-faint hover:bg-surface hover:text-ink-secondary"
          :title="$t('assets.rename')"
        >✎</button>
        <button
          @click.stop="onDelete(name)"
          class="absolute right-1 top-1/2 -translate-y-1/2 px-1 text-xs rounded-control opacity-0 group-hover:opacity-100 text-ink-faint hover:bg-danger-surface hover:text-danger-ink"
          :title="$t('common.delete')"
        >🗑</button>
      </li>
    </ul>
  </div>
</template>

<script setup lang="ts">
import { onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useGuiActivity } from '@/composables/useGuiActivity'

const { t } = useI18n()
const store = useGuiActivity()

function iconFor(name: string): string {
  if (name.endsWith('.theme')) return '🎭'
  if (name.endsWith('.style')) return '✨'
  return '🎨'
}

async function open(name: string) {
  if (store.dirty && !confirm('Discard unsaved changes?')) return
  await store.loadFile(name)
}

async function onCreate() {
  const name = window.prompt(t('gui.newFilePrompt'), 'screen.gui')
  if (!name) return
  await store.createFile(name)
}

async function onRename(name: string) {
  const next = window.prompt(t('gui.renamePrompt'), name)
  if (!next || next.trim() === name) return
  await store.renameFile(name, next)
}

async function onDelete(name: string) {
  if (!window.confirm(t('gui.deleteConfirm', { name }))) return
  await store.deleteFile(name)
}

onMounted(() => {
  if (!store.files.length) store.fetchFiles()
})
</script>
