// Play an extracted tutorial ZIP in Chromium with the Mini Tool network and
// script restrictions. Pass a second directory to retain playtest screenshots.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const path = require('node:path')
const { chromium } = require('playwright-core')

async function main() {
  const root = path.resolve(process.argv[2])
  const screenshots = process.argv[3]
  if (screenshots) fs.mkdirSync(screenshots, { recursive: true })
  const server = http.createServer((req, res) => {
    const name = req.url === '/' ? 'index.html' : req.url.slice(1)
    if (!/^(index\.html|player\.js|assets\/(game|memory)-\d+\.png)$/.test(name)) {
      res.writeHead(404); res.end(); return
    }
    res.setHeader('content-type', name.endsWith('.html') ? 'text/html' :
      name.endsWith('.png') ? 'image/png' : 'application/javascript')
    res.setHeader('content-security-policy',
      "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src 'self'; connect-src 'none'")
    fs.createReadStream(path.join(root, name)).pipe(res)
  })
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve))
  let browser
  try {
    browser = await chromium.launch({ executablePath: process.env.CHROME_BIN, args: ['--mute-audio'] })
    const page = await browser.newPage({ viewport: { width: 393, height: 852 }, hasTouch: true })
    const records = new Map(), errors = []
    const key = 'dotzuki-save:Your First Game'
    page.on('pageerror', e => errors.push(e.message))
    await page.exposeFunction('readRecord', key => records.get(key) || '')
    await page.exposeFunction('writeRecord', (key, value) => { records.set(key, value) })
    await page.addInitScript(() => {
      window.WebAssembly = window.fetch = window.XMLHttpRequest = undefined
      window.xhs = { launchOptions: { miniToolEnv: { buildVersion: 9460001 } }, miniTool: {
        getStorage: async ({ key }) => ({ data: await window.readRecord(key) }),
        setStorage: async ({ key, data }) => { await window.writeRecord(key, data); return { errMsg: 'setStorage:ok' } },
      } }
      let now = Date.now(), next = 0
      const callbacks = new Map()
      Date.now = () => now
      window.requestAnimationFrame = cb => { callbacks.set(++next, cb); return next }
      window.cancelAnimationFrame = id => callbacks.delete(id)
      window.advance = count => {
        for (let i = 0; i < count; i++) {
          now += 17
          const frame = Array.from(callbacks.values())
          callbacks.clear()
          for (const cb of frame) cb(now)
        }
      }
      window.buttons = {}
      const text = CanvasRenderingContext2D.prototype.fillText
      CanvasRenderingContext2D.prototype.fillText = function (label, x, y, ...rest) {
        window.buttons[label] = { x, y }
        return text.call(this, label, x, y, ...rest)
      }
    })
    async function boot() {
      await page.goto('http://127.0.0.1:' + server.address().port)
      await page.waitForFunction(() => { window.advance(1); return !!window.buttons.A },
        null, { polling: 50, timeout: 30000 })
      assert.equal(await page.locator('#notice').textContent(), '')
    }
    async function pressA() {
      const { x, y } = await page.evaluate(() => window.buttons.A)
      await page.touchscreen.tap(x, y)
      await page.evaluate(() => window.advance(2))
    }
    async function move(label) {
      const { x, y } = await page.evaluate(label => window.buttons[label], label)
      await page.mouse.move(x, y)
      await page.mouse.down()
      await page.evaluate(() => window.advance(15))
      await page.mouse.up()
      await page.evaluate(() => window.advance(1))
    }
    async function flush() {
      await page.evaluate(() => {
        window.dispatchEvent(new Event('pagehide'))
        window.dispatchEvent(new Event('pageshow'))
      })
    }
    const save = () => JSON.parse(records.get(key) || '{}')
    const screenshot = name => screenshots && page.screenshot({ path: path.join(screenshots, name + '.png') })
    await boot()
    await screenshot('hometown')
    for (let i = 0; i < 6; i++) await pressA()
    await move('▶')
    await flush()
    await page.waitForFunction(async key => JSON.parse(await window.readRecord(key) || '{}').player?.x === 11,
      key, { polling: 50 })
    for (let i = 0; i < 160 && !save().flags?.WON_GUIDE_BATTLE; i++) {
      await pressA()
      await flush()
    }
    assert.ok(save().flags?.WON_GUIDE_BATTLE, JSON.stringify(save()))
    const won = save()
    await screenshot('victory')
    await boot()
    await move('◀')
    await flush()
    await page.waitForFunction(async ({ key, x }) => JSON.parse(await window.readRecord(key)).player.x < x,
      { key, x: won.player.x }, { polling: 50 })
    assert.ok(save().flags.WON_GUIDE_BATTLE)
    await screenshot('restored')
    assert.deepEqual(errors, [])
    console.log('Offline Mini Tool played the tutorial, won the guide battle and resumed the saved game.')
  } finally { if (browser) await browser.close(); server.close() }
}
main().catch(error => { console.error(error); process.exitCode = 1 })
