<template>
  <div class="device-workspace flex flex-1 min-h-0 min-w-0 bg-canvas-deep" data-testid="device-preview">
    <div ref="stage" class="device-stage flex-1 min-w-0 min-h-0 relative overflow-hidden">
      <div class="absolute inset-0 grid place-items-center">
        <div :style="{ width: m.width*zoom+'px', height: m.height*zoom+'px' }">
          <div class="device-shell relative isolate rounded-xl bg-ink shadow-lg overflow-hidden"
               :style="{ width: m.width+'px',height: m.height+'px', transform:'scale('+zoom+')',transformOrigin:'top left' }">
            <div ref="surface" class="absolute inset-0" :inert="!!screen" data-testid="device-surface"></div>
            <div class="absolute inset-0 pointer-events-none z-10" v-if="showSafe">
              <div v-for="(r,i) in m.reserved" :key="i" :style="box(r)" class="absolute bg-ai/30"></div>
              <div v-for="(r,i) in bands" :key="'gap'+i" :style="box(r)"
                   class="absolute bg-accent/35 blocked" data-testid="blocked-band"></div>
            </div>
            <div v-for="(r,i) in m.hinges" :key="i" :style="box(r)"
                 class="absolute z-20 bg-ink" data-testid="hinge"></div>
            <div class="absolute rounded-full bg-ink ring-1 ring-border-strongest z-20" :style="box(m.camera)"></div>
            <div v-if="showHits" class="absolute inset-0 pointer-events-none z-20">
              <div v-for="(hit,i) in hits" :key="i" :style="box(hit.bounds)" data-testid="device-hit"
                   class="absolute border-2 rounded-control"
                   :class="affected.has(hit.id) ? 'border-danger bg-danger/20' : 'border-success bg-success/10'"></div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <aside class="device-inspector bg-surface border-l border-border p-4 text-xs overflow-auto shrink-0">
      <div class="flex items-center justify-between mb-3">
        <h3 class="font-semibold text-sm text-ink">{{ t('device.title') }}</h3>
        <span class="text-ink-muted tabular-nums">{{ Math.round(zoom*100) }}%</span>
      </div>
      <label class="block text-ink-muted">{{ t('device.profile') }}
        <select v-model="profile" data-testid="device-profile" class="field">
          <option v-for="name in profileNames" :key="name" :value="name">{{ t('device.'+name) }}</option>
        </select>
      </label>
      <div class="flex justify-between items-center my-3">
        <span class="text-ink-secondary tabular-nums">{{ m.width }} × {{ m.height }}</span>
        <button class="flex items-center gap-1.5 rounded-control bg-raised px-2 py-1.5 hover:bg-overlay"
                @click="rotated=!rotated" data-testid="device-rotate"><RotateCw :size="14" />{{ t('device.rotate') }}</button>
      </div>
      <div v-if="poses.length>1" class="grid grid-cols-2 gap-1 mb-3">
        <button v-for="value in poses" :key="value" class="rounded-control px-2 py-1.5"
                :aria-pressed="pose===value" :data-testid="'pose-'+value" @click="pose=value"
                :class="pose===value?'bg-accent-selected text-accent-ink-strong font-semibold':'bg-inset hover:bg-raised'">
          {{ t('device.'+value) }}
        </button>
      </div>
      <label v-if="pose==='tabletop'||pose==='book'" class="block">
        {{ t('device.hinge') }} <span class="float-right">{{ position }}%</span>
        <input class="w-full accent-accent" type="range" min="35" max="65" v-model.number="position" />
      </label>
      <label class="block">{{ t('device.inset') }} <span class="float-right">+{{ inset }}</span>
        <input class="w-full accent-accent" type="range" min="0" max="42" v-model.number="inset" />
      </label>
      <label class="block">{{ t('device.scale') }} <span class="float-right">{{ scale }}%</span>
        <input class="w-full accent-accent" type="range" min="75" max="175" step="5" v-model.number="scale" />
      </label>
      <label class="flex items-center justify-between mb-3">{{ t('device.density') }}
        <select v-model.number="density" class="rounded-control border border-border-strong bg-inset px-2 py-1">
          <option v-for="n in [1,2,3]" :key="n" :value="n">{{n}}×</option>
        </select>
      </label>
      <label v-if="screens.length" class="block text-ink-muted mb-3">
        {{ t('device.layout') }}
        <select v-model="screen" class="field" data-testid="device-screen">
          <option value="">{{ t('device.live') }}</option>
          <option v-for="name in screens" :key="name" :value="name">{{ name }}</option>
        </select>
        <span v-if="screen" class="block text-xs mt-1">{{ t('device.readOnly') }}</span>
      </label>
      <div class="border-t border-border pt-3 space-y-2">
        <label class="flex items-center gap-2"><input type="checkbox" class="accent-accent" v-model="showSafe">{{ t('device.safe') }}</label>
        <div v-if="showSafe" class="flex gap-3 text-ink-muted">
          <span class="flex items-center gap-1"><i class="size-2 rounded-sm bg-ai"></i>{{ t('device.reserved') }}</span>
          <span class="flex items-center gap-1"><i class="size-2 rounded-sm bg-accent"></i>{{ t('device.excluded') }}</span>
        </div>
        <label class="flex items-center gap-2"><input type="checkbox" class="accent-accent" v-model="showHits" data-testid="device-show-hits">{{ t('device.hits') }} · {{ hits.length }}</label>
      </div>
      <div class="mt-4 pt-3 border-t border-border" data-testid="device-issues" aria-live="polite">
        <h4 class="font-semibold mb-2">{{ t('device.check') }}</h4>
        <div v-if="!issues.length" class="flex gap-1 items-center text-success-ink"><CircleCheck :size="15" />{{ t('device.passed') }}</div>
        <p v-for="(issue,i) in issues" :key="i" class="mb-1 text-danger-ink break-words">
          {{ t('device.'+issue.kind) }} · {{ issue.id }} {{ issue.other ? ' / '+issue.other : '' }}
        </p>
      </div>
      <p class="text-ink-muted mt-3 leading-relaxed">{{ t('device.note') }}</p>
    </aside>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CircleCheck, RotateCw } from '@lucide/vue'
