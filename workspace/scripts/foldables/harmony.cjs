// Replay window notifications and gestures through the exported ArkTS handlers,
// Harmony N-API bridge and Rust runtime. Only the system services are simulated.
const assert = require('node:assert/strict')
const { readFileSync } = require('node:fs')
const { stripTypeScriptTypes } = require('node:module')
const { join } = require('node:path')
const native = require(process.argv[2])

const events = new Map()
const listener = {
  on(name, callback) { events.set(name, callback) },
  off(name, callback) {
    assert.equal(events.get(name), callback)
    events.delete(name)
  },
}
const fold = {
  FOLD_STATUS_HALF_FOLDED: 3,
  FOLD_STATUS_HALF_FOLDED_WITH_SECOND_EXPANDED: 13,
  FOLD_STATUS_EXPANDED_WITH_SECOND_HALF_FOLDED: 21,
  FOLD_STATUS_HALF_FOLDED_WITH_SECOND_HALF_FOLDED: 23,
}
let status = fold.FOLD_STATUS_HALF_FOLDED
const region = { displayId: 6, creaseRects: [{ left: 20, top: 764, width: 1620, height: 32 }] }
const display = {
  ...listener, FoldStatus: fold, isFoldable: () => true,
  getFoldStatus: () => status, getCurrentFoldCreaseRegion: () => region,
}
const origin = { left: 20, top: 20 }
const main = {
  ...listener,
  getWindowProperties: () => ({ displayId: 6, windowRect: origin }),
  getWindowAvoidArea(type) {
    return {
      leftRect: { width: type === 'camera' ? 56 : 0 }, rightRect: { width: 12 },
      topRect: { height: type === 'system' ? 32 : 0 }, bottomRect: { height: type === 'nav' ? 32 : 0 },
    }
  },
  setWindowLayoutFullScreen() {}, setWindowSystemBarEnable() {},
}
const storage = {}
const system = {
  display, UIAbility: class {}, CanvasRenderingContext2D: class {}, RenderingContextSettings: class {},
  window: { AvoidAreaType: { TYPE_SYSTEM: 'system', TYPE_CUTOUT: 'camera', TYPE_NAVIGATION_INDICATOR: 'nav' } },
  AppStorage: { setOrCreate(key, value) { storage[key] = value } },
  TouchType: { Down: 0, Move: 1, Up: 2, Cancel: 3 },
  SourceType: { Mouse: 2 },
  KeyCode: { KEYCODE_BUTTON_A: 2301, KEYCODE_X: 2040 },
  KeyType: { Down: 0, Up: 1 },
  systemDateTime: { TimeType: { ACTIVE: 1 }, getUptime: () => 614 },
}

