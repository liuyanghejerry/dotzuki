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
        @click="exportGame('ios')"
        :disabled="exporting !== null"
        data-testid="export-ios"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'ios' ? $t('play.exporting') : $t('play.exportIos') }}</button>
      <button
        @click="exportGame('harmony')"
        :disabled="exporting !== null"
        class="px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay disabled:opacity-50"
      >{{ exporting === 'harmony' ? $t('play.exporting') : $t('play.exportHarmony') }}</button>
      <button
        @click="toggleDebugDrawer"
        data-testid="play-debug-toggle"
        class="px-2 py-1 text-xs rounded-control"
        :class="debugOpen ? 'bg-accent text-white' : 'bg-raised hover:bg-overlay'"
      >🛠 {{ $t('play.debug') }}</button>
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

    <!-- Stage + Collapsible Playtest Debug & Inspector Drawer -->
    <div class="flex-1 flex min-h-0 overflow-hidden">
      <DevicePreview v-if="deviceMode && status==='running' && runner && canvasEl" ref="preview"
        :runner="runner" :source="canvasEl" class="flex-1 min-w-0" />
      <div v-show="!deviceMode || status!=='running'" class="flex-1 min-w-0 flex flex-col items-center justify-center gap-3 bg-canvas-deep overflow-auto p-4">
        <canvas
          v-show="status === 'running'"
          ref="canvasEl"
          @contextrestored="refreshCanvas = true"
          :width="canvasWidth"
          :height="canvasHeight"
          tabindex="0"
          :style="{ touchAction: 'none', aspectRatio: `${canvasWidth} / ${canvasHeight}` }"
          @blur="clearKeys"
          class="w-[960px] max-w-full max-h-full bg-black [image-rendering:pixelated] outline-none focus:ring-2 focus:ring-accent-strong"
        ></canvas>

        <div v-if="status === 'error'" class="max-w-xl text-center">
          <p class="text-sm text-danger-ink whitespace-pre-wrap">{{ errorMessage }}</p>
          <div class="mt-3 flex items-center justify-center gap-2">
            <button
              @click="restart"
              class="px-3 py-1 text-sm rounded-control bg-accent text-white hover:bg-accent-strong"
            >{{ $t('play.retry') }}</button>
            <button
              v-if="saveSuspended"
              @click="clearSave"
              class="px-3 py-1 text-sm rounded-control bg-raised hover:bg-overlay text-ink-secondary"
            >{{ $t('play.clearSave') }}</button>
          </div>
        </div>

        <div v-if="status === 'loading'" class="text-sm text-ink-faint">{{ $t('play.loading') }}</div>

        <p class="text-xs text-ink-faint text-center">{{ $t('play.keyHelp') }}</p>
      </div>

      <!-- Collapsible Playtest Debug & Inspector Drawer -->
      <aside
        v-if="debugOpen"
        ref="debugDrawerEl"
        data-testid="play-debug-drawer"
        class="w-80 shrink-0 border-l border-border bg-surface flex flex-col overflow-hidden"
      >
        <div class="px-3 py-2 border-b border-border flex items-center justify-between gap-2 shrink-0">
          <span class="text-xs font-semibold text-ink-body truncate">🛠 {{ $t('play.debugTitle') }}</span>
          <div class="flex items-center gap-1">
            <button
              @click="refreshDebugSave"
              class="px-1.5 py-0.5 text-micro rounded-control bg-raised hover:bg-overlay text-ink-secondary"
              title="Refresh"
            >↻</button>
            <button
              @click="debugOpen = false"
              class="px-1 text-xs text-ink-faint hover:text-ink-body"
            >✕</button>
          </div>
        </div>

        <div class="px-3 py-2 border-b border-border flex items-center gap-2 bg-surface-deep shrink-0">
          <button
            @click="applyDebugSaveLive"
            :disabled="!debugSave || debugLocked"
            class="flex-1 px-2 py-1 text-xs rounded-control bg-accent text-white hover:bg-accent-strong disabled:opacity-40"
          >{{ $t('play.applyLive') }}</button>
          <button
            @click="hotReloadWithDebugSave"
            :disabled="debugLocked"
            class="flex-1 px-2 py-1 text-xs rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-40"
          >⚡ {{ $t('play.hotReload') }}</button>
        </div>

        <div
          v-if="status !== 'running' || saveSuspended"
          class="mx-3 mt-2 px-2.5 py-1.5 rounded-control border border-warning-deep/40 bg-warning-surface text-warning-ink-strong text-tiny leading-snug shrink-0"
        >
          Resolve the boot error or wait for the runtime to finish loading before editing saved playtest progress.
        </div>
        <div
          v-else-if="debugTransient"
          class="mx-3 mt-2 px-2.5 py-1.5 rounded-control border border-warning-deep/40 bg-warning-surface text-warning-ink-strong text-tiny leading-snug shrink-0"
        >
          Finish current dialogue, step, battle, or title screen to edit live state safely.
        </div>

        <div v-if="!debugSave" class="p-4 text-xs text-ink-faint leading-relaxed">
          {{ $t('play.noSaveYet') }}
        </div>

        <div v-else class="flex-1 overflow-y-auto p-3 text-xs">
          <fieldset :disabled="debugLocked" class="space-y-4 disabled:opacity-50">
          <!-- 1. Map & Position Warp -->
          <section class="space-y-1.5">
            <h3 class="text-micro font-semibold uppercase tracking-wider text-ink-muted">{{ $t('play.warpSection') }}</h3>
            <div class="space-y-1.5 rounded-control border border-border bg-canvas p-2">
              <label class="block text-micro text-ink-faint">
                {{ $t('play.warpMap') }}
                <select
                  v-model="warpTarget.map"
                  class="w-full mt-0.5 px-1.5 py-1 bg-inset border border-border rounded-control text-xs text-ink font-mono"
                >
                  <option v-if="warpTarget.map && !availableMaps.includes(warpTarget.map)" :value="warpTarget.map">
                    {{ warpTarget.map }}
                  </option>
                  <option v-for="m in availableMaps" :key="m" :value="m">{{ m }}</option>
                </select>
              </label>
              <div class="grid grid-cols-3 gap-1.5">
                <label class="text-micro text-ink-faint">x
                  <input type="number" v-model.number="warpTarget.x" class="w-full mt-0.5 px-1.5 py-0.5 bg-inset border border-border rounded-control text-xs text-ink font-mono" />
                </label>
                <label class="text-micro text-ink-faint">y
                  <input type="number" v-model.number="warpTarget.y" class="w-full mt-0.5 px-1.5 py-0.5 bg-inset border border-border rounded-control text-xs text-ink font-mono" />
                </label>
                <label class="text-micro text-ink-faint">dir
                  <select v-model="warpTarget.facing" class="w-full mt-0.5 px-1 py-0.5 bg-inset border border-border rounded-control text-xs text-ink">
                    <option value="down">down</option>
                    <option value="up">up</option>
                    <option value="left">left</option>
                    <option value="right">right</option>
                  </select>
                </label>
              </div>
              <button
                @click="warpAndReload"
                class="w-full px-2 py-1 text-xs rounded-control bg-accent text-white hover:bg-accent-strong"
              >↦ {{ $t('play.warpReload') }}</button>
            </div>
          </section>

          <!-- 2. Story Flags -->
          <section class="space-y-1.5">
            <h3 class="text-micro font-semibold uppercase tracking-wider text-ink-muted">{{ $t('play.flagsSection') }}</h3>
            <div class="rounded-control border border-border bg-canvas p-2 space-y-1.5">
              <form @submit.prevent="addDebugFlag" class="flex items-center gap-1">
                <input
                  v-model="newFlagKey"
                  :placeholder="$t('play.addFlagPlaceholder')"
                  class="flex-1 min-w-0 px-1.5 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono placeholder-ink-faint"
                />
                <button type="submit" :disabled="!newFlagKey.trim()" class="px-2 py-0.5 text-tiny rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-40">
                  {{ $t('play.addFlag') }}
                </button>
              </form>
              <div v-if="!Object.keys(debugSave.flags).length" class="text-micro text-ink-faint">{{ $t('common.none') }}</div>
              <div
                v-for="fk in Object.keys(debugSave.flags).sort()"
                :key="fk"
                class="flex items-center justify-between gap-2 py-0.5"
              >
                <label class="flex items-center gap-1.5 min-w-0 flex-1 cursor-pointer">
                  <input type="checkbox" :checked="debugSave.flags[fk]" @change="toggleDebugFlag(fk, ($event.target as HTMLInputElement).checked)" />
                  <span class="font-mono text-tiny text-ink-body truncate">{{ fk }}</span>
                </label>
                <button @click="deleteDebugFlag(fk)" class="text-ink-disabled hover:text-danger-ink">×</button>
              </div>
            </div>
          </section>

          <!-- 3. Variables -->
          <section class="space-y-1.5">
            <h3 class="text-micro font-semibold uppercase tracking-wider text-ink-muted">{{ $t('play.varsSection') }}</h3>
            <div class="rounded-control border border-border bg-canvas p-2 space-y-1.5">
              <form @submit.prevent="setDebugVar" class="flex items-center gap-1">
                <input
                  v-model="newVarKey"
                  :placeholder="$t('play.addVarKey')"
                  class="w-24 px-1.5 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono placeholder-ink-faint"
                />
                <input
                  v-model="newVarVal"
                  :placeholder="$t('play.addVarVal')"
                  class="flex-1 min-w-0 px-1.5 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono placeholder-ink-faint"
                />
                <button type="submit" :disabled="!newVarKey.trim()" class="px-2 py-0.5 text-tiny rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-40">
                  {{ $t('play.addVar') }}
                </button>
              </form>
              <div v-if="!Object.keys(debugSave.vars).length" class="text-micro text-ink-faint">{{ $t('common.none') }}</div>
              <div
                v-for="vk in Object.keys(debugSave.vars).sort()"
                :key="vk"
                class="flex items-center gap-1.5"
              >
                <span class="font-mono text-tiny text-ink-muted truncate w-24">{{ vk }}</span>
                <input
                  :value="String(debugSave.vars[vk])"
                  @input="onDraftVarInput(vk, ($event.target as HTMLInputElement).value)"
                  @change="updateVarValue(vk, ($event.target as HTMLInputElement).value)"
                  class="flex-1 min-w-0 px-1.5 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono"
                />
                <button @click="deleteDebugVar(vk)" class="text-ink-disabled hover:text-danger-ink">×</button>
              </div>
            </div>
          </section>

          <!-- 4. Money & Inventory -->
          <section class="space-y-1.5">
            <h3 class="text-micro font-semibold uppercase tracking-wider text-ink-muted">{{ $t('play.economySection') }}</h3>
            <div class="rounded-control border border-border bg-canvas p-2 space-y-2">
              <label class="flex items-center justify-between gap-2 text-tiny text-ink-muted">
                <span>{{ $t('play.money') }}</span>
                <input
                  type="number"
                  min="0"
                  v-model.number="debugSave.money"
                  @change="updateDebugMoney(debugSave.money)"
                  class="w-24 px-1.5 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink text-right font-mono"
                />
              </label>
              <form @submit.prevent="addDebugItem" class="flex items-center gap-1">
                <input
                  v-model="newItemId"
                  :placeholder="$t('play.addItemId')"
                  class="flex-1 min-w-0 px-1.5 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono placeholder-ink-faint"
                />
                <input
                  type="number"
                  min="1"
                  v-model.number="newItemQty"
                  :placeholder="$t('play.addItemQty')"
                  class="w-12 px-1 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink text-right font-mono"
                />
                <button type="submit" :disabled="!newItemId.trim()" class="px-2 py-0.5 text-tiny rounded-control bg-raised hover:bg-overlay text-ink-secondary disabled:opacity-40">
                  {{ $t('play.addItem') }}
                </button>
              </form>
              <div
                v-for="(item, ii) in debugSave.inventory"
                :key="item.id + '-' + ii"
                class="flex items-center justify-between gap-1.5 text-tiny"
              >
                <span class="font-mono text-ink-body truncate flex-1">{{ item.id }}</span>
                <input
                  type="number"
                  min="1"
                  v-model.number="item.count"
                  @change="updateDebugItemCount(item.id, item.count)"
                  class="w-14 px-1 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink text-right font-mono"
                />
                <button @click="removeDebugItem(item.id)" class="text-ink-disabled hover:text-danger-ink">×</button>
              </div>
            </div>
          </section>

          <!-- 5. Party Inspector -->
          <section class="space-y-1.5">
            <div class="flex items-center justify-between">
              <h3 class="text-micro font-semibold uppercase tracking-wider text-ink-muted">{{ $t('play.partySection') }}</h3>
              <button
                v-if="debugSave.party.length"
                @click="fullHealDebugParty"
                class="px-2 py-0.5 text-micro rounded-control bg-success-hover text-white hover:bg-success"
              >💚 {{ $t('play.healAll') }}</button>
            </div>
            <div class="space-y-1.5">
              <div v-if="!debugSave.party.length" class="text-micro text-ink-faint rounded-control border border-border bg-canvas p-2">
                {{ $t('common.none') }}
              </div>
              <div
                v-for="(m, mi) in debugSave.party"
                :key="m.id + '-' + mi"
                class="rounded-control border border-border bg-canvas p-2 space-y-1.5"
              >
                <div class="flex items-center justify-between">
                  <span class="font-mono font-semibold text-tiny text-ink">{{ m.id }}</span>
                  <button
                    v-if="m.status"
                    @click="clearDebugMemberStatus(m.id)"
                    class="px-1.5 py-0.5 text-micro rounded-pill bg-warning-surface text-warning-ink-strong"
                  >{{ m.status }} ×</button>
                </div>
                <div class="grid grid-cols-3 gap-1.5">
                  <label class="text-micro text-ink-faint">Lv
                    <input type="number" min="1" max="100" v-model.number="m.level" @change="m.levelExplicit = true; updateDebugMemberStat(m, 'level')" class="w-full mt-0.5 px-1 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono" />
                  </label>
                  <label class="text-micro text-ink-faint">HP
                    <input type="number" min="0" v-model.number="m.hp" @change="updateDebugMemberStat(m, 'hp')" class="w-full mt-0.5 px-1 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono" />
                  </label>
                  <label class="text-micro text-ink-faint">MP
                    <input type="number" min="0" v-model.number="m.mp" @change="updateDebugMemberStat(m, 'mp')" class="w-full mt-0.5 px-1 py-0.5 bg-inset border border-border rounded-control text-tiny text-ink font-mono" />
                  </label>
                </div>
              </div>
            </div>
          </section>
          </fieldset>
        </div>
      </aside>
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

