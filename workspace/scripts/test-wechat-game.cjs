// Drive the exported main package with a deterministic WeChat host and real Wasm.
// Run from workspace/: node scripts/test-wechat-game.cjs <dotzuki> [mobile.wasm]
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { execFileSync, spawnSync } = require('node:child_process')
const { randomFillSync } = require('node:crypto')
const { brotliDecompressSync } = require('node:zlib')
const workspace = path.resolve(__dirname, '..')
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'dotzuki-wechat-'))
const project = path.join(temp, 'tutorial')
const output = path.join(project, 'dist/wechat-game')
const game = path.join(output, 'minigame')
const cli = path.resolve(process.argv[2] || path.join(workspace, 'target/debug/dotzuki'))
const runtimeArgs = process.argv[3] ? ['--wechat-runtime', path.resolve(process.argv[3])] : []
const arrayBuffer = b => Uint8Array.from(b).buffer
const saveKey = 'dotzuki-save:Your First Game'

function build() {
  fs.cpSync(path.join(workspace, 'examples/your-first-game'), project, { recursive: true,
    filter: source => path.basename(source) !== 'dist' })
  const music = path.join(project, 'data/audio/music')
  fs.mkdirSync(music, { recursive: true })
  fs.copyFileSync(path.join(workspace, '../website/dist/play/music/footpath.json'), path.join(music, 'footpath.json'))
  const story = path.join(project, 'data/maps/Hometown/script.scene')
  fs.writeFileSync(story, fs.readFileSync(story, 'utf8').replace('@speaker("Guide")', [
    '@run { game.setFlag("WECHAT_BOOT"); }', '@command("playMusic", "footpath")', '@speaker("Guide")',
  ].join('\n        ')))
  execFileSync(cli, ['export', '--wechat-game', project, ...runtimeArgs], { stdio: 'inherit' })
  const config = JSON.parse(fs.readFileSync(path.join(output, 'project.config.json')))
  assert.equal(config.compileType, 'game')
  assert.equal(config.appid, 'touristappid')
  assert.equal(path.resolve(output, config.miniprogramRoot), game)
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(game, 'game.json'))).subpackages,
    [{ name: 'content', root: 'content/' }])
  assert.equal(fs.readFileSync(path.join(game, 'content/game.bin')).toString('ascii', 0, 4), 'DZPK')
}

