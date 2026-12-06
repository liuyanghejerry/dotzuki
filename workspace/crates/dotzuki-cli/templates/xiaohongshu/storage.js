// The Mini Tool API is asynchronous. Keep at most one write in flight so an
// older snapshot cannot finish after a newer one. A later autosave retries.
function clientVersion(options) {
  const value = options && options.miniToolEnv && options.miniToolEnv.buildVersion
  const build = Number(value)
  return /^[1-9]\d{6,}$/.test(String(value)) && Number.isSafeInteger(build)
    ? Math.floor(build / 1000) : 0
}

async function openStorage(xhs, key, report) {
  const tool = xhs && xhs.miniTool
  let version = clientVersion(xhs && xhs.launchOptions)
  let saved
  try {
    if (!version && tool && typeof tool.getLaunchOptions === 'function') {
      version = clientVersion(await tool.getLaunchOptions())
    }
    if (version < 9460 || !tool || typeof tool.getStorage !== 'function' ||
        typeof tool.setStorage !== 'function') throw new Error('Mini Tool Storage unavailable')
    const result = await tool.getStorage({ key })
    if (!result || !('data' in result) || (result.errMsg && result.errMsg !== 'getStorage:ok') ||
        (result.data != null && typeof result.data !== 'string')) throw new Error('Could not read the save')
    saved = result.data || ''
  } catch (error) {
    // A failed read must never let a fresh game overwrite an existing save.
    console.warn('Read game save', error)
    report('unavailable')
    return { saved: '', write() {} }
  }

  let desired = saved
  let writing = false
  async function write(value) {
    desired = value
    if (writing || desired === saved) return
    writing = true
    try {
      while (desired !== saved) {
        const snapshot = desired
        const result = await tool.setStorage({ key, data: snapshot })
        if (!result || result.errMsg !== 'setStorage:ok') throw new Error('Storage write unconfirmed')
        saved = snapshot
      }
      report('')
    } catch (error) {
      console.warn('Write game save', error)
      report('failed')
    } finally { writing = false }
  }
  return { saved, write }
}

module.exports = { openStorage }
