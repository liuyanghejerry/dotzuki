// Logical canvas coordinates. Keep the four-way stick response in sync with
// dotzuki-mobile/controls/include/dotzuki_touch.hpp.
function inside(rect, x, y, extra = 0) {
  return x >= rect.x - extra && x < rect.x + rect.w + extra &&
    y >= rect.y - extra && y < rect.y + rect.h + extra
}

class TouchControls {
  constructor(pad, buttons, viewport) {
    this.pad = pad
    this.buttons = buttons
    this.viewport = viewport
    this.fingers = new Map()
    this.reset()
  }

  reset() {
    this.fingers.clear()
    this.padOwner = this.tapOwner = null
    this.thumbX = this.pad.x
    this.thumbY = this.pad.y
    this.held = this.pending = 0
  }

  trackPad(x, y, previous) {
    const dx = x - this.pad.x, dy = y - this.pad.y
    const length = Math.hypot(dx, dy)
    const travel = this.pad.r * 0.60
    const scale = length > travel ? travel / length : 1
    this.thumbX = this.pad.x + dx * scale
    this.thumbY = this.pad.y + dy * scale
    if (length < this.pad.r * (previous ? 0.12 : 0.18)) return 0
    const ax = Math.abs(dx), ay = Math.abs(dy)
    const horizontal = previous & 0x30 ? ay <= ax * 1.22 :
      previous & 0xc0 ? ax > ay * 1.22 : ax >= ay
    return horizontal ? (dx >= 0 ? 16 : 32) : (dy >= 0 ? 128 : 64)
  }

  // Return true only for a stationary, single-finger tap in the game viewport.
  touch(kind, id, x, y) {
    if (kind !== 'end' && (!Number.isFinite(x) || !Number.isFinite(y))) return false
    let finger = this.fingers.get(id)
    if (kind === 'start') {
      if (finger) return false
      let control = this.buttons.find(b => inside(b, x, y))
      if (!control && this.padOwner === null &&
          Math.abs(x - this.pad.x) <= this.pad.r && Math.abs(y - this.pad.y) <= this.pad.r) {
        control = this.pad
        this.padOwner = id
      }
      this.tapOwner = !control && !this.fingers.size && inside(this.viewport, x, y) ? id : null
      finger = { control, x, y, bit: 0 }
      this.fingers.set(id, finger)
    }
    if (!finger) return false
    if (this.tapOwner === id && (Math.hypot(x - finger.x, y - finger.y) > 8 ||
        !inside(this.viewport, x, y))) this.tapOwner = null

    let tap = false
    if (kind === 'end') {
      if (this.padOwner === id) {
        this.padOwner = null
        this.thumbX = this.pad.x
        this.thumbY = this.pad.y
      }
      tap = this.tapOwner === id
      if (tap) this.tapOwner = null
      this.fingers.delete(id)
    } else if (finger.control === this.pad) {
      finger.bit = this.trackPad(x, y, finger.bit)
    } else if (finger.control) {
      if (finger.control.bit <= 2) {
        const otherBit = finger.control.bit === 1 ? 2 : 1
        const other = this.buttons.find(b => b.bit === otherBit)
        if (Math.hypot(x - other.x - other.w / 2, y - other.y - other.h / 2) <= other.w * 0.36) {
          finger.control = other
        }
      }
      finger.bit = inside(finger.control, x, y, 10) ? finger.control.bit : 0
    }

    let held = 0
    for (const f of this.fingers.values()) held |= f.bit
    const rising = held & ~this.held
    if (rising & 0xf0) this.pending &= 0x0f
    this.pending |= rising
    this.held = held
    return tap
  }

  sample() {
    const bits = this.held | (this.pending & (this.held & 0xf0 ? 0x0f : 0xff))
    this.pending = 0
    return bits
  }
}

module.exports = { TouchControls }
