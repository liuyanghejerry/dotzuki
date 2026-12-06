const { createWasi } = require('./wasi.js')
const { createRunner } = require('./runner.js')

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
  function randomGet(ptr, size) {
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
  }
  const wasi = createWasi(language, () => memory, randomGet)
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
  const pack = wx.getFileSystemManager().readFileSync('content/game.bin')
  let saved
  try { saved = wx.getStorageSync(saveKey) } catch (error) { console.warn('Read game save', error) }
  return createRunner(wasm, pack, saved, value => {
    if (value !== saved) {
      wx.setStorageSync(saveKey, value)
      saved = value
    }
  })
}

module.exports = { openRunner }
