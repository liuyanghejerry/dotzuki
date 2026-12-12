<template>
  <div class="h-full flex flex-col bg-canvas text-ink">
    <!-- Toolbar -->
    <div class="flex flex-wrap items-center gap-3 px-4 py-2 bg-surface border-b border-border shrink-0">
      <span class="text-sm font-semibold text-ink-secondary">🎮 {{ $t('play.title') }}</span>
      <button v-if="canPreview" data-testid="device-toggle" @click="toggleDevice"
        class="flex items-center gap-1 px-2 py-1 text-xs rounded-control"
        :aria-pressed="deviceMode"
        :class="deviceMode ? 'bg-accent-selected text-accent-ink-strong' : 'bg-raised hover:bg-overlay'">
        <Smartphone :size="14" />{{ t('device.title') }}
      </button>
      <button
        @click="restart"
        :disabled="status === 'loading'"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ $t('play.restart') }}</button>
      <button
        @click="clearSave"
        :disabled="status === 'loading'"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ $t('play.clearSave') }}</button>
      <button
        @click="toggleMute"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay"
        :title="muted ? 'Unmute' : 'Mute'"
      >{{ muted ? '🔇' : '🔊' }}</button>
      <label class="flex items-center gap-1 text-xs text-ink-muted">
        {{ $t('play.language') }}
        <select
          data-testid="play-language"
          v-model="selectedLanguage"
          @change="changeLanguage"
          :disabled="status === 'loading'"
          class="rounded-control border border-border bg-raised px-1.5 py-1 text-ink"
        >
          <option v-for="language in playLanguages" :key="language" :value="language">
            {{ language }}
          </option>
        </select>
      </label>
      <button
        @click="exportGame('web')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'web' ? $t('play.exporting') : $t('play.exportWeb') }}</button>
      <button
        @click="exportGame('wechat-game')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'wechat-game' ? $t('play.exporting') : $t('play.exportWechatGame') }}</button>
      <button
        @click="exportGame('xiaohongshu')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'xiaohongshu' ? $t('play.exporting') : $t('play.exportXiaohongshu') }}</button>
      <button
        @click="exportGame('native')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'native' ? $t('play.exporting') : $t('play.exportNative') }}</button>
      <button
        @click="exportGame('android')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'android' ? $t('play.exporting') : $t('play.exportAndroid') }}</button>
      <button
        @click="exportGame('harmony')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'harmony' ? $t('play.exporting') : $t('play.exportHarmony') }}</button>
      <span
        class="text-xs"
        :class="status === 'error' ? 'text-danger-ink' : status === 'running' ? 'text-success-ink' : 'text-ink-muted'"
      >{{ statusText }}</span>
    </div>

    <!-- Export result (dismissible) -->
    <div
      v-if="exportResult"
      class="flex items-start gap-2 px-4 py-1.5 text-xs border-b border-border bg-raised shrink-0"
    >
      <span
        class="whitespace-pre-wrap break-all"
        :class="exportResult.ok ? 'text-success-ink' : 'text-danger-ink'"
      >{{ exportResult.message }}</span>
      <button class="ml-auto text-ink-muted hover:text-ink" @click="exportResult = null">×</button>
    </div>

    <!-- Stage -->
    <DevicePreview v-if="deviceMode && status==='running' && runner && canvasEl" ref="preview"
      :runner="runner" :source="canvasEl" />
    <div v-show="!deviceMode || status!=='running'" class="flex-1 flex flex-col items-center justify-center gap-3 bg-canvas-deep overflow-auto p-4">
      <canvas
        v-show="status === 'running'"
        ref="canvasEl"
          @contextrestored="refreshCanvas = true"
        :width="WIDTH"
        :height="HEIGHT"
        tabindex="0"
        style="touch-action: none"
        @blur="clearKeys"
        class="w-[960px] h-[720px] max-w-full bg-black [image-rendering:pixelated] outline-none focus:ring-2 focus:ring-accent-strong"
      ></canvas>

      <div v-if="status === 'error'" class="max-w-xl text-center">
        <p class="text-sm text-danger-ink whitespace-pre-wrap">{{ errorMessage }}</p>
        <button
          @click="restart"
          class="mt-3 px-3 py-1 text-sm rounded-control bg-accent hover:bg-accent-strong"
        >{{ $t('play.retry') }}</button>
      </div>

      <div v-if="status === 'loading'" class="text-sm text-ink-faint">{{ $t('play.loading') }}</div>

      <p class="text-xs text-ink-faint text-center">{{ $t('play.keyHelp') }}</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount, onUnmounted, nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import { Smartphone } from '@lucide/vue'
import DevicePreview from './DevicePreview.vue'
import { useProjectStore } from '@/stores/project'
import type { StoryActivityConfig } from '@/types/project'
import {
  loadBundle,
  createRunner,
  keyToBit,
  type WasmRunner,
} from '@/composables/useWasmRunner'
import { bindPlayPointer } from '@/composables/playPointer'
import { createPlayAudio, type PlayAudio } from '@/composables/usePlayAudio'

