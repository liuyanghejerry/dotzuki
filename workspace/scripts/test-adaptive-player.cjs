#!/usr/bin/env node
// Run against a served --web export of examples/your-first-game.
// Uses the same Playwright installation as the editor's browser tests.
const assert = require('node:assert/strict')
const { chromium } = require('../tools/dotzuki-editor/node_modules/@playwright/test')

async function test(browser, url) {
  const page = await browser.newPage({ viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true })
  const errors = []
  page.on('pageerror', err => errors.push(String(err)))
  const cdp = await page.context().newCDPSession(page)
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { top: 54, bottom: 34, left: 0, right: 0 } })
  await page.addInitScript(() => {
    Object.defineProperty(window, 'viewport', { value: { segments: [] } })
    Object.defineProperty(navigator, 'devicePosture', { value: new EventTarget() })
  })
  await page.goto(url)
  const screen = page.locator('#screen')
  const controls = page.locator('#controls')
  const advance = controls.locator('.advance')
  await advance.waitFor()
  const initial = await advance.innerText()
  assert.ok((await screen.boundingBox()).y >= 54)
  const portrait = await controls.boundingBox()
  assert.ok(portrait.y + portrait.height <= 818)

  async function pose(width, height, segments) {
    await page.setViewportSize({ width, height })
    await page.evaluate(rects => {
      window.viewport.segments = rects.map(rect => new DOMRect(...rect))
      navigator.devicePosture.dispatchEvent(new Event('change'))
    }, segments)
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))))
    const rect = await screen.boundingBox()
    assert.ok(Math.abs(rect.width - rect.height * 4 / 3) < 0.1)
    return [rect, await controls.boundingBox()]
  }
  async function shot(name) {
    if (process.env.SHOTS) await page.screenshot({path: process.env.SHOTS + '/' + name + '.png'})
  }
  await shot('phone')
  const [upper, lower] = await pose(790, 760, [[0, 0, 790, 325], [0, 363, 790, 397]])
  assert.ok(upper.y + upper.height <= 325 && lower.y >= 363)
  await shot('tabletop')
  const row = await advance.boundingBox()
  const x = row.x + row.width / 2
  const y = row.y + row.height / 2
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x, 345)
  await page.mouse.move(x, y)
  await page.mouse.up()
  await page.touchscreen.tap(x, 345)
  await page.waitForTimeout(100)
  assert.equal(await advance.innerText(), initial, 'a drag through the crease must stay cancelled')
  await page.mouse.move(x, y)
  await page.mouse.down()
  const [book, side] = await pose(862, 760, [[0, 0, 421, 760], [441, 0, 421, 760]])
  await page.mouse.up()
  assert.ok(book.x + book.width <= 421 && side.x >= 441)
  assert.equal(await advance.innerText(), initial)
  await shot('book')
  await advance.tap()
  await page.waitForFunction(text => document.querySelector('.advance')?.innerText !== text, initial)
  await advance.tap()
  await page.waitForSelector('#controls[data-kind="map"]')
  await controls.locator('[data-action="swap"]').tap()
  assert.ok((await controls.boundingBox()).x < 421)
  await controls.locator('[data-action="size"]').tap()
  await page.tap('#menu')
  await page.waitForSelector('#controls[data-kind="menu"]')
  await controls.locator('[data-action="1"]').tap()
  const back = controls.locator('[data-action="-2"]')
  await back.waitFor()
  const bag = await controls.innerText()
  const [middle, left] = await pose(1160, 760, [[0,0,380,760], [390,0,360,760], [770,0,390,760]])
  assert.ok(middle.x >= 390 && middle.x + middle.width <= 750 && left.x + left.width <= 380)
  assert.ok((await page.locator('#details').boundingBox()).x >= 770)
  await shot('trifold')
  const [flat, deck] = await pose(1160, 760, [])
  assert.ok(flat.width > middle.width && deck.x === 0)
  assert.equal(await controls.innerText(), bag)
  await shot('tablet')
  await back.tap()
  await page.waitForSelector('#controls[data-kind="menu"] [data-action="3"]')
  await controls.locator('[data-action="3"]').tap()
  await page.waitForSelector('#controls[data-kind="map"]')
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { top: 0, bottom: 20, left: 52, right: 41 } })
  const [wide, commands] = await pose(852, 393, [])
  assert.ok(commands.x >= 52 && wide.x + wide.width <= 811)
  await shot('landscape')

  // Replaying the same double tap after the panel changes must not choose a row.
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { top:54, bottom:34, left:0, right:0 } })
  const [map] = await pose(393, 852, [])
  const world = (x,y) => page.touchscreen.tap(map.x+x*map.width/320, map.y+y*map.height/240)
  await world(176,120)
  await page.waitForTimeout(200)
  if (await controls.getAttribute('data-kind') === 'map') {
    await world(168,120)
    await page.waitForTimeout(450)
    await world(176,120)
  }
  const next = controls.locator('#actions .primary[data-action="-1"]')
  await next.waitFor({timeout:4000})
  const btn = await next.boundingBox()
  const tap = () => page.touchscreen.tap(btn.x+btn.width/2,btn.y+btn.height/2)
  await tap()
  await page.waitForSelector('#controls[data-kind="choice"]')
  await tap()
  await page.waitForTimeout(180)
  assert.equal(await controls.getAttribute('data-kind'),'choice')
  assert.deepEqual(errors, [])
  await page.close()
  const desktop = await browser.newPage()
  await desktop.goto(url)
  await desktop.waitForSelector('#screen:visible')
  assert.equal(await desktop.locator('#controls').count(), 0)
  await desktop.close()
}

