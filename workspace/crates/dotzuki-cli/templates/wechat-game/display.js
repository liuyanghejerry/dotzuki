function inside(rect, x, y) {
  return x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h
}

function createDisplay() {
  // WeChat makes the first canvas visible. Subsequent canvases are offscreen.
  const canvas = wx.createCanvas()
  const ctx = canvas.getContext('2d')
  const surface = wx.createCanvas()
  const gameCtx = surface.getContext('2d')
  let width, height, area, buttons, image
  let message = ''
  let runner = null
  let held = 0, pending = 0, drawn = -1
  const touches = new Map()

  function layout() {
    const info = wx.getWindowInfo ? wx.getWindowInfo() : wx.getSystemInfoSync()
    width = info.windowWidth
    height = info.windowHeight
    const ratio = info.pixelRatio || 1
    canvas.width = Math.round(width * ratio)
    canvas.height = Math.round(height * ratio)
    ctx.scale(canvas.width / width, canvas.height / height)
    ctx.imageSmoothingEnabled = false
    const safe = info.safeArea || { left: 0, right: width, top: 0, bottom: height }
    const menu = wx.getMenuButtonBoundingClientRect && wx.getMenuButtonBoundingClientRect()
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
    const button = (label, bit, x, y, w = cell, h = cell) => ({ label, bit, x, y, w, h })
    const right = left + room
    const mid = left + room / 2 - cell * 0.8
    buttons = [
      button('▲', 64, left + cell, padTop), button('◀', 32, left, padTop + cell),
      button('▶', 16, left + cell * 2, padTop + cell), button('▼', 128, left + cell, padTop + 2 * cell),
      button('B', 2, right - 2.4 * cell, padTop + 1.4 * cell, 1.15 * cell, 1.15 * cell),
      button('A', 1, right - 1.15 * cell, padTop + 0.5 * cell, 1.15 * cell, 1.15 * cell),
      button('START', 8, mid, padTop + cell * 0.75, cell * 1.6, cell * 0.7),
      button('SELECT', 4, mid, padTop + cell * 1.65, cell * 1.6, cell * 0.7),
    ]
    cancel()
    draw()
  }

  function draw() {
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
    for (const b of buttons) {
      ctx.fillStyle = held & b.bit ? '#507c95' : '#303946'
      ctx.fillRect(b.x + 1, b.y + 1, b.w - 2, b.h - 2)
      ctx.fillStyle = '#ffffff'
      ctx.font = Math.min(18, b.h * 0.45) + 'px sans-serif'
      ctx.fillText(b.label, b.x + b.w / 2, b.y + b.h / 2, b.w - 4)
    }
    drawn = held
  }

  function cancel() {
    touches.clear()
    held = pending = 0
    if (runner) runner.cancel()
    drawn = -1
  }
  function updateBits() {
    let mask = 0
    for (const touch of touches.values()) mask |= touch.bit
    pending |= mask & ~held
    held = mask
  }
  function hit(x, y) {
    const button = buttons.find(b => inside(b, x, y))
    return button ? button.bit : 0
  }
  function input(kind, event) {
    if (!runner || message) return
    if (kind === 'cancel') { cancel(); return }
    for (const t of event.changedTouches) {
      const x = t.clientX, y = t.clientY
      if (kind === 'start') {
        touches.set(t.identifier, { x, y, tap: inside(area, x, y), bit: hit(x, y) })
        continue
      }
      const touch = touches.get(t.identifier)
      if (!touch) continue
      if (Math.hypot(x - touch.x, y - touch.y) > 8) touch.tap = false
      if (kind === 'end') {
        if (touch.tap && inside(area, x, y)) {
          runner.click((x - area.x) * runner.width / area.w, (y - area.y) * runner.height / area.h)
        }
        touches.delete(t.identifier)
      } else {
        touch.bit = hit(x, y)
      }
    }
    updateBits()
  }

  layout()
  wx.onWindowResize(layout)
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
            : wx.createImageData(frame.w, frame.h)
        }
        image.data.set(frame.data)
        gameCtx.putImageData(image, frame.x, frame.y)
      }
      if (frame || drawn !== held || full) draw()
    },
    bits() { const bits = held | pending; pending = 0; return bits },
    input, cancel,
  }
}
module.exports = { createDisplay }