const { t, locale: editorLocale } = useI18n()
const project = useProjectStore()
const playLanguages = computed(() => {
  const story = project.config?.activities.find(activity => activity.type === 'story')
  const configured = (story?.config as StoryActivityConfig | undefined)?.locales
  return configured?.length ? configured : ['en', 'zh']
})
const selectedLanguage = ref(
  playLanguages.value.includes(editorLocale.value) ? editorLocale.value : playLanguages.value[0],
)

/** The runner's fixed framebuffer (WasmRunner.width()/height()). */
const WIDTH = 320
const HEIGHT = 240
/** Game Boy frame rate — the runner advances one frame per tick. */
const STEP_MS = 1000 / 59.7275
/** Save persistence cadence (plus on tab-hide and unmount). */
const SAVE_INTERVAL_MS = 2000

type Status = 'loading' | 'running' | 'error'
const status = ref<Status>('loading')
const errorMessage = ref('')
const canvasEl = ref<HTMLCanvasElement | null>(null)

const statusText = computed(() => {
  if (status.value === 'loading') return t('play.loading')
  if (status.value === 'running') return t('play.running')
  return t('play.error')
})

const deviceMode = ref(false)
const canPreview = ref(false)
const preview = ref<InstanceType<typeof DevicePreview>>()
function toggleDevice() {
  clearKeys()
  deviceMode.value = !deviceMode.value
  refreshCanvas = true
}

let unbindPointer: (() => void) | undefined
let runner: WasmRunner | null = null
let ctx: CanvasRenderingContext2D | null = null
let refreshCanvas = true
let bundleFiles: Record<string, string> | null = null
/** localStorage key for the save — per project root (`dotzuki-play-save:<root>`). */
let saveKey = ''

let rafId = 0
let lastTime = 0
let acc = 0
const pressed = new Map<string, number>()
let saveTimer: number | undefined

// Audio: the graph lives across runner restarts (Restart/Clear save only
// swap the WASM instance); it is created on mount and disposed on unmount.
let audio: PlayAudio | null = null
const muted = ref(false)
/** Whether the current runner pkg has take_audio() (feature-detected per boot). */
let audioSupported = false
let warnedNoAudio = false

function inputMask(): number {
  let mask = 0
  for (const bit of pressed.values()) mask |= bit
  return mask
}

function clearKeys() {
  preview.value?.cancel()
  runner?.cancel_navigation?.()
  pressed.clear()
}

/** Don't steal keys while the user types in an input (e.g. the assistant panel). */
function isTypingTarget(): boolean {
  let el = document.activeElement as HTMLElement | null
  // The device surface isolates the exported host in a shadow root.
  while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement as HTMLElement
  if (!el) return false
  return el.tagName === 'SELECT' || el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable
}

function onKeyDown(e: KeyboardEvent) {
  const bit = keyToBit(e.key, e.code)
  if (!bit || isTypingTarget()) return
  // Mapped keys never reach the page: no Space scroll, no Backspace history
  // navigation, no Enter re-triggering a focused button.
  e.preventDefault()
  pressed.set(e.code || e.key, bit)
}

function onKeyUp(e: KeyboardEvent) {
  const bit = keyToBit(e.key, e.code)
  if (!bit) return
  // Always release the bit (avoids stuck keys); only swallow the event when it
  // isn't aimed at a text field.
  if (!isTypingTarget()) e.preventDefault()
  pressed.delete(e.code || e.key)
}

function frame(now: number) {
  rafId = requestAnimationFrame(frame)
  if (!runner || !ctx) return
  if (!lastTime) lastTime = now
  acc += Math.min(now - lastTime, 250) // cap long tab-switch gaps
  lastTime = now
  if (acc < STEP_MS) return
  const mask = inputMask()
  let bytes: Uint8Array | null = null
  while (acc >= STEP_MS) {
    const bits = mask | (preview.value?.bits() ?? 0)
    if (runner.present && runner.advance) runner.advance(bits)
    else bytes = runner.tick(bits)
    if (audioSupported && audio) {
      const samples = runner.take_audio!()
      if (samples.length > 0) audio.push(samples)
    }
    acc -= STEP_MS
  }
  if (runner.present && runner.advance) {
    runner.present(ctx, refreshCanvas)
    refreshCanvas = false
  } else if (bytes) {
    ctx.putImageData(new ImageData(new Uint8ClampedArray(bytes), WIDTH, HEIGHT), 0, 0)
  }
  preview.value?.frame()
}

function startLoop() {
  cancelAnimationFrame(rafId)
  lastTime = 0
  acc = 0
  rafId = requestAnimationFrame(frame)
}

function stopLoop() {
  cancelAnimationFrame(rafId)
  rafId = 0
}

function persistSave() {
  if (!runner || !saveKey) return
  try {
    const save = runner.export_save()
    if (save) localStorage.setItem(saveKey, save)
  } catch {
    /* save export is best-effort */
  }
}

