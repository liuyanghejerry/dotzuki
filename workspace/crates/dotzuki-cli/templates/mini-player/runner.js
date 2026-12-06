const FRAMES = 4096

function decodeText(bytes) {
  if (typeof TextDecoder !== 'undefined') return new TextDecoder().decode(bytes)
  return decodeURIComponent(Array.from(bytes, b => '%' + b.toString(16).padStart(2, '0')).join(''))
}

function encodeText(text) {
  if (typeof TextEncoder !== 'undefined') return new TextEncoder().encode(text)
  // Percent escapes represent UTF-8 bytes on clients without the Encoding API.
  const chars = encodeURIComponent(text).match(/%[0-9A-F]{2}|./g) || []
  return Uint8Array.from(chars, c => c[0] === '%' ? parseInt(c.slice(1), 16) : c.charCodeAt(0))
}

function createRunner(wasm, pack, saved, persist) {
  if (wasm.dotzuki_mobile_abi_version() !== 1) throw new Error('Unsupported mobile runner ABI')
  const alloc = size => {
    const ptr = wasm.dotzuki_alloc(size)
    if (!ptr) throw new Error('Wasm allocation failed (' + size + ' bytes)')
    return ptr
  }
  const bytes = (ptr, len) => new Uint8Array(wasm.memory.buffer, ptr, len)
  function withInput(input, operation) {
    const ptr = alloc(input.byteLength)
    try {
      bytes(ptr, input.byteLength).set(new Uint8Array(input))
      return operation(ptr, input.byteLength)
    } finally { wasm.dotzuki_free(ptr, input.byteLength) }
  }
  const game = withInput(pack, (ptr, size) => wasm.dotzuki_mobile_create(ptr, size, 0, 0))
  if (!game) {
    const size = wasm.dotzuki_mobile_last_error(0, 0)
    const ptr = alloc(size)
    try {
      wasm.dotzuki_mobile_last_error(ptr, size)
      throw new Error(decodeText(bytes(ptr, size - 1)))
    } finally { wasm.dotzuki_free(ptr, size) }
  }

  if (typeof saved === 'string' && saved) {
    if (!withInput(encodeText(saved), (ptr, size) => wasm.dotzuki_mobile_import_save(game, ptr, size))) {
      console.warn('Invalid game save')
    }
  }

  const width = wasm.dotzuki_mobile_width(game)
  const height = wasm.dotzuki_mobile_height(game)
  const frameSize = width * height * 4
  const pixels = alloc(frameSize)
  const rect = alloc(16)
  const audio = alloc(FRAMES * 2 * 4)
  // Recreate views after Wasm calls: memory.grow invalidates old typed arrays.
  return {
    width, height,
    tick: bits => wasm.dotzuki_mobile_tick(game, bits),
    click: (x, y) => wasm.dotzuki_mobile_pointer_click(game, x, y),
    cancel: () => wasm.dotzuki_mobile_cancel_pointer_input(game),
    frame(full) {
      const size = wasm.dotzuki_mobile_copy_frame_update(game, rect, pixels, frameSize, full)
      if (!size) return null
      const [x, y, w, h] = new Uint32Array(wasm.memory.buffer, rect, 4)
      return { x, y, w, h, data: bytes(pixels, size) }
    },
    pcm() {
      const frames = wasm.dotzuki_mobile_audio_fill(game, audio, FRAMES)
      return new Float32Array(wasm.memory.buffer, audio, frames * 2)
    },
    save() {
      const size = wasm.dotzuki_mobile_export_save(game, 0, 0)
      if (!size) return
      const ptr = alloc(size)
      try {
        wasm.dotzuki_mobile_export_save(game, ptr, size)
        const value = decodeText(bytes(ptr, size))
        persist(value)
      } catch (error) { console.warn('Write game save', error) }
      finally { wasm.dotzuki_free(ptr, size) }
    },
  }
}

module.exports = { createRunner }
