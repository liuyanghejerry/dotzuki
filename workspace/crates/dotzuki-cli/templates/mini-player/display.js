const { TouchControls } = require('./controls.js')
const arrows = [['▶', 16, 0.76, 0], ['◀', 32, -0.76, 0], ['▲', 64, 0, -0.76], ['▼', 128, 0, 0.76]]

function createDisplay(host) {
  // The host supplies the visible canvas first and an offscreen surface second.
  const canvas = host.createCanvas()
  const ctx = canvas.getContext('2d')
  const surface = host.createCanvas()
  const gameCtx = surface.getContext('2d')
  let width, height, area, controls, image
  let message = ''
  let runner = null
  let needsDraw = true

  function layout() {
    const info = host.getWindowInfo ? host.getWindowInfo() : host.getSystemInfoSync()
    width = info.windowWidth
    height = info.windowHeight
    const ratio = info.pixelRatio || 1
    canvas.width = Math.round(width * ratio)
    canvas.height = Math.round(height * ratio)
    ctx.scale(canvas.width / width, canvas.height / height)
    ctx.imageSmoothingEnabled = false
    const safe = info.safeArea || { left: 0, right: width, top: 0, bottom: height }
    const menu = host.getMenuButtonBoundingClientRect && host.getMenuButtonBoundingClientRect()
    const top = Math.max(safe.top, menu ? menu.bottom : 0) + 4
    const bottom = Math.min(height, safe.bottom) - 6
    const left = safe.left + 6
    const room = Math.max(1, Math.min(width, safe.right) - 6 - left)
    const cell = Math.min(48, room / 9, Math.max(1, bottom - top) / 8)
    const padTop = bottom - 3 * cell
    const w = runner ? runner.width : 320
    const h = runner ? runner.height : 240
    const scale = Math.max(0, Math.min(room / w, (padTop - top - 4) / h))
    area = { x: left + (room - w * scale) / 2, y: top + (padTop - top - h * scale) / 2,
      w: w * scale, h: h * scale }
    const button = (label, bit, cx, cy, w, h = w) => ({ label, bit, x: cx - w / 2, y: cy - h / 2, w, h })
    const right = left + room
    const mid = left + room / 2
    const menuHeight = Math.min(48, cell * 1.3)
    const pad = { x: left + 1.5 * cell, y: bottom - 1.5 * cell, r: 1.5 * cell }
    controls = new TouchControls(pad, [
      button('A', 1, right - 0.78 * cell, padTop + cell, 1.56 * cell),
      button('B', 2, right - 2.36 * cell, padTop + 2.05 * cell, 1.4 * cell),
      button('START', 8, mid, padTop + 0.8 * cell, 1.65 * cell, menuHeight),
      button('SELECT', 4, mid, padTop + 2.2 * cell, 1.65 * cell, menuHeight),
    ], area)
    if (runner) runner.cancel()
    draw()
  }

  function finishShape(fill, pressed) {
    ctx.fillStyle = fill
    ctx.fill()
    ctx.lineWidth = pressed ? 2 : 1.2
    ctx.strokeStyle = pressed ? '#8cdfff' : 'rgba(225,235,245,0.6)'
    ctx.stroke()
  }
  function circle(x, y, r, fill, pressed) {
    ctx.beginPath()
    ctx.arc(x, y, r, 0, Math.PI * 2)
    finishShape(fill, pressed)
  }

  function draw() {
    needsDraw = false
    ctx.fillStyle = '#171a20'
    ctx.fillRect(0, 0, width, height)
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    if (message) {
      ctx.fillStyle = '#ffffff'
      ctx.font = '16px sans-serif'
      ctx.fillText(message, width / 2, height / 2, width - 24)
      return
    }
    if (!runner) return
    ctx.drawImage(surface, area.x, area.y, area.w, area.h)
    const { pad, held } = controls
    circle(pad.x, pad.y, pad.r, '#26303b', false)
    ctx.font = 'bold ' + pad.r * 0.26 + 'px sans-serif'
    for (const [label, bit, dx, dy] of arrows) {
      ctx.fillStyle = held & bit ? '#8cdfff' : '#d1dce4'
      ctx.fillText(label, pad.x + dx * pad.r, pad.y + dy * pad.r)
    }
    const moving = (held & 0xf0) !== 0
    circle(controls.thumbX, controls.thumbY, pad.r * (controls.padOwner === null ? 0.30 : 0.34),
      moving ? '#83afc8' : '#546b7a', moving)
    for (const b of controls.buttons) {
      const pressed = (held & b.bit) !== 0
      const x = b.x + b.w / 2, y = b.y + b.h / 2
      const action = b.bit <= 2
      const fill = pressed ? '#385769' : '#303946'
      if (action) {
        const inset = Math.min(4, b.w * 0.12) + (pressed ? b.w * 0.04 : 0)
        circle(x, y, b.w / 2 - inset, fill, pressed)
      } else {
        const r = b.h * 0.32
        ctx.beginPath()
        ctx.arc(b.x + r, y, r, Math.PI / 2, 1.5 * Math.PI)
        ctx.arc(b.x + b.w - r, y, r, 1.5 * Math.PI, 2.5 * Math.PI)
        ctx.closePath()
        finishShape(fill, pressed)
      }
      ctx.fillStyle = pressed ? '#8cdfff' : '#f0f5fa'
      ctx.font = 'bold ' + (action ? b.w * 0.34 : b.h * 0.24) + 'px sans-serif'
      ctx.fillText(b.label, x, y, b.w * 0.9)
    }
  }

  function cancel() {
    controls.reset()
    if (runner) runner.cancel()
    needsDraw = true
  }
  function input(kind, event) {
    if (!runner || message) return
    if (kind === 'cancel') { cancel(); return }
    const { held, padOwner, thumbX, thumbY } = controls
    for (const t of event.changedTouches) {
      const x = t.clientX, y = t.clientY
      if (controls.touch(kind, t.identifier, x, y)) {
        runner.click((x - area.x) * runner.width / area.w, (y - area.y) * runner.height / area.h)
      }
    }
    if (held !== controls.held || padOwner !== controls.padOwner ||
        thumbX !== controls.thumbX || thumbY !== controls.thumbY) needsDraw = true
  }

  layout()
  host.onWindowResize(layout)
  return {
    message(text) { message = text; draw() },
    attach(game) {
      runner = game
      surface.width = game.width
      surface.height = game.height
      message = ''
      layout()
    },
    present(full) {
      const frame = runner.frame(full)
      if (frame) {
        if (!image || image.width !== frame.w || image.height !== frame.h) {
          image = gameCtx.createImageData ? gameCtx.createImageData(frame.w, frame.h)
            : host.createImageData(frame.w, frame.h)
        }
        image.data.set(frame.data)
        gameCtx.putImageData(image, frame.x, frame.y)
      }
      if (frame || needsDraw || full) draw()
    },
    bits() { return controls.sample() },
    input, cancel,
  }
}
module.exports = { createDisplay }