function onVisibilityChange() {
  if (document.visibilityState === 'hidden') { clearKeys(); persistSave() }
}

function destroyRunner() {
  stopLoop()
  preview.value?.dispose()
  canPreview.value = false
  if (runner) {
    runner.free()
    runner = null
  }
}

/**
 * (Re)boot the playtest. `refreshBundle` re-fetches /api/play/bundle;
 * `keepSave` restores the localStorage save into the fresh runner.
 */
async function boot(refreshBundle: boolean, keepSave: boolean) {
  destroyRunner()
  clearKeys()
  status.value = 'loading'
  errorMessage.value = ''
  try {
    if (refreshBundle || !bundleFiles) {
      const bundle = await loadBundle()
      bundleFiles = bundle.files
      saveKey = `dotzuki-play-save:${bundle.projectRoot}`
    }
    const save = keepSave && saveKey ? localStorage.getItem(saveKey) : null
    runner = await createRunner(bundleFiles!, save, selectedLanguage.value)
    // Older runner pkgs predate take_audio() — skip audio silently (warn once).
    canPreview.value = !!(runner.host_event && runner.touch_layout && runner.responsive_screens)
    if (!canPreview.value) deviceMode.value = false
    audioSupported = typeof runner.take_audio === 'function'
    if (!audioSupported && !warnedNoAudio) {
      warnedNoAudio = true
      console.warn(
        '[play] WasmRunner.take_audio() is missing — the runner pkg predates ' +
          'audio support; sound is disabled. Rebuild with `pnpm build:wasm-runner`.',
      )
    }
    status.value = 'running'
    await nextTick()
    ctx = canvasEl.value?.getContext('2d') ?? null
    refreshCanvas = true
    canvasEl.value?.focus()
    startLoop()
  } catch (e) {
    destroyRunner()
    status.value = 'error'
    errorMessage.value = (e as Error).message
  }
}

/** Toolbar: restart — fresh bundle + fresh runner, save restored. */
function restart() {
  void boot(true, true)
}

/** Toolbar: clear save — drop the localStorage save and boot a clean runner. */
function clearSave() {
  if (saveKey) localStorage.removeItem(saveKey)
  void boot(false, false)
}

/** Reboot in the selected project locale while preserving the current save. */
function changeLanguage() {
  persistSave()
  void boot(false, true)
}

/** Toolbar: mute toggle — silences output while the queue keeps draining. */
function toggleMute() {
  muted.value = !muted.value
  audio?.setMuted(muted.value)
}

// ── Export (dotzuki export via POST /api/export) ──
type ExportTarget = 'web' | 'native' | 'android' | 'harmony' | 'wechat-game' | 'xiaohongshu'
const exporting = ref<ExportTarget | null>(null)
const exportResult = ref<{ ok: boolean; message: string } | null>(null)

/**
 * Toolbar: export — the server shells out to the dotzuki CLI, so the result
 * is the same artifact `dotzuki export --web|--native|--android|--harmony|--wechat-game|--xiaohongshu` would write. On
 * success the message carries the output path (dist/<target> in the project).
 */
async function exportGame(target: ExportTarget) {
  if (exporting.value) return
  exporting.value = target
  exportResult.value = null
  try {
    const res = await fetch('api/export', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ target }),
    })
    const body = await res.json().catch(() => ({}))
    if (!res.ok) throw new Error(body.error ?? `HTTP ${res.status}`)
    exportResult.value = { ok: true, message: t('play.exportDone', { path: body.out }) }
  } catch (e) {
    exportResult.value = { ok: false, message: (e as Error).message }
  } finally {
    exporting.value = null
  }
}

onMounted(() => {
  if (canvasEl.value) {
    unbindPointer = bindPlayPointer(canvasEl.value,
      (x, y) => { runner?.click_to_move?.(x, y) },
      () => { runner?.cancel_navigation?.() })
  }
  void boot(true, true)
  audio = createPlayAudio()
  // Dev-only observability for manual/e2e debugging: live audio stats.
  ;(window as unknown as Record<string, unknown>).__playAudio = audio.stats
  window.addEventListener('keydown', onKeyDown)
  window.addEventListener('keyup', onKeyUp)
  window.addEventListener('blur', clearKeys)
  document.addEventListener('visibilitychange', onVisibilityChange)
  saveTimer = window.setInterval(persistSave, SAVE_INTERVAL_MS)
})

onBeforeUnmount(() => {
  unbindPointer?.()
  persistSave()
})

onUnmounted(() => {
  destroyRunner()
  audio?.dispose()
  audio = null
  delete (window as unknown as Record<string, unknown>).__playAudio
  window.removeEventListener('keydown', onKeyDown)
  window.removeEventListener('keyup', onKeyUp)
  window.removeEventListener('blur', clearKeys)
  document.removeEventListener('visibilitychange', onVisibilityChange)
  if (saveTimer !== undefined) window.clearInterval(saveTimer)
})
</script>
