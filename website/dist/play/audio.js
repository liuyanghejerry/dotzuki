// The runner synthesizes stereo audio at 44.1 kHz. Queue a short lead so the
// audio clock can run smoothly between animation frames at different refresh rates.
export function gameAudio() {
  let context;
  let next = 0;
  const sources = new Set();

  function clear() {
    for (const node of sources) { node.onended = null; node.stop(); node.disconnect(); }
    sources.clear();
    next = 0;
  }
  function unlock() {
    const Audio = window.AudioContext || window.webkitAudioContext;
    if (!Audio) return false;
    try {
      context ??= new Audio();
      if (context.state !== "running") context.resume().catch(() => {});
      return true;
    } catch { return false; }
  }
  function feed(samples) {
    if (!samples.length || context?.state !== "running") return;
    if (next > context.currentTime + 0.18) return;
    const frames = samples.length / 2;
    const buffer = context.createBuffer(2, frames, 44100);
    for (let ch = 0; ch < 2; ch++) {
      const out = buffer.getChannelData(ch);
      for (let i = 0; i < frames; i++) out[i] = samples[2 * i + ch];
    }
    const node = context.createBufferSource();
    node.buffer = buffer;
    node.connect(context.destination);
    sources.add(node);
    node.onended = () => { sources.delete(node); node.disconnect(); };
    if (next < context.currentTime) next = context.currentTime + 0.045;
    node.start(next);
    next += buffer.duration;
  }
  return { clear, unlock, feed };
}
