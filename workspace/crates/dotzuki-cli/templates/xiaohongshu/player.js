const { createRunner } = require('../mini-player/runner.js')
const { createWasi } = require('../mini-player/wasi.js')
const { playGame } = require('../mini-player/player.js')
const { openStorage } = require('./storage.js')

// RGB tiles use opaque pixels and have no color profile. Canvas can read local
// images in the Mini Tool sandbox, including on clients without a file API.
async function readTiles(name, size) {
  const bytes = new Uint8Array(size)
  let offset = 0
  for (let index = 0; offset < size; index++) {
    const image = new Image()
    const src = './assets/' + name + '-' + index + '.png'
    await new Promise((resolve, reject) => {
      image.onload = resolve
      image.onerror = () => reject(new Error('Could not load ' + src))
      image.src = src
    })
    const tile = document.createElement('canvas')
    tile.width = image.naturalWidth
    tile.height = image.naturalHeight
    const ctx = tile.getContext('2d')
    ctx.drawImage(image, 0, 0)
    const rgba = ctx.getImageData(0, 0, tile.width, tile.height).data
    for (let i = 0; i < rgba.length && offset < size; i += 4) {
      bytes[offset++] = rgba[i]
      if (offset < size) bytes[offset++] = rgba[i + 1]
      if (offset < size) bytes[offset++] = rgba[i + 2]
    }
    tile.width = tile.height = 0
  }
  return bytes
}

function browserHost() {
  const game = document.getElementById('game')
  let first = true
  const pointer = (kind, callback) => {
    game.addEventListener(kind, event => {
      if (kind === 'pointerdown') game.setPointerCapture(event.pointerId)
      callback({ changedTouches: [{ identifier: event.pointerId, clientX: event.clientX, clientY: event.clientY }] })
    })
  }
  const audioContext = window.AudioContext || window.webkitAudioContext
  return {
    createCanvas() {
      if (first) { first = false; return game }
      return document.createElement('canvas')
    },
    getWindowInfo() {
      return { windowWidth: game.clientWidth, windowHeight: game.clientHeight,
        pixelRatio: window.devicePixelRatio || 1, safeArea: document.getElementById('safe').getBoundingClientRect() }
    },
    onWindowResize: cb => window.addEventListener('resize', cb),
    onTouchStart: cb => pointer('pointerdown', cb), onTouchMove: cb => pointer('pointermove', cb),
    onTouchEnd: cb => pointer('pointerup', cb), onTouchCancel: cb => pointer('pointercancel', cb),
    createWebAudioContext: audioContext ? () => new audioContext() : undefined,
    onHide(cb) {
      document.addEventListener('visibilitychange', () => { if (document.hidden) cb() })
      window.addEventListener('pagehide', cb)
    },
    onShow(cb) {
      document.addEventListener('visibilitychange', () => { if (!document.hidden) cb() })
      window.addEventListener('pageshow', cb)
    },
  }
}

function start(instantiate) {
  const settings = document.body.dataset
  const lang = settings.language || (/^zh/i.test(navigator.language) ? 'zh' : 'en')
  document.documentElement.lang = lang === 'zh' ? 'zh-CN' : 'en'
  const notice = document.getElementById('notice')
  notice.textContent = ''
  const messages = lang === 'zh'
    ? { unavailable: '本次游玩无法存档', failed: '存档写入失败，稍后重试' }
    : { unavailable: 'Saving is unavailable for this session', failed: 'Save failed. Retrying shortly.' }

  async function load() {
    const [initialMemory, pack, storage] = await Promise.all([
      readTiles('memory', Number(settings.memorySize)), readTiles('game', Number(settings.gameSize)),
      openStorage(window.xhs, settings.key, state => { notice.textContent = messages[state] || '' }),
    ])
    let memory
    const wasi = createWasi(lang, () => memory, (ptr, size) => {
      const entropy = window.crypto
      if (!entropy || !entropy.getRandomValues) return 52
      for (let i = 0; i < size; i += 65536) {
        entropy.getRandomValues(new Uint8Array(memory.buffer, ptr + i, Math.min(65536, size - i)))
      }
      return 0
    })
    // wasm2js passes a 64-bit WASI precision as two 32-bit arguments.
    const clock = wasi.clock_time_get
    wasi.clock_time_get = (id, low, high, out) => clock(id, low, out)
    const engine = instantiate({ wasi_snapshot_preview1: wasi })
    memory = engine.memory
    new Uint8Array(memory.buffer).set(initialMemory)
    if (engine._initialize) engine._initialize()
    return createRunner(engine, pack, storage.saved, storage.write)
  }
  playGame(browserHost(), lang, load, (title, detail) => { notice.textContent = title + ' · ' + detail })
}

module.exports = { start }
