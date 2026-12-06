const { createDisplay } = require('./display.js')
const { createAudio } = require('./audio.js')

function playGame(host, language, load, reportError) {
  const display = createDisplay(host)
  const audio = createAudio(host)
  const status = language === 'zh'
    ? { loading: '正在加载游戏…', failed: '游戏启动失败' }
    : { loading: 'Loading game…', failed: 'Could not start the game' }
  const step = 1000 / 59.7275
  let runner, animation, previous, lastSave, audioTicks = 0
  let visible = true, failed = false, refresh = true, elapsed = step

  function report(error) {
    failed = true
    audio.hide()
    const detail = error && (error.errMsg || error.message) || String(error)
    console.error(error)
    display.message(status.failed)
    reportError(status.failed, detail)
  }
  function schedule() {
    if (visible && runner && !failed && animation == null) animation = requestAnimationFrame(frame)
  }
  function frame() {
    animation = null
    if (!visible || failed) return
    try {
      const now = Date.now()
      if (previous != null) elapsed += Math.max(0, Math.min(now - previous, step * 4))
      previous = now
      while (elapsed >= step) {
        runner.tick(display.bits())
        if (++audioTicks === 3) {
          audio.push(runner.pcm())
          audioTicks = 0
        }
        elapsed -= step
      }
      display.present(refresh)
      refresh = false
      if (lastSave == null || now - lastSave >= 5000) { runner.save(); lastSave = now }
      schedule()
    } catch (error) { report(error) }
  }
  host.onTouchStart(event => { if (visible && !failed) { audio.touch(); display.input('start', event) } })
  host.onTouchMove(event => { if (visible) display.input('move', event) })
  host.onTouchEnd(event => { if (visible) display.input('end', event) })
  host.onTouchCancel(event => display.input('cancel', event))
  host.onHide(() => {
    visible = false
    if (animation != null) cancelAnimationFrame(animation)
    animation = null
    previous = null
    elapsed = step
    audioTicks = 0
    display.cancel()
    audio.hide()
    if (runner && !failed) { runner.pcm(); runner.save() }
  })
  host.onShow(() => { visible = true; refresh = true; if (!failed) audio.show(); schedule() })
  display.message(status.loading)
  load().then(game => {
    runner = game
    display.attach(game)
    schedule()
  }).catch(report)
}

module.exports = { playGame }