async function play() {
  const events = {}, buttons = {}, scheduled = new Map(), storage = new Map()
  const circles = []
  let now = 1000, next = 0, instantiated = 0, subpackage = false, drawCount = 0
  let audioStarted = 0, audioClosed = 0, nonSilent = false, modal, viewport
  Date.now = () => now
  global.requestAnimationFrame = cb => { scheduled.set(++next, cb); return next }
  global.cancelAnimationFrame = id => scheduled.delete(id)
  global.wx = {
    createCanvas: () => ({ getContext: () => ({
      scale() {}, fillRect() { circles.length = 0 },
      beginPath() {}, closePath() {}, fill() {}, stroke() {},
      arc(x, y, r) { assert.ok(r >= 0); circles.push({ x, y, r }) },
      drawImage(surface, x, y, w, h) { viewport = { x, y, w, h } },
      fillText(label, x, y) { buttons[label] = { clientX: x, clientY: y, identifier: 1 } },
      createImageData: (width, height) => ({ width, height, data: new Uint8ClampedArray(width * height * 4) }),
      putImageData(image) {
        assert.equal(image.data.length, image.width * image.height * 4)
        assert.ok(image.data.some(value => value > 0))
        drawCount++
      },
    }) }),
    getWindowInfo: () => ({ windowWidth: 375, windowHeight: 667, pixelRatio: 2 }),
    getAppBaseInfo: () => ({ language: 'zh_CN' }),
    getUserCryptoManager: () => ({ getRandomValues({ length, success }) {
      success({ randomValues: randomFillSync(new Uint8Array(length)).buffer })
    } }),
    loadSubpackage({ name, success }) { assert.equal(name, 'content'); subpackage = true; success() },
    getFileSystemManager: () => ({ readFileSync(rel) {
      assert.equal(rel, 'content/game.bin'); assert.ok(subpackage)
      return arrayBuffer(fs.readFileSync(path.join(game, rel)))
    } }),
    setStorageSync(key, value) { storage.set(key, value) },
    getStorageSync: key => storage.get(key),
    createWebAudioContext() {
      audioStarted++
      return {
        get currentTime() { return now / 1000 }, resume() {}, close() { audioClosed++ },
        createBuffer(channels, frames, rate) {
          assert.equal(rate, 44100)
          const pcm = Array.from({ length: channels }, () => new Float32Array(frames))
          return { getChannelData: index => pcm[index] }
        },
        createBufferSource() { return { connect() {}, start() {
          nonSilent ||= this.buffer.getChannelData(0).some(sample => sample !== 0)
        } } },
      }
    },
    showModal({ content }) { modal = content },
  }
  for (const event of ['Show', 'Hide', 'WindowResize', 'TouchStart', 'TouchMove', 'TouchEnd',
    'TouchCancel', 'AudioInterruptionBegin', 'AudioInterruptionEnd']) {
    wx['on' + event] = callback => { events[event] = callback }
  }
  global.WXWebAssembly = { async instantiate(relative, imports) {
    assert.ok(subpackage)
    assert.equal(relative, 'content/runner.wasm.br')
    const wasm = brotliDecompressSync(fs.readFileSync(path.join(game, relative)))
    const mod = new WebAssembly.Module(wasm)
    assert.ok(WebAssembly.Module.exports(mod).every(e => e.kind === 'memory' || e.kind === 'function'))
    instantiated++
    return { instance: await WebAssembly.instantiate(mod, imports) }
  } }

  async function boot() {
    subpackage = false
    delete require.cache[require.resolve(path.join(game, 'game.js'))]
    require(path.join(game, 'game.js'))
    for (let i = 0; i < 50 && !scheduled.size && !modal; i++) await new Promise(resolve => setImmediate(resolve))
    assert.equal(modal, undefined)
    assert.equal(scheduled.size, 1)
  }
  function frame() {
    now += 17
    assert.equal(scheduled.size, 1, modal)
    const [id, callback] = scheduled.entries().next().value
    scheduled.delete(id)
    callback()
    assert.equal(modal, undefined)
  }
  function press(key) {
    const event = { changedTouches: [buttons[key]] }
    events.TouchStart(event)
    events.TouchEnd(event) // A short tap must survive until the simulation tick.
    frame()
    frame()
  }
  function tapGame(x, y) {
    const event = { changedTouches: [{ identifier: 2,
      clientX: viewport.x + viewport.w * x / 320, clientY: viewport.y + viewport.h * y / 240 }] }
    const before = drawCount
    events.TouchStart(event)
    events.TouchEnd(event)
    frame()
    assert.ok(drawCount > before, `no game repaint after a tap at (${x}, ${y})`)
  }
  function save() {
    events.Hide()
    assert.equal(scheduled.size, 0)
    now += 20000
    events.Show()
    events.Show()
    assert.equal(scheduled.size, 1)
    const value = storage.get(saveKey)
    return value && JSON.parse(value)
  }

  // Exercise the exported canvas/input pair between frames, including frames
  // where the game doesn't repaint and only the stick's position has changed.
  const display = require(path.join(game, 'display.js')).createDisplay(wx)
  const clicks = []
  display.attach({ width: 320, height: 240, frame: () => null, cancel() {},
    click: (x, y) => clicks.push([x, y]) })
  const pad = circles[0]
  function touch(kind, id, x, y) {
    display.input(kind, { changedTouches: [{ identifier: id, clientX: x, clientY: y }] })
  }
  function stick(kind, dx, dy) { touch(kind, 0, pad.x + dx * pad.r, pad.y + dy * pad.r) }
  function action(kind, key) { touch(kind, 7, buttons[key].clientX, buttons[key].clientY) }
  stick('start', 0.15, 0); assert.equal(display.bits(), 0)
  stick('move', 0.20, 0); assert.equal(display.bits(), 16)
  stick('move', 0.15, 0); assert.equal(display.bits(), 16)
  stick('move', 0.10, 0); assert.equal(display.bits(), 0)
  stick('move', 0.5, 0); assert.equal(display.bits(), 16)
  display.present(false)
  const before = circles[1].x
  stick('move', 0.35, 0)
  display.present(false)
  assert.ok(circles[1].x < before && circles[1].x > pad.x)
  stick('move', 0.5, -0.54); assert.equal(display.bits(), 16)
  stick('move', 0.5, -0.65); assert.equal(display.bits(), 64)
  stick('move', 3, 0); assert.equal(display.bits(), 16)
  display.present(false)
  assert.ok(circles[1].x + circles[1].r <= pad.x + pad.r)
  touch('start', 3, pad.x - pad.r / 2, pad.y); assert.equal(display.bits(), 16)
  action('start', 'A'); assert.equal(display.bits(), 17)
  action('move', 'B'); assert.equal(display.bits(), 18)
  action('move', 'START'); assert.equal(display.bits(), 16)
  action('move', 'B'); assert.equal(display.bits(), 18)
  stick('end', 3, 0); assert.equal(display.bits(), 2)
  display.present(false)
  assert.equal(circles[1].x, pad.x)
  action('end', 'B'); assert.equal(display.bits(), 0)
  touch('end', 3, pad.x, pad.y)
  stick('start', 0.5, 0); stick('move', 0, -0.5); stick('end', 0, -0.5)
  assert.equal(display.bits(), 64); assert.equal(display.bits(), 0)
  const mx = viewport.x + viewport.w / 2, my = viewport.y + viewport.h / 2
  touch('start', 4, mx, my); action('start', 'A')
  action('end', 'A'); touch('end', 4, mx, my); assert.deepEqual(clicks, [])
  touch('start', 4, mx, my); touch('end', 4, mx + 6, my + 6); assert.deepEqual(clicks, [])
  touch('start', 4, mx, my); touch('end', 4, mx, my)
  assert.deepEqual(clicks, [[160, 120]])
  for (const reset of [() => display.input('cancel'), events.WindowResize]) {
    action('start', 'A'); reset(); action('move', 'A'); assert.equal(display.bits(), 0)
  }

  await boot()
  frame()
  tapGame(160, 216) // Two pages of introductory dialogue.
  tapGame(160, 216)
  let saved = save()
  assert.equal(saved.lang, 'zh')
  assert.ok(saved.flags.WECHAT_BOOT)
  const right = { changedTouches: [buttons['▶']] }
  events.TouchStart(right)
  for (let i = 0; i < 15; i++) frame()
  events.TouchEnd(right)
  frame()
  saved = save()
  assert.equal(saved.player.x, 11)
  assert.ok(nonSilent)
  const beforeInterruption = audioStarted
  events.AudioInterruptionBegin()
  events.AudioInterruptionEnd()
  assert.equal(audioStarted, beforeInterruption + 1)
  // The adjacent guide offers a battle and records victory in the save.
  tapGame(180, 120) // Talk to the guide.
  tapGame(160, 216)
  tapGame(160, 136) // Choose the battle.
  tapGame(160, 72) // Fight
  tapGame(160, 40) // First skill
  tapGame(160, 216) // Battle narration
  for (let i = 0; i < 160 && !saved.flags.WON_GUIDE_BATTLE; i++) {
    press('A')
    saved = save()
  }
  assert.ok(saved.flags.WON_GUIDE_BATTLE, JSON.stringify(saved))
  assert.ok(drawCount > 10)
  assert.ok(audioStarted > 0 && audioClosed > 0)
  events.Hide()
  saved.flags['重逢🌙'] = true
  storage.set(saveKey, JSON.stringify(saved))
  global.TextEncoder = undefined
  global.TextDecoder = undefined
  delete wx.onAudioInterruptionBegin
  delete wx.onAudioInterruptionEnd
  await boot()
  frame()
  const restored = save()
  assert.deepEqual(restored.player, saved.player)
  assert.ok(restored.flags.WON_GUIDE_BATTLE)
  // Force another write from the new Wasm instance to distinguish restored state
  // from reading an old value that is still in the host's storage.
  const left = { changedTouches: [buttons['◀']] }
  const beforeTouch = audioStarted
  events.TouchStart(left)
  assert.equal(audioStarted, beforeTouch + 1)
  for (let i = 0; i < 10; i++) frame()
  events.TouchEnd(left)
  const moved = save()
  assert.ok(moved.player.x < restored.player.x)
  assert.ok(moved.flags.WON_GUIDE_BATTLE)
  assert.ok(moved.flags['重逢🌙'])
  events.Hide()
  storage.set(saveKey, 'broken save')
  const beforeSilentBoot = audioStarted
  delete wx.createWebAudioContext
  await boot()
  frame()
  for (let i = 0; i < 6; i++) press('A')
  const fresh = save()
  assert.equal(fresh.player.x, 10)
  assert.ok(fresh.flags.WECHAT_BOOT)
  assert.ok(!fresh.flags.WON_GUIDE_BATTLE)
  // Tap the road west of the player in the scaled viewport.
  const mapTap = { changedTouches: [{ identifier: 2,
    clientX: viewport.x + viewport.w * 136 / 320, clientY: viewport.y + viewport.h / 2 }] }
  events.TouchStart(mapTap)
  events.TouchEnd(mapTap)
  for (let i = 0; i < 60; i++) frame()
  assert.ok(save().player.x < fresh.player.x)
  assert.equal(audioStarted, beforeSilentBoot)
  assert.equal(instantiated, 3)
}

