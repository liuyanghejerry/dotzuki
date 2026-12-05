// The Wasm module runs the mobile C ABI over its in-memory project filesystem.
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

function entropyPage() {
  return new Promise((resolve, reject) => {
    const manager = wx.getUserCryptoManager && wx.getUserCryptoManager()
    // The browser preview supplies Web Crypto instead of the device crypto API.
    if (!manager || typeof manager.getRandomValues !== 'function') {
      if (typeof crypto !== 'undefined' && crypto.getRandomValues) {
        return resolve(crypto.getRandomValues(new Uint8Array(65536)))
      }
      return reject(new Error('Secure randomness is unavailable on this client'))
    }
    manager.getRandomValues({
      length: 65536,
      success: result => resolve(new Uint8Array(result.randomValues)),
      fail: reject,
    })
  })
}

async function instantiate(language) {
  let entropy = await entropyPage()
  let offset = 0
  let refilling = false
  let memory
  const environment = 'LANG=' + language + '\0'
  const view = () => new DataView(memory.buffer)
  const badFd = () => 8 // WASI EBADF. The runner has no preopened disk directories.
  const wasi = {
    environ_sizes_get(count, size) {
      view().setUint32(count, 1, true)
      view().setUint32(size, environment.length, true)
      return 0
    },
    environ_get(pointers, strings) {
      view().setUint32(pointers, strings, true)
      new Uint8Array(memory.buffer, strings, environment.length).set(
        Array.from(environment, c => c.charCodeAt(0)))
      return 0
    },
    clock_time_get(id, precision, out) {
      const ms = id === 1 && typeof performance !== 'undefined' ? performance.now() : Date.now()
      const ns = ms * 1e6
      const data = view()
      data.setUint32(out, ns >>> 0, true)
      data.setUint32(out + 4, Math.floor(ns / 4294967296), true)
      return 0
    },
    random_get(ptr, size) {
      const enough = size <= entropy.length - offset
      if (enough) {
        new Uint8Array(memory.buffer, ptr, size).set(entropy.subarray(offset, offset + size))
        offset += size
      }
      if (entropy.length - offset < 32768 && !refilling) {
        refilling = true
        entropyPage().then(page => {
          const rest = entropy.subarray(offset)
          entropy = new Uint8Array(rest.length + page.length)
          entropy.set(rest)
          entropy.set(page, rest.length)
          offset = 0
        }).catch(console.warn).finally(() => { refilling = false })
      }
      return enough ? 0 : 6 // EAGAIN
    },
    fd_write(fd, iov, count, written) {
      if (fd !== 1 && fd !== 2) return badFd()
      let total = 0
      const data = view()
      for (let i = 0; i < count; i++) {
        const ptr = data.getUint32(iov + i * 8, true)
        const size = data.getUint32(iov + i * 8 + 4, true)
        console.log(String.fromCharCode(...new Uint8Array(memory.buffer, ptr, Math.min(size, 1024))))
        total += size
      }
      data.setUint32(written, total, true)
      return 0
    },
    fd_prestat_get: badFd, fd_prestat_dir_name: badFd, fd_fdstat_get: badFd,
    fd_filestat_get: badFd, fd_close: badFd, fd_read: badFd, fd_seek: badFd,
    path_open: badFd, path_filestat_get: badFd, path_create_directory: badFd,
    poll_oneoff: () => 52, sched_yield: () => 0,
    proc_exit(code) { throw new Error('Dotzuki exited (' + code + ')') },
  }
  const file = 'content/runner.wasm.br'
  const imports = { wasi_snapshot_preview1: wasi }
  const fs = wx.getFileSystemManager()
  let instance
  // The browser preview serves the subpackage through its file manager. The WeChat
  // device runtime accepts the compressed code-package path directly.
  if (typeof document !== 'undefined' && typeof WebAssembly !== 'undefined' &&
      WebAssembly !== WXWebAssembly && fs.readCompressedFile) {
    const binary = await new Promise((resolve, reject) => fs.readCompressedFile({
      filePath: file, compressionAlgorithm: 'br', success: result => resolve(result.data), fail: reject,
    }))
    instance = (await WebAssembly.instantiate(binary, imports)).instance
  } else {
    instance = (await WXWebAssembly.instantiate(file, imports)).instance
  }
  memory = instance.exports.memory
  if (instance.exports._initialize) instance.exports._initialize()
  return instance.exports
}

async function openRunner(language, saveKey) {
  const wasm = await instantiate(language)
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
  const pack = wx.getFileSystemManager().readFileSync('content/game.bin')
  const game = withInput(pack, (ptr, size) => wasm.dotzuki_mobile_create(ptr, size, 0, 0))
  if (!game) {
    const size = wasm.dotzuki_mobile_last_error(0, 0)
    const ptr = alloc(size)
    try {
      wasm.dotzuki_mobile_last_error(ptr, size)
      throw new Error(decodeText(bytes(ptr, size - 1)))
    } finally { wasm.dotzuki_free(ptr, size) }
  }

  let previousSave = ''
  try {
    const stored = wx.getStorageSync(saveKey)
    if (typeof stored === 'string' && stored && withInput(encodeText(stored),
      (ptr, size) => wasm.dotzuki_mobile_import_save(game, ptr, size))) previousSave = stored
  } catch (error) { console.warn('Read game save', error) }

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
        if (value !== previousSave) {
          wx.setStorageSync(saveKey, value)
          previousSave = value
        }
      } catch (error) { console.warn('Write game save', error) }
      finally { wasm.dotzuki_free(ptr, size) }
    },
  }
}

module.exports = { openRunner }
