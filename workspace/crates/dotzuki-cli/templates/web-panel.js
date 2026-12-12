// The viewport reports window-space segments, including zero-width seams.
// A single segment (or no API) remains one continuous safe rectangle.
function activeCreases() {
  const segments = Array.from(window.viewport?.segments ?? [])
  if (segments.length < 2 || segments.length > 3) return []
  const vertical = segments.every(r => r.top === segments[0].top)
  if (!vertical && !segments.every(r => r.left === segments[0].left)) return []
  segments.sort((a,b) => vertical ? a.left - b.left : a.top - b.top)
  return segments.slice(1).flatMap((b,i) => {
    const a = segments[i]
    const gap = vertical ? b.left - a.right : b.top - a.bottom
    if (gap < 0 || (gap === 0 && navigator.devicePosture?.type === 'continuous')) return []
    return vertical ? [a.right, a.top, gap, a.height] : [a.left, a.bottom, a.width, gap]
  })
}

export function installPanel(runner, canvas, menu, cancelPointer, zh, host, preview) {
  const root = preview?.root ?? document.body
  const events = preview ? root : window
  function element(tag, id, parent) {
    const el = document.createElement(tag)
    if (id) el.id = id
    parent.append(el)
    return el
  }
  function button(parent, text, action, style = '') {
    const el = element('button', '', parent)
    el.textContent = text
    el.dataset.action = action
    el.className = style
    return el
  }
  function place(el, x, y, w, h) {
    Object.assign(el.style, { left: x+'px', top: y+'px', width: w+'px', height: h+'px' })
  }
  const languageRoot = preview ? root : document.documentElement
  languageRoot.lang = zh ? 'zh-CN' : 'en'
  root.classList.add('adaptive')
  const safe = element('div', 'safe', root)
  const details = element('aside', 'details', root)
  const controls = element('section', 'controls', root)
  const content = element('div', 'content', controls)
  const prompt = element('div', 'prompt', content)
  const choices = element('div', 'choices', content)
  const pad = element('div', 'pad', content)
  const directions = element('div', '', pad)
  const keys = element('div', '', pad)
  for (const [label,bit] of [['▲',64],['◀',32],['▶',16],['▼',128],['B',2],['A',1]]) {
    button(bit > 2 ? directions : keys, label, 'hold', bit === 1 ? 'primary' : '').dataset.bit = bit
  }
  const actions = element('div', 'actions', controls)
  menu.dataset.action = '-4'
  let revision = 0, current, mirrored = false, large = false, tabletop = false
  let finger = null, pulse = 0
  function cancel() { finger = null; pulse = 0 }
  function layout() {
    const metrics = preview?.metrics()
    const r = metrics?.safe ?? safe.getBoundingClientRect()
    const folds = metrics?.folds ?? activeCreases()
    const rects = runner.touch_layout(new Float32Array([r.left,r.top,r.width,r.height,+mirrored,Number(metrics?.harmony ?? false),0,...folds]))
    const [x,y,w,h,cx,cy,cw,ch,dx,dy,dw,dh] = rects
    // Only a real gap between two panes makes the upper display read-only.
    // A clipped crease outside this window leaves an ordinary portrait layout.
    tabletop = cy > y + h + 0.5
    const viewport = {width:metrics?.width ?? innerWidth,height:metrics?.height ?? innerHeight,
      scene:[x,y,w,h],controls:[cx,cy,cw,ch],details:[dx,dy,dw,dh],tabletop,
      ui_scale:(large?1.25:1)*(metrics?.uiScale ?? 1),density:metrics?.density ?? Math.min(devicePixelRatio,4)}
    host?.layout(viewport)
    preview?.onLayout(viewport)
    const scale = Math.min(w/canvas.width, h/canvas.height)
    const width = canvas.width*scale, height = canvas.height*scale
    place(canvas, x+(w-width)/2, y+(h-height)/2, width,height)
    place(controls,cx,cy,cw,ch)
    place(details,dx,dy,dw,dh)
    details.hidden = !dw || !dh
    details.textContent = prompt.textContent || document.title
    prompt.hidden = !prompt.textContent || current.advance || !details.hidden
    // Keep directions reachable even on a short bottom half.
    if (!pad.hidden) {
      pad.style.flexWrap = cw < 270 ? 'wrap' : ''
      prompt.hidden = tabletop || ch < 315
      prompt.textContent = preview?.hint ?? document.querySelector('.map-hint').textContent
    }
  }
  function reshape() { cancelPointer(); layout() }
  if (!preview) {
    new ResizeObserver(reshape).observe(safe)
    addEventListener('resize', reshape)
    window.screen.orientation?.addEventListener('change', reshape)
    navigator.devicePosture?.addEventListener('change', reshape)
    window.visualViewport?.addEventListener('resize', reshape)
  }

  function update() {
    const json = runner.touch_panel(revision)
    if (!json) return
    const old = current
    const snapshot = JSON.parse(json)
    revision = snapshot.revision
    current = snapshot.panel
    cancel()
    const p = current
    controls.dataset.kind = p.kind
    prompt.textContent = p.text || (p.kind === 'menu' ? menu.textContent : '')
    choices.replaceChildren()
    actions.replaceChildren()
    pad.hidden = p.kind !== 'map' && p.kind !== 'idle'
    if (!pad.hidden) {
      const side = button(actions, zh ? '换边' : 'Swap', 'swap')
      side.setAttribute('aria-pressed', String(mirrored))
      const size = button(actions, 'Aa', 'size')
      size.setAttribute('aria-pressed', String(large))
      menu.disabled = p.kind !== 'map'
      actions.append(menu)
    } else if (p.advance) {
      button(choices, p.text, -1, 'advance')
      button(actions, zh ? '继续  ▸' : 'Continue  ▸', -1, 'primary')
    } else {
      p.rows.forEach((text, i) => {
        const row = button(choices, text, i, i === p.selected && p.enabled ? 'selected' : '')
        row.disabled = !p.enabled
      })
      if (p.back) button(actions, zh ? '返回' : 'Back', -2)
      if (p.extra) button(actions, p.extra, -3, 'primary')
    }
    layout()
    if (p.kind !== old?.kind || p.text !== old?.text) content.scrollTop = 0
    if (p.selected !== old?.selected) choices.querySelector('.selected')?.scrollIntoView({block:'nearest'})
  }
  function activate(el) {
    const action = el.dataset.action
    if (action === 'swap') {
      mirrored = !mirrored
      pad.classList.toggle('mirrored', mirrored)
      el.setAttribute('aria-pressed', String(mirrored))
      reshape()
    } else if (action === 'size') {
      large = !large
      el.setAttribute('aria-pressed', String(large))
      controls.classList.toggle('large', large)
      details.classList.toggle('large', large)
      reshape()
    } else if (action === 'hold') pulse |= Number(el.dataset.bit)
    else runner.panel_action(revision, Number(action))
  }
  // Pointer capture also delivers events over a hinge. Check the original
  // target on every move and never re-arm a cancelled finger.
  function valid(e) {
    if (!finger || e.pointerId !== finger.id) return false
    const r = finger.el.getBoundingClientRect()
    return e.clientX >= r.left && e.clientX < r.right && e.clientY >= r.top && e.clientY < r.bottom &&
      (finger.bit || Math.hypot(e.clientX-finger.x, e.clientY-finger.y) <= 8)
  }
  events.addEventListener('pointerdown', e => {
    if (!e.isPrimary || e.button !== 0) { cancel(); return }
    const el = e.target.closest('button[data-action]:enabled')
    if (!el) return
    if (host) runner.cancel_navigation()
    finger = { el, id:e.pointerId, x:e.clientX, y:e.clientY, bit:Number(el.dataset.bit)||0 }
    el.setPointerCapture(e.pointerId)
  })
  events.addEventListener('pointermove', e => { if (finger && !valid(e)) cancel() })
  events.addEventListener('pointercancel', cancel)
  events.addEventListener('pointerup', e => {
    if (valid(e) && !finger.sent) activate(finger.el)
    finger = null
  })
  controls.addEventListener('click', e => {
    if (e.detail === 0 && e.target.matches('button:enabled')) activate(e.target)
  })
  runner.enable_touch_panel()
  update()
  return { update, cancel, reshape, blocksMap: () => tabletop || pad.hidden, bits() {
    const bits = pulse | (finger?.bit ?? 0)
    if (finger?.bit) finger.sent = true
    pulse = 0
    return bits
  }}
}
