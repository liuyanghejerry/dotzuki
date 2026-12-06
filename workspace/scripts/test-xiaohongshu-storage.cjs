const test = require('node:test')
const assert = require('node:assert/strict')
const { openStorage } = require('../crates/dotzuki-cli/templates/xiaohongshu/storage.js')

test('a failed or unsupported read preserves existing progress', async () => {
  let writes = 0
  for (const buildVersion of [null, 9459001, 9540001]) {
    const status = []
    const store = await openStorage({ launchOptions: { miniToolEnv: { buildVersion } },
      miniTool: { getStorage: async () => { throw Error('Read failed') }, setStorage: () => { writes++ } },
    }, 'game', state => status.push(state))
    store.write('new game')
    assert.deepEqual(status, ['unavailable'])
  }
  assert.equal(writes, 0)
})

test('coalesces overlapping saves and retries unacknowledged writes', async () => {
  const calls = [], status = []
  let finish
  const sdk = {
    getLaunchOptions: async () => ({ miniToolEnv: { buildVersion: '9460001' } }),
    getStorage: async () => ({ data: 'old' }),
    setStorage: ({ data }) => { calls.push(data); return new Promise(resolve => { finish = resolve }) },
  }
  const store = await openStorage({ miniTool: sdk }, 'game', s => status.push(s))
  assert.equal(store.saved, 'old')
  const first = store.write('one')
  await store.write('two')
  await store.write('three')
  assert.deepEqual(calls, ['one'])
  finish({ errMsg: 'setStorage:ok' })
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(calls, ['one', 'three'])
  finish({ errMsg: 'setStorage:fail' })
  await first
  assert.deepEqual(status, ['failed'])
  const retry = store.write('three')
  finish({ errMsg: 'setStorage:ok' })
  await retry
  await store.write('three')
  assert.deepEqual(calls, ['one', 'three', 'three'])
  assert.deepEqual(status, ['failed', ''])
})