import type { WasmRunner } from '@/composables/useWasmRunner'
import { installWindowHost, type WindowHost } from '../../../../../crates/dotzuki-cli/templates/web-host.js'
import { installPanel, type Panel } from '../../../../../crates/dotzuki-cli/templates/web-panel.js'
import panelCss from '../../../../../crates/dotzuki-cli/templates/web-panel.css?raw'
import { blockedBands, devices, diagnose, metrics, profileNames, type Finding, type Hit, type Pose,
         type Profile, type Rect, type RegionLayout, type Snapshot } from './devicePreview'

const props = defineProps<{ runner: WasmRunner, source: HTMLCanvasElement }>()
const { t,locale } = useI18n()
const profile = ref<Profile>('phone')
const pose = ref<Pose>('flat')
const poses = computed<Pose[]>(() => devices[profile.value].poses)
const rotated = ref(false)
const scale = ref(100)
const density = ref(2)
const inset = ref(0)
const position = ref(50)
const showHits = ref(false)
const showSafe = ref(true)
const stage = ref<HTMLElement>()
const surface = ref<HTMLElement>()
const zoom = ref(1)
const screen = ref('')
const screens = JSON.parse(props.runner.responsive_screens?.() ?? '[]') as string[]
const m = computed(() => metrics(profile.value,rotated.value,pose.value,position.value/100,
  scale.value/100,inset.value,density.value))
const layout = shallowRef<RegionLayout>()
const bands = computed(() => layout.value ? blockedBands(layout.value) : [])
const hits = shallowRef<Hit[]>([])
const issues = shallowRef<Finding[]>([])
const affected = computed(() => new Set(issues.value.flatMap(f => [f.id,f.other])))
const box = ([x,y,w,h]: Rect) => ({left:x+'px',top:y+'px',width:w+'px',height:h+'px'})
let host: WindowHost | null = null
let panel: Panel | null = null
let root: HTMLElement
let snapshot: Snapshot = {issues:[],widgets:[]}
let draw: CanvasRenderingContext2D | null = null
let observer: ResizeObserver | null = null
let inspectId = 0

