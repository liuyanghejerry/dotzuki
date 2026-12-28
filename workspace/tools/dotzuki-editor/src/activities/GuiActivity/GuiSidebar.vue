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
    <div v-if="dialogMode" class="mx-2 my-1 p-2 rounded-control bg-raised border border-border space-y-1.5">
      <div class="text-micro text-ink-muted">
        {{ dialogMode === 'create' ? $t('gui.newFilePrompt') : $t('gui.renamePrompt') }}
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
    <div v-if="store.error" class="px-2 py-1 text-xs text-danger-ink">{{ store.error }}</div>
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

    <div class="mt-2 pt-2 border-t border-border shrink-0">
      <button
        type="button"
        class="w-full px-2 py-1 flex items-center justify-between text-xs font-semibold text-ink-muted uppercase tracking-wide hover:text-ink-secondary"
        @click="showSystemSlots = !showSystemSlots"
      >
        <span>{{ $t('gui.systemScreens') }}</span>
        <span>{{ showSystemSlots ? '▾' : '▸' }}</span>
      </button>
      <ul v-if="showSystemSlots" class="mt-1 space-y-0.5 max-h-56 overflow-y-auto">
        <li v-for="slot in SYSTEM_GUI_SLOTS" :key="slot.slot">
          <button
            type="button"
            class="w-full px-2 py-1 flex items-center justify-between gap-2 text-xs rounded-control text-ink-body hover:bg-raised"
            :class="{ 'bg-accent text-white hover:bg-accent': activeSlotId === slot.slot }"
            :title="slotDescription(slot)"
            @click="openOrCreateSlot(slot)"
          >
            <span class="truncate">{{ slot.slot }}</span>
            <span
              class="text-tiny shrink-0"
              :class="existingFileFor(slot) ? (activeSlotId === slot.slot ? 'text-white' : 'text-accent-ink') : 'text-ink-faint'"
            >
              {{ existingFileFor(slot) ? '●' : '+' }}
            </span>
          </button>
        </li>
      </ul>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, nextTick, onMounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useGuiActivity } from '@/composables/useGuiActivity'
import {
  SYSTEM_GUI_SLOTS,
  extractDeclaredScreenName,
  findSystemGuiSlotByFile,
  type SystemGuiSlotDef,
} from '@/lib/systemGuiCatalog'

const { t, locale } = useI18n()
const store = useGuiActivity()

const dialogMode = ref<'create' | 'rename' | null>(null)
const dialogValue = ref('')
const renameTarget = ref('')
const dialogInput = ref<HTMLInputElement | null>(null)
const showSystemSlots = ref(true)
const declaredScreens = ref<Record<string, string | undefined>>({})

let screenScanGen = 0
async function refreshDeclaredScreens(files: string[]) {
  const gen = ++screenScanGen
  const next: Record<string, string | undefined> = {}
  const guiFiles = files.filter(f => /\.gui$/i.test(f))
  await Promise.all(guiFiles.map(async (name) => {
    if (store.activeFile === name) {
      next[name] = extractDeclaredScreenName(store.content)
      return
    }
    try {
      const resp = await fetch(`api/gui/${encodeURIComponent(name)}`)
      if (resp.ok) {
        next[name] = extractDeclaredScreenName(await resp.text())
      }
    } catch {
      // keep stem fallback
    }
  }))
  if (gen === screenScanGen) {
    // Preserve the latest synchronous edit for the active file if edited mid-fetch.
    if (store.activeFile && /\.gui$/i.test(store.activeFile)) {
      next[store.activeFile] = extractDeclaredScreenName(store.content)
    }
    declaredScreens.value = next
  }
}

const activeSlotId = computed(() => {
  const liveScreen = /\.gui$/i.test(store.activeFile)
    ? extractDeclaredScreenName(store.content)
    : undefined
  return findSystemGuiSlotByFile(store.activeFile, liveScreen)?.slot ?? null
})

function existingFileFor(slot: SystemGuiSlotDef): string | undefined {
  // Match declared `screen <Name>` first, then filename stem fallback (mirrors SystemUiCache).
  const byDeclared = store.files.find(name => {
    const screen = declaredScreens.value[name]
    if (!screen) return false
    const lower = screen.toLowerCase()
    return slot.slot.toLowerCase() === lower || slot.aliases.some(a => a.toLowerCase() === lower)
  })
  if (byDeclared) return byDeclared
  return store.files.find(name => {
    const matched = findSystemGuiSlotByFile(name, declaredScreens.value[name])
    return matched?.slot === slot.slot
  })
}

function slotDescription(slot: SystemGuiSlotDef): string {
  return locale.value.startsWith('zh') ? slot.description.zh : slot.description.en
}

async function openOrCreateSlot(slot: SystemGuiSlotDef) {
  if (store.saving) return
  const existing = existingFileFor(slot)
  if (existing) {
    await open(existing)
    return
  }
  if (!confirmDiscardIfDirty()) return
  await store.createFile(slot.fileName, slot.starterTemplate)
}

function iconFor(name: string): string {
  if (name.endsWith('.theme')) return '🎭'
  if (name.endsWith('.style')) return '✨'
  return '🎨'
}

function confirmDiscardIfDirty(): boolean {
  if (!store.dirty) return true
  return window.confirm('Discard unsaved changes?')
}

async function open(name: string) {
  if (store.activeFile === name || store.saving) return
  if (!confirmDiscardIfDirty()) return
  await store.loadFile(name)
}

async function onCreate() {
  if (store.saving) return
  dialogMode.value = 'create'
  renameTarget.value = ''
  dialogValue.value = 'screen.gui'
  await nextTick()
  dialogInput.value?.focus()
  dialogInput.value?.select()
}

async function onRename(name: string) {
  if (store.saving) return
  dialogMode.value = 'rename'
  renameTarget.value = name
  dialogValue.value = name
  await nextTick()
  dialogInput.value?.focus()
  dialogInput.value?.select()
}

function closeDialog() {
  dialogMode.value = null
  renameTarget.value = ''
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
    if (!confirmDiscardIfDirty()) return
    const ok = await store.createFile(val)
    if (ok) closeDialog()
  } else if (mode === 'rename' && target) {
    if (val === target) {
      closeDialog()
      return
    }
    const ok = await store.renameFile(target, val)
    if (ok) closeDialog()
  }
}

async function onDelete(name: string) {
  if (!window.confirm(t('gui.deleteConfirm', { name }))) return
  await store.deleteFile(name)
}

watch(() => store.files, (files) => {
  void refreshDeclaredScreens(files)
}, { immediate: true })

watch(() => [store.activeFile, store.content] as const, ([name, body]) => {
  screenScanGen++
  if (name && /\.gui$/i.test(name)) {
    declaredScreens.value = {
      ...declaredScreens.value,
      [name]: extractDeclaredScreenName(body),
    }
  }
})

onMounted(() => {
  if (!store.files.length) store.fetchFiles()
})
</script>