/** The runner's logical framebuffer dimensions (`WasmRunner.width()/height()`). */
const canvasWidth = ref(320)
const canvasHeight = ref(240)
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
    ctx.putImageData(
      new ImageData(new Uint8ClampedArray(bytes), canvasWidth.value, canvasHeight.value),
      0,
      0,
    )
  }
  preview.value?.frame()
  if (runner && (!hasLiveSession || pendingLanguageChange)) {
    try {
      const snap = !saveSuspended.value ? (runner.export_save() ?? null) : null
      if (snap) {
        hasLiveSession = true
        if (pendingLanguageChange) {
          pendingLanguageChange = false
          if (saveKey) localStorage.setItem(saveKey, snap)
          void boot(false, true, true)
          return
        }
      }
    } catch {
      /* wait for next stable frame */
    }
  }
  if (debugOpen.value) {
    debugPollCounter = (debugPollCounter + 1) % 20
    if (debugPollCounter === 0) syncLiveDebugView()
  }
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
  if (!runner || !saveKey || saveSuspended.value) return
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
 * `keepSave` restores the localStorage save into the fresh runner;
 * `resumeImmediately` imports `save` straight into the live world after boot
 * (for mid-playtest hot-reload / locale switch rather than staging behind Title Screen).
 */
async function boot(refreshBundle: boolean, keepSave: boolean, resumeImmediately = false) {
  destroyRunner()
  clearKeys()
  pendingLanguageChange = false
  hasLiveSession = false
  status.value = 'loading'
  errorMessage.value = ''
  if (!keepSave) {
    saveSuspended.value = false
  }
  try {
    if (refreshBundle || !bundleFiles) {
      const bundle = await loadBundle()
      bundleFiles = bundle.files
      saveKey = `dotzuki-play-save:${bundle.projectRoot}`
    }
    const save = keepSave && saveKey ? localStorage.getItem(saveKey) : null
    if (save) {
      const precheck = canRestoreSaveAgainstBundle(save, bundleFiles)
      if (!precheck.ok) {
        saveSuspended.value = true
        throw new Error(
          `${precheck.reason}\nSaved playtest progress has been preserved — restore the missing map and click Retry, or click Clear Save to start over.`,
        )
      }
    }
    runner = await createRunner(bundleFiles!, save, selectedLanguage.value)
    const restoreCheck = verifyRunnerSaveRestoration(runner, save, bundleFiles, resumeImmediately)
    if (!restoreCheck.ok) {
      saveSuspended.value = true
      throw new Error(
        `${restoreCheck.reason}\nSaved playtest progress has been preserved — resolve the project change and click Retry, or click Clear Save to start over.`,
      )
    }
    saveSuspended.value = false
    canvasWidth.value = runner.width?.() || 320
    canvasHeight.value = runner.height?.() || 240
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
    hasLiveSession =
      resumeImmediately ||
      !bundleHasTitleScreen(bundleFiles) ||
      Boolean(runner.export_save?.())
    await nextTick()
    ctx = canvasEl.value?.getContext('2d') ?? null
    refreshCanvas = true
    canvasEl.value?.focus()
    if (debugOpen.value) refreshDebugSave()
    startLoop()
  } catch (e) {
    if (keepSave && saveKey && localStorage.getItem(saveKey)) {
      saveSuspended.value = true
    }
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
  saveSuspended.value = false
  if (saveKey) localStorage.removeItem(saveKey)
  void boot(false, false)
}

/** Switch to the selected project locale without losing mid-step or mid-scene progress. */
function changeLanguage() {
  let exportedSave: string | null = null
  if (runner && !saveSuspended.value) {
    try {
      exportedSave = runner.export_save() ?? null
      if (exportedSave) hasLiveSession = true
    } catch {
      /* best effort */
    }
  }
  const activeSession =
    hasLiveSession ||
    (runner !== null && (
      !bundleHasTitleScreen(bundleFiles) ||
      Boolean((runner as any).story_prompt?.()) ||
      Boolean((runner as any).battle_prompt?.())
    ))
  const action = resolveLanguageChangeAction({
    hasRunner: runner !== null,
    supportsInPlaceSetLang: Boolean(runner && typeof runner.set_lang === 'function'),
    exportedSave,
    saveSuspended: saveSuspended.value,
    hasLiveSession: activeSession,
  })
  if (action.kind === 'in-place') {
    pendingLanguageChange = false
    if (runner?.set_lang) {
      runner.set_lang(selectedLanguage.value)
      refreshCanvas = true
      persistSave()
      if (debugOpen.value) refreshDebugSave()
    }
    return
  }
  if (action.kind === 'defer') {
    pendingLanguageChange = true
    return
  }
  pendingLanguageChange = false
  if (action.save && saveKey) {
    localStorage.setItem(saveKey, action.save)
  }
  void boot(false, true, action.resumeImmediately)
}

/** Toolbar: mute toggle — silences output while the queue keeps draining. */
function toggleMute() {
  muted.value = !muted.value
  audio?.setMuted(muted.value)
}

// ── Export (dotzuki export via POST /api/export) ──
type ExportTarget = 'web' | 'native' | 'android' | 'ios' | 'harmony' | 'wechat-game' | 'xiaohongshu'
const exporting = ref<ExportTarget | null>(null)
const exportResult = ref<{ ok: boolean; message: string } | null>(null)

// ── Playtest Debug & Inspector Drawer state ──
import {
  normalizeDebugSave as parseDebugSave,
  serializeDebugSave,
  cloneDebugSave,
  hasDebugSaveEdits,
  mergeDebugSaveEdits,
  applyPartyMemberFieldEdit,
  bundleHasTitleScreen,
  canMutateLiveDebugState,
  canRestoreSaveAgainstBundle,
  resolveLanguageChangeAction,
  verifyRunnerSaveRestoration,
  computeBundlePartyMaxima,
  discoverBundleMaps,
  extractBundleStartingInventory,
  type DebugPartyMember,
  type DebugSaveState,
  type PartyStatField,
} from './debugSave'

const saveSuspended = ref(false)
let hasLiveSession = false
let pendingLanguageChange = false
const debugOpen = ref(false)
const debugDrawerEl = ref<HTMLElement | null>(null)
const debugTransient = ref(false)
const debugLocked = computed(() =>
  !canMutateLiveDebugState({
    status: status.value,
    saveSuspended: saveSuspended.value,
    hasRunner: status.value === 'running' && runner !== null,
    debugTransient: debugTransient.value,
  }),
)
const debugSave = ref<DebugSaveState | null>(null)
const debugBaseline = ref<DebugSaveState | null>(null)
const availableMaps = ref<string[]>([])
const warpTarget = ref({ map: 'StartTown', x: 0, y: 0, facing: 'down' })
let lastSyncedPositionKey = ''
let debugPollCounter = 0

const newFlagKey = ref('')
const newVarKey = ref('')
const newVarVal = ref('')
const newItemId = ref('')
const newItemQty = ref(1)

function normalizeDebugSave(raw: any): DebugSaveState {
  const starting = extractBundleStartingInventory(bundleFiles)
  return parseDebugSave(raw, availableMaps.value, starting)
}

function syncWarpTargetFrom(state: DebugSaveState, force = false) {
  const posKey = `${state.map}:${state.player.x},${state.player.y},${state.player.facing}`
  if (force || posKey !== lastSyncedPositionKey) {
    lastSyncedPositionKey = posKey
    warpTarget.value = {
      map: state.map,
      x: state.player.x,
      y: state.player.y,
      facing: state.player.facing,
    }
  }
}

/** Export a fresh stable save directly from the running WasmRunner (never stale localStorage!). */
function exportLiveDebugSave(): DebugSaveState | null {
  availableMaps.value = discoverBundleMaps(bundleFiles)
  if (!runner) return null
  try {
    const rawJson = runner.export_save()
    if (!rawJson) {
      debugTransient.value = true
      return null
    }
    debugTransient.value = false
    return normalizeDebugSave(JSON.parse(rawJson))
  } catch {
    debugTransient.value = true
    return null
  }
}

function isFocusedInsideDrawer(): boolean {
  if (typeof document === 'undefined' || !debugDrawerEl.value) return false
  const active = document.activeElement
  return !!active && debugDrawerEl.value.contains(active) && (
    active.tagName === 'INPUT' || active.tagName === 'SELECT' || active.tagName === 'TEXTAREA'
  )
}

function setDebugSnapshot(state: DebugSaveState, forceSyncWarp = false) {
  debugSave.value = state
  debugBaseline.value = cloneDebugSave(state)
  syncWarpTargetFrom(state, forceSyncWarp)
}

function syncLiveDebugView() {
  if (!runner) return
  if (
    isFocusedInsideDrawer() ||
    (debugSave.value && debugBaseline.value && hasDebugSaveEdits(debugSave.value, debugBaseline.value))
  ) {
    // Still keep `debugTransient` up to date without clobbering unapplied drawer edits!
    try {
      debugTransient.value = !runner.export_save()
    } catch {
      debugTransient.value = true
    }
    return
  }
  const live = exportLiveDebugSave()
  if (live) {
    setDebugSnapshot(live, false)
  }
}

function refreshDebugSave() {
  availableMaps.value = discoverBundleMaps(bundleFiles)
  if (runner) {
    const live = exportLiveDebugSave()
    if (live) {
      setDebugSnapshot(live, true)
    } else if (!debugSave.value && bundleFiles) {
      setDebugSnapshot(normalizeDebugSave({}), true)
    }
    return
  }
  debugTransient.value = false
  const stored = saveKey ? localStorage.getItem(saveKey) : null
  if (!stored) {
    if (bundleFiles) {
      setDebugSnapshot(normalizeDebugSave({}), true)
    }
    return
  }
  try {
    setDebugSnapshot(normalizeDebugSave(JSON.parse(stored)), true)
  } catch {
    /* ignore malformed save */
  }
}

function toggleDebugDrawer() {
  debugOpen.value = !debugOpen.value
  if (debugOpen.value) refreshDebugSave()
}

/**
 * Apply a focused delta against a FRESH `runner.export_save()` snapshot so
 * player movement, play time, and world state earned while the drawer was open
 * are never rolled back to an older snapshot, and transient states (dialogue,
 * battle, title screen, warp) never import stale data.
 */
function mutateLiveDebugSave(mutator: (live: DebugSaveState) => void): boolean {
  if (
    !canMutateLiveDebugState({
      status: status.value,
      saveSuspended: saveSuspended.value,
      hasRunner: runner !== null && typeof runner.import_save === 'function',
      debugTransient: false,
    }) ||
    !runner ||
    typeof runner.import_save !== 'function'
  ) {
    return false
  }
  const base = exportLiveDebugSave()
  if (!base) return false
  mutator(base)
  const serialized = serializeDebugSave(base)
  try {
    if (!runner.import_save(serialized)) return false
  } catch {
    return false
  }
  if (saveKey) localStorage.setItem(saveKey, serialized)
  setDebugSnapshot(base, false)
  return true
}

function applyDebugSaveLive(): boolean {
  const ui = debugSave.value
  if (!ui) return false
  const baseline = debugBaseline.value
  return mutateLiveDebugSave((live) => {
    mergeDebugSaveEdits(live, ui, baseline)
  })
}

function warpAndReload() {
  const target = warpTarget.value
  const ok = mutateLiveDebugSave((live) => {
    live.hasMap = true
    live.map = target.map
    live.player = {
      x: Math.floor(Number(target.x) || 0),
      y: Math.floor(Number(target.y) || 0),
      facing: target.facing || 'down',
    }
  })
  if (!ok) return
  if (runner) {
    clearKeys()
    refreshCanvas = true
    if (debugSave.value) syncWarpTargetFrom(debugSave.value, true)
    canvasEl.value?.focus()
  } else {
    void boot(false, true, true)
  }
}

function hotReloadWithDebugSave() {
  if (!runner) return
  if (debugSave.value) {
    if (!applyDebugSaveLive()) return
  } else {
    const fresh = exportLiveDebugSave()
    if (!fresh) return
    if (saveKey) localStorage.setItem(saveKey, serializeDebugSave(fresh))
  }
  void boot(true, true, true)
}

function toggleDebugFlag(key: string, val: boolean) {
  mutateLiveDebugSave((live) => {
    live.flags[key] = val
  })
}

function deleteDebugFlag(key: string) {
  mutateLiveDebugSave((live) => {
    delete live.flags[key]
  })
}

function addDebugFlag() {
  const key = newFlagKey.value.trim()
  if (!key) return
  if (mutateLiveDebugSave((live) => { live.flags[key] = true })) {
    newFlagKey.value = ''
  }
}

function setDebugVar() {
  const key = newVarKey.value.trim()
  if (!key) return
  const raw = newVarVal.value.trim()
  const num = Number(raw)
  const parsedVal = raw !== '' && Number.isFinite(num) ? num : raw
  if (mutateLiveDebugSave((live) => { live.vars[key] = parsedVal })) {
    newVarKey.value = ''
    newVarVal.value = ''
  }
}

function parseVarInput(val: string): string | number {
  const trimmed = val.trim()
  const num = Number(trimmed)
  return trimmed !== '' && Number.isFinite(num) ? num : val
}

function onDraftVarInput(key: string, val: string) {
  if (!debugSave.value) return
  debugSave.value.vars[key] = parseVarInput(val)
}

function updateVarValue(key: string, val: string) {
  const parsedVal = parseVarInput(val)
  mutateLiveDebugSave((live) => {
    live.vars[key] = parsedVal
  })
}

function deleteDebugVar(key: string) {
  mutateLiveDebugSave((live) => {
    delete live.vars[key]
  })
}

function updateDebugMoney(amount: number) {
  const clean = Math.max(0, Math.floor(Number(amount) || 0))
  mutateLiveDebugSave((live) => {
    live.money = clean
  })
}

function addDebugItem() {
  const id = newItemId.value.trim()
  if (!id) return
  const qty = Math.max(1, Math.floor(Number(newItemQty.value) || 1))
  const ok = mutateLiveDebugSave((live) => {
    live.hasInventory = true
    const existing = live.inventory.find(i => i.id === id)
    if (existing) existing.count += qty
    else live.inventory.push({ id, count: qty })
  })
  if (ok) {
    newItemId.value = ''
    newItemQty.value = 1
  }
}

function updateDebugItemCount(id: string, count: number) {
  const qty = Math.max(1, Math.floor(Number(count) || 1))
  mutateLiveDebugSave((live) => {
    live.hasInventory = true
    const hit = live.inventory.find(i => i.id === id)
    if (hit) hit.count = qty
  })
}

function removeDebugItem(id: string) {
  mutateLiveDebugSave((live) => {
    live.hasInventory = true
    live.inventory = live.inventory.filter(i => i.id !== id)
  })
}

function clearDebugMemberStatus(memberId: string) {
  mutateLiveDebugSave((live) => {
    live.hasParty = true
    const hit = live.party.find(m => m.id === memberId)
    if (hit) hit.status = null
  })
}

function updateDebugMemberStat(edited: DebugPartyMember, field: PartyStatField) {
  const rawValue = field === 'level' ? edited.level : field === 'hp' ? edited.hp : edited.mp
  mutateLiveDebugSave((live) => {
    applyPartyMemberFieldEdit(live, edited.id, field, rawValue)
  })
}

function fullHealDebugParty() {
  const anyRunner = runner as any
  if (anyRunner && typeof anyRunner.heal_party === 'function') {
    if (!exportLiveDebugSave()) return
    anyRunner.heal_party()
    persistSave()
    refreshDebugSave()
    return
  }
  mutateLiveDebugSave((live) => {
    live.hasParty = true
    const maxima = computeBundlePartyMaxima(bundleFiles, live.party)
    for (const m of live.party) {
      const cap = maxima.get(m.id)
      if (cap) {
        m.hp = cap.maxHp
        m.mp = cap.maxMp
      }
      m.status = null
    }
  })
}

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
