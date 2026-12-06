// Schedule small batches of interleaved engine PCM on the device audio clock.
function createAudio(host) {
  let ctx = null
  let next = 0
  let unlocked = false
  let interrupted = false
  let visible = true

  function close() {
    const old = ctx
    ctx = null
    next = 0
    if (old) {
      try { Promise.resolve(old.close()).catch(console.warn) }
      catch (error) { console.warn('Close game audio', error) }
    }
  }
  function resume() {
    if (!unlocked || !visible || interrupted || typeof host.createWebAudioContext !== 'function') return
    try {
      if (!ctx) ctx = host.createWebAudioContext()
      Promise.resolve(ctx.resume()).catch(console.warn)
    } catch (error) { console.warn('Open game audio', error) }
  }
  if (typeof host.onAudioInterruptionBegin === 'function' && typeof host.onAudioInterruptionEnd === 'function') {
    host.onAudioInterruptionBegin(() => { interrupted = true; close() })
    host.onAudioInterruptionEnd(() => { interrupted = false; resume() })
  }
  return {
    touch() { if (!ctx || ctx.state === 'suspended') { unlocked = true; resume() } },
    hide() { visible = false; close() },
    show() { visible = true; resume() },
    push(pcm) {
      if (!ctx || !pcm.length || ctx.state === 'suspended') return
      const now = ctx.currentTime
      if (next > now + 0.2) return
      const frames = pcm.length / 2
      const buffer = ctx.createBuffer(2, frames, 44100)
      for (let channel = 0; channel < 2; channel++) {
        const samples = buffer.getChannelData(channel)
        for (let i = 0; i < frames; i++) samples[i] = pcm[2 * i + channel]
      }
      const node = ctx.createBufferSource()
      node.buffer = buffer
      node.connect(ctx.destination)
      next = Math.max(now + 0.015, next)
      node.start(next)
      next += frames / 44100
    },
  }
}
module.exports = { createAudio }
