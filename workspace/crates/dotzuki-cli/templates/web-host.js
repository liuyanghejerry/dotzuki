// Shared by the exported Web player and the editor's live device preview.
// Install once per runner. Window coordinates are logical pixels before
// any CSS transform applied to the editor's simulated device.
export function installWindowHost(runner, root, canvas, options = {}) {
  if (!runner.host_event) return null
  const send = event => runner.host_event(JSON.stringify(event))
  const controller = new AbortController()
  const listen = (element, type, fn) => element.addEventListener(type, fn, { signal: controller.signal })
  const layer = document.createElement('div')
  layer.dataset.windowUi = ''
  Object.assign(layer.style, { position: options.preview ? 'absolute' : 'fixed', inset: '0',
    pointerEvents: 'none', overflow: 'hidden', zIndex: '4' })
  root.append(layer)
  const pointers = new Set()
  const pads = new Map()
  let viewport, revision = 0, dialog, composing = false, disposed = false
  let focused = true
  let previewScreen = ''
  const now = () => Math.floor(performance.now())
  const capabilities = { keyboard:true, mouse:true, back:true, audio_focus:true, text_input:true,
    gamepad:!!navigator.getGamepads, haptics:!!navigator.vibrate && !options.preview,
    orientation:!!options.rotate || !!screen.orientation?.lock }
  send({type:'capabilities', value:capabilities})
  function cancel() {
    pointers.clear()
    pads.clear()
    send({type:'cancel'})
  }
  function pointer(e) {
    if (!viewport || dialog || !focused || previewScreen) return
    const id = e.pointerId
    const phase = e.type.slice(7)
    if (phase === 'down') {
      if (e.button !== 0 || (e.target !== canvas && !layer.contains(e.target))) {
        if (pointers.size) cancel()
        return
      }
      pointers.add(id)
      root.setPointerCapture(id)
    } else if (!pointers.has(id)) return
    const r = layer.getBoundingClientRect()
    if (r.width && r.height) send({ type:'pointer', source:e.pointerType === 'mouse' ? 'mouse' : 'touch',
      id, phase, x:(e.clientX-r.left)*viewport.width/r.width, y:(e.clientY-r.top)*viewport.height/r.height, ms:now() })
    if (phase === 'up' || phase === 'cancel') pointers.delete(id)
  }
  for (const phase of ['down','move','up','cancel']) listen(root, 'pointer'+phase, pointer)
  listen(root, 'lostpointercapture', e => { if (pointers.has(e.pointerId)) cancel() })
  function focus(active) {
    if (focused === active) return
    focused = active
    if (!active) {
      cancel()
      if (dialog) { dialog.remove(); dialog = null }
    }
    send({type:'focus', active})
    options.focus?.(active)
  }
  listen(window, 'blur', () => focus(false))
  listen(window, 'focus', () => focus(!document.hidden))
  listen(document, 'visibilitychange', () => focus(!document.hidden))
  listen(window, 'keydown', e => {
    if (e.key === 'Escape' && !dialog && !e.repeat && send({type:'back'})) e.preventDefault()
  })
  function textInput(req) {
    const zh = options.zh
    dialog = document.createElement('dialog')
    const field = document.createElement('input')
    field.value = req.initial
    field.maxLength = req.limit * 2
    field.setAttribute('aria-label', zh ? '输入文字' : 'Enter text')
    const finish = value => {
      if (!dialog) return
      dialog.close()
      dialog.remove()
      dialog = null
      send({type:'text',value})
    }
    Object.assign(field.style,{display:'block',fontSize:'18px',maxWidth:'70vw',marginBottom:'12px'})
    dialog.append(field)
    for (const [label,ok] of [[zh?'取消':'Cancel',false],[zh?'确定':'OK',true]]) {
      const button = document.createElement('button')
      button.textContent = label
      Object.assign(button.style,{minHeight:'44px',minWidth:'72px'})
      button.onclick = () => finish(ok ? field.value : null)
      dialog.append(button)
    }
    dialog.oncancel = e => { e.preventDefault(); finish(null) }
    field.oncompositionstart = () => { composing = true }
    field.oncompositionend = () => { composing = false }
    field.onkeydown = e => { if (e.key === 'Enter' && !e.isComposing && !composing) finish(field.value) }
    document.body.append(dialog)
    dialog.showModal()
    field.focus()
  }
  function services() {
    for (let n=0; n<32; n++) {
      const raw = runner.next_request()
      if (!raw) break
      const req = JSON.parse(raw)
      try {
        if (req.type === 'orientation') {
          if (options.rotate) options.rotate(req.value)
          else if (req.value === 'auto') screen.orientation.unlock()
          else screen.orientation.lock(req.value).catch(() => {})
        } else if (req.type === 'haptic') navigator.vibrate?.(req.ms)
        else if (req.type === 'text_input') { composing = false; textInput(req) }
        else if (req.type === 'dismiss_keyboard') { dialog?.remove(); dialog = null }
      } catch {
        if (req.type === 'text_input') { dialog?.remove(); dialog = null; send({type:'text',value:null}) }
      }
    }
  }
  function gamepads() {
    if (!capabilities.gamepad || !focused || dialog) return
    let list
    try { list = navigator.getGamepads() } catch { return }
    const seen = new Set()
    for (const pad of list) {
      if (!pad || !pad.connected || pad.mapping !== 'standard') continue
      seen.add(pad.index)
      let mask = 0
      ;[0,1,8,9,15,14,12,13,5,4].forEach((button,bit) => {
        if (pad.buttons[button]?.pressed) mask |= 1 << bit
      })
      const [x,y] = pad.axes
      if (Math.max(Math.abs(x),Math.abs(y)) > 0.55) {
        mask |= Math.abs(x) > Math.abs(y) ? (x>0 ? 16 : 32) : (y>0 ? 128 : 64)
      }
      if (pads.get(pad.index) !== mask) {
        send({type:'buttons', source:'gamepad', id:pad.index, mask})
        pads.set(pad.index,mask)
      }
    }
    for (const id of pads.keys()) if (!seen.has(id)) {
      send({type:'buttons',source:'gamepad',id,mask:0})
      pads.delete(id)
    }
  }
  function paint(snapshot) {
    layer.replaceChildren()
    const {widgets} = snapshot
    layer.style.pointerEvents = widgets.some(w => w.modal) ? 'auto' : 'none'
    // Pixel fonts and bundled outlines share one transparent Rust texture.
    const texture = widgets.some(w=>w.font && w.font !== 'system') &&
      (previewScreen ? runner.preview_rgba?.(previewScreen,JSON.stringify(viewport)) : runner.overlay_rgba?.())
    if (texture?.length) {
      const c = document.createElement('canvas')
      c.width = Math.ceil(Math.fround(viewport.width * viewport.density))
      c.height = Math.ceil(Math.fround(viewport.height * viewport.density))
      Object.assign(c.style, { position:'absolute',inset:'0',width:'100%',height:'100%',
        background:'transparent',pointerEvents:'none',maxWidth:'none',borderRadius:'0',boxShadow:'none' })
      c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(texture), c.width,c.height),0,0)
      layer.append(c)
    }
    for (const w of widgets) {
      const elm = document.createElement('div')
      elm.dataset.widget = w.id
      const [x,y,width,height] = w.bounds
      const [cx,cy,cw,ch] = w.content
      const px = v => v+'px'
      Object.assign(elm.style,{position:'absolute',left:px(x),top:px(y),width:px(width),height:px(height),
        boxSizing:'border-box',overflow:'hidden',touchAction:'none',userSelect:'none',
        pointerEvents:w.interactive?'auto':'none',backgroundColor:texture?.length?'transparent':w.background})
      if (!texture?.length) {
        const label=document.createElement('span')
        label.textContent=w.text
        Object.assign(label.style,{position:'absolute',left:px(cx-x),top:px(cy-y),width:px(cw),height:px(ch),
          color:w.color || '#202020',fontFamily:'system-ui,sans-serif',fontSize:px(w.size),
          lineHeight:px(w.size+w.spacing),textAlign:w.align || 'left',whiteSpace:'pre-wrap',
          overflowWrap:'anywhere',overflow:'hidden',pointerEvents:'none'})
        elm.append(label)
      }
      layer.append(elm)
    }
    options.inspect?.(snapshot)
  }
  function layout(value) {
    if (JSON.stringify(value) === JSON.stringify(viewport)) return
    viewport = value
    pointers.clear()
    send({type:'viewport',value})
    revision = 0
    if (previewScreen) preview(previewScreen)
  }
  function preview(name) {
    if (previewScreen !== name) cancel()
    previewScreen = name
    revision = 0
    if (!name) return update()
    const json = runner.preview_ui(name,JSON.stringify(viewport))
    if (json) paint(JSON.parse(json))
  }
  function update() {
    if (disposed || !viewport) return
    if (pointers.size) send({type:'clock',ms:now()})
    services()
    gamepads()
    if (previewScreen) return
    const raw = runner.overlay(revision)
    if (raw) {
      const snapshot = JSON.parse(raw)
      revision = snapshot.revision
      paint(snapshot)
    }
  }
  function dispose() {
    controller.abort()
    layer.remove()
    dialog?.remove()
    if (dialog) send({type:'text',value:null})
    if (!focused) send({type:'focus',active:true})
    send({type:'detach'})
    disposed = true
  }
  return { layout, update, cancel, dispose, send, preview }
}