function load(path, name) {
  const file = join(__dirname, '../../crates/dotzuki-cli/templates/harmony/entry/src/main/ets', path)
  let source = readFileSync(file, 'utf8').replace(/^import .*$/gm, '').replace('export default ', '')
  if (name === 'Index') {
    // ArkUI declarations require DevEco. Keep the actual input and lifecycle methods.
    source = source.slice(0, source.indexOf('  @Builder'))
      .replace(/@(Entry|Component|StorageLink|Watch|State)(\('[^']+'\))? */g, '')
      .replace('struct Index', 'class Index') + '}'
  }
  const create = new Function(...Object.keys(system), stripTypeScriptTypes(source) + '\nreturn new ' + name + '()')
  return create(...Object.values(system))
}

const app = load('entryability/EntryAbility.ets', 'EntryAbility')
const page = load('pages/Index.ets', 'Index')
const calls = []
const hostEvents = []
page.native = {
  hostEvent(json) { hostEvents.push(JSON.parse(json)); return true }, hostData() {},
  regions: native.regions, touchConfigure: native.touchConfigure, touchEvent: native.touchEvent,
  cancelPointer() {}, setInput() {}, panelAction(rev, action) { calls.push([rev, action]) },
}
page.viewWidth = 810
page.viewHeight = 734
page.getUIContext = () => ({ px2vp: n => n / 2, vp2px: n => n * 2 })
function configure() {
  page.insets = storage.touchInsets
  page.configure()
}
app.onWindowStageCreate({ getMainWindowSync: () => main, on() {}, loadContent() {} })
configure()
assert.deepEqual(hostEvents.at(-1), { type: 'viewport', value: {
  width: 810, height: 734, density: 2, scene: [28, 16, 776, 348],
  controls: [28, 420, 776, 298], details: [0, 0, 0, 0], tabletop: true,
} })
assert.deepEqual(page.regions, [28, 16, 776, 348, 28, 420, 776, 298, 0, 0, 0, 0])
for (const y of [100, 364, 390, 419, 719]) {
  assert.equal(native.touchEvent(0, 1, 150, y), 0)
  assert.equal(native.touchEvent(2, 1, 150, y), 0)
}
// A virtual A button must release immediately when dragged across the seam.
const buttons = native.touchLayout()
const a = buttons.findIndex((value, i) => i % 5 === 0 && value === 0)
assert.ok(a >= 0)
const x = buttons[a + 1] + buttons[a + 3] / 2
const y = buttons[a + 2] + buttons[a + 4] / 2
assert.equal(native.touchEvent(0, 1, x, y), 1)
assert.equal(native.touchEvent(1, 1, x, 419), 0)
assert.equal(native.touchEvent(2, 1, x, y), 0)

page.pad = false
page.revision = 8
configure()
const touch = (type, windowY) => page.panelTouch({
  type, touches: [], changedTouches: [{ windowX: 150, windowY, id: 1 }],
}, 2)
touch(0, 421); touch(1, 418); touch(2, 421)
assert.deepEqual(calls, [], 'dragging out and back must cancel the original press')
touch(0, 419); touch(2, 421)
assert.deepEqual(calls, [], 'a press starting in the crease must not activate a button')
touch(0, 430)
origin.top += 20
events.get('windowRectChange')()
configure()
assert.equal(page.regions[5], 410)
touch(2, 430)
assert.deepEqual(calls, [], 'a window change must cancel the original press')
touch(0, 430); touch(2, 431)
assert.deepEqual(calls, [[8, 2]])

// Two parallel creases may be active individually or together. Include the
// outer display and fully expanded statuses, which have no active crease.
page.viewWidth = 900
region.creaseRects = [600, 1170].map(left => ({ left, top: 40, width: 40, height: 1468 }))
const first = [580, 0, 40, 1468]
const second = [1150, 0, 40, 1468]
page.pad = true
for (const [mode, expected] of [
  [11, []], [12, []], [22, []], [3, first], [13, first], [21, second], [23, [...first, ...second]], [2, []],
]) {
  status = mode
  events.get('foldStatusChange')()
  configure()
  assert.deepEqual(page.insets.slice(4), expected)
  if (mode === 23) assert.deepEqual(page.regions, [310, 16, 265, 702, 595, 16, 299, 702, 28, 16, 262, 702])
}
// After unfolding, a tap on the unobstructed map must work again.
assert.equal(native.touchEvent(0, 1, 420, 220), 0)
assert.equal(native.touchEvent(2, 1, 420, 220), 512)
status = 3
region.displayId = 7
events.get('foldDisplayModeChange')()
assert.equal(storage.touchInsets.length, 4)
page.overlayTouch({
  type: 0, source: 2, touches: [], changedTouches: [{windowX: 72,windowY: 512,id: 4}],
})
assert.deepEqual(hostEvents.at(-1), {
  type: 'pointer', source: 'mouse', id:4, phase:'down', x:72, y:512, ms:614,
})
assert.equal(page.handleKey({keyCode:2301,type:0}),true)
assert.deepEqual(hostEvents.at(-1),{type:'buttons',source:'gamepad',id:2301,mask:1})
page.handleKey({keyCode:2301,type:1})
assert.equal(hostEvents.at(-1).mask,0)
page.textEntry=true
page.draft='输入"测试"'
assert.equal(page.handleKey({keyCode:2040,type:0}),false)
page.finishText(true)
assert.deepEqual(hostEvents.at(-1),{type:'text',value:'输入"测试"'})
app.onWindowStageDestroy()
assert.equal(events.size, 0)
console.log('Passed HarmonyOS replay: insets, folds, window origin, tap cancellation and virtual buttons')