// Serve a source-only pack through the same export without changing the demo.
function windowProject() {
  const sources = {
    '.dotzuki-editor.json': JSON.stringify({name:'window',dataRoot:'data',game:{entryScene:'start'}}),
    'assets/scenes/start.scene': `game_scene Start {
  @storylines {
    showScene("Overlay")
    @speaker("Guide") { "Test" }
    hideScene("Overlay")
  }
}`,
    'assets/scenes/hud.gui': `screen Overlay {
  container { region = "scene" height = 80 layout = "row" modal = true
    edit = button("{name}") { on_click = "text:name" on_hold = "haptic:22" }
    go = button("Go") { on_click = "a" }
  }
}`,
  }
  const files = {}
  let offset = 0
  const body = Object.entries(sources).map(([name,value]) => {
    const bytes = Buffer.from(value)
    files[name] = {offset,size:bytes.length}
    offset += bytes.length
    return bytes
  })
  const index = Buffer.from(JSON.stringify({files}))
  const header = Buffer.alloc(12)
  header.write('DZPK')
  header.writeUInt32LE(1,4)
  header.writeUInt32LE(index.length,8)
  return Buffer.concat([header,index,...body])
}

async function services(browser,url) {
  const page = await browser.newPage({viewport:{width:393,height:852},isMobile:true,hasTouch:true})
  const errors = []
  page.on('pageerror', err => errors.push(String(err)))
  page.setDefaultTimeout(7500)
  await page.addInitScript(() => {
    window.pulses = []
    Object.defineProperty(navigator,'vibrate',{value:ms => window.pulses.push(ms)})
  })
  await page.route('**/game.dzpk', r => r.fulfill({body:windowProject()}))
  await page.goto(url)
  const edit = page.locator('[data-widget="edit"]')
  await edit.waitFor()
  await page.keyboard.press('z')
  await page.waitForTimeout(100)
  assert.ok(await edit.isVisible(), 'hardware input leaked through modal')
  const box = await edit.boundingBox()
  await page.mouse.move(box.x+20,box.y+20)
  await page.mouse.down()
  await page.waitForFunction(()=>window.pulses.length)
  await page.mouse.up()
  assert.deepEqual(await page.evaluate(()=>window.pulses),[22])
  assert.equal(await page.locator('dialog').count(),0)
  await edit.tap()
  const field = page.locator('dialog input')
  await field.fill('云舟')
  await field.press('Enter')
  await page.waitForFunction(()=>document.querySelector('[data-widget="edit"]')?.textContent === '云舟')
  await edit.tap()
  await field.fill('discard')
  await field.press('Escape')
  await field.waitFor({state:'detached'})
  assert.equal(await edit.innerText(),'云舟')
  await page.locator('[data-widget="go"]').tap()
  await edit.waitFor({state:'detached'})
  assert.deepEqual(errors,[])
  await page.close()
}

;(async () => {
  const browser = await chromium.launch({executablePath: process.env.CHROME})
  try {
    const url = process.argv[2] || 'http://127.0.0.1:8000'
    await test(browser,url)
    await services(browser,url)
    console.log('Passed portrait, horizontal and vertical folds, two creases, tablet, landscape and desktop')
  } finally { await browser.close() }
})().catch(err => { console.error(err); process.exitCode = 1 })