function checkReexport() {
  const out = path.join(project, 'wechat-build')
  fs.renameSync(output, out)
  const configFile = path.join(out, 'project.config.json')
  const config = JSON.parse(fs.readFileSync(configFile))
  config.setting.urlCheck = false
  fs.writeFileSync(configFile, JSON.stringify(config))
  const exportArgs = ['export', '--wechat-game', project, '--out', out]
  execFileSync(cli, [...exportArgs, ...runtimeArgs, '--appid', 'wx0123456789abcdef', '--lang', 'zh', '--save-key', 'rpg'])
  execFileSync(cli, [...exportArgs, ...runtimeArgs, '--lang', 'zh', '--save-key', 'rpg'])
  const updated = JSON.parse(fs.readFileSync(configFile))
  assert.equal(updated.appid, 'wx0123456789abcdef')
  assert.equal(updated.setting.urlCheck, false)
  assert.deepEqual(require(path.join(out, 'minigame/settings.js')), { language: 'zh', saveKey: 'rpg' })
  const packFile = path.join(out, 'minigame/content/game.bin')
  const pack = fs.readFileSync(packFile)
  const index = JSON.parse(pack.subarray(12, 12 + pack.readUInt32LE(8)))
  assert.ok(Object.keys(index.files).every(name => !name.startsWith('wechat-build/')))
  const invalid = path.join(temp, 'invalid.wasm')
  fs.writeFileSync(invalid, 'not wasm')
  const bad = spawnSync(cli, [...exportArgs, '--wechat-runtime', invalid], { encoding: 'utf8' })
  assert.equal(bad.status, 1)
  assert.match(bad.stderr, /invalid WeChat Wasm module/)
  for (const name of ['big1.bin', 'big2.bin']) {
    const fd = fs.openSync(path.join(project, name), 'w')
    fs.ftruncateSync(fd, 15 * 1024 * 1024)
    fs.closeSync(fd)
  }
  const large = spawnSync(cli, [...exportArgs, ...runtimeArgs], { encoding: 'utf8' })
  assert.equal(large.status, 1)
  assert.match(large.stderr, /30 MiB package limit/)
  assert.deepEqual(fs.readFileSync(packFile), pack)
}

async function main() {
  try {
    build()
    await play()
    checkReexport()
    console.log('WeChat export passed: startup, touch, Boa, battle, audio, lifecycle, saves, re-export and package limits')
  } finally { fs.rmSync(temp, { recursive: true, force: true }) }
}
main().catch(error => { console.error(error); process.exitCode = 1 })