function measure() {
  const view = layout.value
  if (!view || !host) return
  const area = root.getBoundingClientRect()
  if (!area.width) return
  const factor = view.width / area.width
  const rect = (r:DOMRect):Rect => [(r.x-area.x)*factor,(r.y-area.y)*factor,r.width*factor,r.height*factor]
  const targets = snapshot.widgets.filter(w=>w.interactive).map(w=>({id:w.id,bounds:w.bounds}))
  const findings = [...snapshot.issues]
  const content = root.querySelector('#content')!.getBoundingClientRect()
  for (const btn of root.querySelectorAll<HTMLButtonElement>('#controls button:enabled')) {
    const b = btn.getBoundingClientRect()
    if (!b.width || !b.height) continue
    // Rows entirely outside a scrollport are reachable by scrolling.
    if (btn.closest('#content') && (b.bottom<=content.top || b.top>=content.bottom)) continue
    const id = btn.textContent?.slice(0,32) || '–'
    if (btn.scrollWidth > btn.clientWidth+1) findings.push({kind:'overflow',id})
    targets.push({id,bounds:rect(b)})
  }
  for (const label of root.querySelectorAll<HTMLElement>('[data-widget] > span')) {
    if (label.scrollWidth>label.clientWidth+1 || label.scrollHeight>label.clientHeight+1)
      findings.push({kind:'overflow',id:label.parentElement!.dataset.widget!})
  }
  const blocked=[...m.value.reserved,m.value.camera,...bands.value,...m.value.hinges]
  findings.push(...diagnose(targets,blocked,view))
  hits.value = targets
  issues.value = [...new Map(findings.map(f=>[f.kind+':'+[f.id,f.other].sort().join('/'),f])).values()]
}
function inspect() {
  cancelAnimationFrame(inspectId)
  inspectId = requestAnimationFrame(measure)
}
function resize() {
  if (!stage.value) return
  zoom.value = Math.max(.05,Math.min(1,(stage.value.clientWidth-48)/m.value.width,(stage.value.clientHeight-48)/m.value.height))
  inspect()
}
function cancel() {
  panel?.cancel()
  host?.cancel()
}
function dispose() {
  observer?.disconnect()
  cancelAnimationFrame(inspectId)
  if (host) {
    host.dispose()
    host = null
    props.runner.set_touch_ui?.(false)
  }
  panel = null
  draw = null
}
function frame() {
  if (!host) return
  draw?.drawImage(props.source,0,0)
  panel?.update()
  host.update()
}
defineExpose({frame,dispose,cancel,bits:()=>panel?.bits() ?? 0})

watch(profile, () => {
  rotated.value = false
  pose.value = poses.value.includes('book') ? 'book' : poses.value.includes('tabletop') ? 'tabletop' : 'flat'
  position.value=50
})
watch(screen, name=>{cancel();host?.preview(name);inspect()})
watch(m, async () => {
  resize()
  await nextTick()
  panel?.reshape()
  inspect()
})
onMounted(() => {
  const shadow=surface.value!.attachShadow({mode:'open'})
  const style=document.createElement('style')
  style.textContent=panelCss.replaceAll('vmin','cqmin')+`
    .adaptive{position:absolute;inset:0;container-type:size;font-family:system-ui,sans-serif;
      user-select:none;line-height:normal}
    .adaptive #controls,.adaptive #details,.adaptive canvas{position:absolute}
    canvas{image-rendering:pixelated;touch-action:none}
    #controls:not(.large),#details:not(.large){font-size:calc(clamp(17px,2.4cqmin,21px)*var(--scale,1))}
  `
  root=document.createElement('div')
  shadow.append(style,root)
  const canvas=document.createElement('canvas')
  canvas.width=props.source.width
  canvas.height=props.source.height
  root.append(canvas)
  draw=canvas.getContext('2d')
  const menu=document.createElement('button')
  menu.id='menu'
  menu.textContent=t('device.menu')
  const zh=locale.value.startsWith('zh')
  host=installWindowHost(props.runner,root,canvas,{
    preview:true,zh,focus:()=>panel?.cancel(),
    rotate(value) { rotated.value=value!=='auto' && (value==='landscape')!==(devices[profile.value].width>devices[profile.value].height) },
    inspect(data) { snapshot=data as Snapshot;inspect() },
  })
  if (!host) return
  panel=installPanel(props.runner,canvas,menu,cancel,zh,host,{
    root,hint:t('device.hint'),metrics:()=>m.value,
    onLayout(value){layout.value=value as RegionLayout;root.style.setProperty('--scale',String(m.value.uiScale));inspect()},
  })
  root.addEventListener('scroll',inspect,true)
  observer = new ResizeObserver(resize)
  observer.observe(stage.value!)
  resize()
  frame()
})
onBeforeUnmount(dispose)
</script>

<style scoped>
.device-workspace { container-type:inline-size }
.device-inspector { width: min(255px, 40%); }
.field { display:block; width:100%; margin-top:5px; background:var(--color-inset); color:var(--color-ink); padding:6px; border:1px solid var(--color-border-strong); border-radius:var(--radius-control) }
.blocked { background-image: repeating-linear-gradient(130deg, transparent 0 5px, var(--color-accent) 5px 7px) }
.device-stage { background-image: radial-gradient(var(--color-border-strongest) 0.8px,transparent 0.8px); background-size:16px 16px }
@container (max-width: 570px) { .device-inspector { padding:10px } }
</style>
