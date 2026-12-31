// The browser worker's live-view host.
//
// The worker loads this folder as an unpacked extension into its own
// Chromium, opens host.html once, and drives it over CDP
// (`Runtime.evaluate` on `iiiLive.*`). For each viewer it captures the tab
// straight from Chromium's compositor (`chrome.tabCapture`), encodes it with
// Chromium's own WebRTC stack (hardware H.264 where the machine has it) and
// sends it peer-to-peer to the viewer: no frame ever crosses the worker or
// the iii engine, which carry only the offer and the answer.
//
// The viewer's fingers, mouse, wheel and keyboard come back on the same peer
// connection's data channels and are dispatched into the tab with
// `chrome.debugger` (CDP `Input.*`), so input skips the bus as well.
// Events the worker should hear about (a stream ended, a viewer left) go
// out through the `__iiiLiveEvent` CDP binding.
'use strict'

/** Streams by id: { id, tabId, targetId, pc, track, input, control, ... } */
const streams = new Map()
/** One capture per tab, shared by every stream of that tab (cloned tracks). */
const captures = new Map()
/** The captures on their way, by tab. */
const capturing = new Map()
/** One debugger attachment per tab, shared by every stream of that tab. */
const debuggees = new Map()

const isMac = /Mac/.test(navigator.platform)

function emit(event) {
  try {
    globalThis.__iiiLiveEvent?.(JSON.stringify(event))
  } catch {
    // The worker is not listening (a host opened by hand): nothing to tell.
  }
}

const getTargets = () => new Promise((resolve) => chrome.debugger.getTargets(resolve))

async function tabIdOf(targetId) {
  const target = (await getTargets()).find((t) => t.id === targetId)
  if (target?.tabId == null) {
    throw new Error(`no tab for target ${targetId} (incognito tabs cannot be captured)`)
  }
  return target.tabId
}

// ---------------------------------------------------------------------------
// Capture

/** Frame size cap for a CSS viewport at a density, even (H.264 needs it). */
function frameSize(width, height, density) {
  const even = (n) => Math.max(2, Math.round(n / 2) * 2)
  return { width: even(width * density), height: even(height * density) }
}

/** How long a job on a tab may take before the next has its turn and its
 * caller an error: one that never ends would hold every later stream of the
 * tab. Under the worker's own limit for a call (`CALL_TIMEOUT`), with the
 * offer's addresses to come. */
const TAB_JOB_MS = 3000

/** `work`, or an error when it takes too long; `late` gets what it brings
 * after that. */
function inTime(work, late) {
  return new Promise((resolve, reject) => {
    let over = false
    const timer = setTimeout(() => {
      over = true
      reject(new Error('Chromium did not answer for the tab in time'))
    }, TAB_JOB_MS)
    work.then(
      (value) => {
        clearTimeout(timer)
        if (over) late?.(value)
        else resolve(value)
      },
      (error) => {
        clearTimeout(timer)
        reject(error)
      },
    )
  })
}

/** Capture work runs one job at a time per tab: opening, resizing and
 * reopening a capture must never interleave. */
const tabJobs = new Map()
function onTab(tabId, job, late) {
  const next = (tabJobs.get(tabId) ?? Promise.resolve())
    .catch(() => {})
    .then(() => inTime(job(), late))
  const tail = next.catch(() => {})
  tabJobs.set(tabId, tail)
  tail.then(() => {
    if (tabJobs.get(tabId) === tail) tabJobs.delete(tabId)
  })
  return next
}

/** Without a frame rate, which the capture has already: a track with one of its
 * own leaves out a frame less than 5 ms after another, and that can be the last
 * of a page that rests from then on. */
const exactSize = (size) => ({ width: size.width, height: size.height })

/**
 * Chromium's software compositor (a machine without a GPU) turns the page
 * into YUV with the matrix of BT.601 and calls it BT.709, and a viewer that
 * believes it shows a pure green as (0, 216, 0). A GPU converts to what it
 * says. The worker knows which one its browser has (`host_url`).
 */
const MISNAMED = new URLSearchParams(location.search).has('bt601')

/** The same picture in a new frame, under the true name of its colours: that
 * is fixed when a frame is made. (A copy, 2 ms for a phone's page at density
 * 2: neither the pictures a second nor their age change by it.) */
async function trulyNamed(frame, timestamp = frame.timestamp) {
  if (frame.format !== 'I420') return frame.clone()
  const pixels = new ArrayBuffer(frame.allocationSize())
  const { width, height } = frame.visibleRect
  const colorSpace = { ...frame.colorSpace.toJSON(), matrix: 'smpte170m' }
  const layout = await frame.copyTo(pixels)
  return new VideoFrame(pixels, {
    format: 'I420',
    codedWidth: width,
    codedHeight: height,
    // The size asked for: Chromium scales a frame last, as it is encoded.
    displayWidth: frame.displayWidth,
    displayHeight: frame.displayHeight,
    layout,
    timestamp,
    colorSpace,
    transfer: [pixels],
  })
}

/** A frame for a track made here. False when the last one is still on its way:
 * it is left out then. */
function write(writer, frame) {
  if (writer.desiredSize <= 0) {
    frame.close()
    return false
  }
  writer.write(frame).catch(() => frame.close())
  return true
}

/**
 * `track`, its frames truly named. Chromium asks a capture for its picture
 * when a viewer needs one the page did not paint: once a second at rest, and
 * for a track put on a sender (`showNow`). It cannot ask a track made here,
 * so `again` sends the last picture once more, by itself at rest. (As a new
 * frame: a sender leaves out one it has had.)
 */
function namedTrack(track) {
  const generator = new MediaStreamTrackGenerator({ kind: 'video' })
  const reader = new MediaStreamTrackProcessor({ track, maxBufferSize: 1 }).readable.getReader()
  const writer = generator.writable.getWriter()
  let last = null
  let page = null
  let came = 0
  let sent = 0
  // How many more times the picture goes soon: an encoder begins anew at a
  // new size and can lose the first frame of it, a page at rest's only one.
  let soon = 0
  const send = (frame) => {
    sent = performance.now()
    // A sender that is behind gets the newest picture later, not a queue of
    // old ones: at density 2 each holds 3 MB.
    if (!write(writer, frame)) soon = Math.max(soon, 1)
  }
  const again = async () => {
    if (!last) return
    sent = performance.now()
    const from = last
    const late = Math.round((sent - came) * 1000)
    const frame = await trulyNamed(from, from.timestamp + late).catch(() => null)
    // Else the page painted meanwhile, and that went out.
    if (frame && from === last) send(frame)
    else frame?.close()
  }
  const rest = setInterval(() => {
    if (performance.now() - sent < (soon > 0 ? 90 : 1000)) return
    if (soon > 0) soon--
    again()
  }, 100)
  const run = async () => {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return
      const whole = pageOf(value)
      const frame = await trulyNamed(value).catch(() => null)
      value.close()
      if (!frame) continue
      page = whole
      const { displayWidth, displayHeight } = last ?? {}
      if (frame.displayWidth !== displayWidth || frame.displayHeight !== displayHeight) soon = 5
      last?.close()
      last = frame.clone()
      came = performance.now()
      send(frame)
    }
  }
  const size = () => last && sizeOf(last, page)
  run()
    .catch(() => {})
    .then(() => {
      clearInterval(rest)
      last?.close()
      last = null
      generator.stop()
    })
  return { track: generator, again, size }
}

/** Chromium refuses another capture of the tab ("an active stream") though
 * none is ours. One that failed half way (its page reloaded just then) holds
 * the tab for as long as the extension is loaded. `live.rs` knows the error
 * by this beginning. */
const HELD = 'the tab is held: '

/**
 * Chromium captures a tab once at a time, and lets go of a capture a moment
 * after its end (its track stopped, its host's page gone), longer on a busy
 * machine: until then it refuses another. After one of ours that failed half
 * way, a second refusal says that it will go on.
 */
async function captureTab(tabId, ceiling, fps) {
  let first = null
  let refusals = 0
  for (const wait of [50, 150, 400, 800, 0]) {
    try {
      return await captureOnce(tabId, ceiling, fps)
    } catch ({ message }) {
      first ??= message
      const refused = /active stream/.test(message)
      if (refused) refusals++
      const failedBefore = !/active stream/.test(first)
      if (!wait || (failedBefore && refusals === 2)) {
        const why = message === first ? first : `${message} (at first: ${first})`
        throw new Error(refused ? HELD + why : why)
      }
      await new Promise((resolve) => setTimeout(resolve, wait))
    }
  }
}

async function captureOnce(tabId, ceiling, fps) {
  const self = await chrome.tabs.getCurrent()
  const streamId = await chrome.tabCapture.getMediaStreamId({
    targetTabId: tabId,
    consumerTabId: self.id,
  })
  return navigator.mediaDevices.getUserMedia({
    audio: false,
    video: {
      mandatory: {
        chromeMediaSource: 'tab',
        chromeMediaSourceId: streamId,
        // A ceiling for the track's life: a later constraint can shrink
        // the picture, never grow it past this (`regrowCapture`).
        maxWidth: ceiling.width,
        maxHeight: ceiling.height,
        // A floor of another shape: Chromium then sends frames in the
        // tab's own shape (scaled to fit the ceiling) instead of a fixed
        // shape with the page letterboxed in it. A padded stream reads the
        // page's size off that shape (`padStream`).
        minWidth: 2,
        minHeight: ceiling.width === ceiling.height ? 4 : 2,
        maxFrameRate: fps,
      },
    },
  })
}

/**
 * A capture of `size` frames that can grow up to `ceiling` (frame px).
 * The ceiling is fixed for the capture's life: growing past it takes a new
 * capture, which freezes the picture for a moment (`regrowCapture`). The
 * stream opens it at the viewer's screen size, which a pane never
 * outgrows. Never larger: Chromium sizes every capture buffer to the
 * ceiling, and copying 8K buffers cost 4x the CPU and a third of the frame
 * rate (measured with a 7680x4320 ceiling).
 */
async function acquireCapture(tabId, size, fps, ceiling = size) {
  let capture = captures.get(tabId)
  if (capture?.track.readyState !== 'live') {
    // One is on its way when the job that asked for it ran out of time. Two
    // at once would refuse each other, and can leave the tab held (`HELD`).
    let coming = capturing.get(tabId)
    if (!coming) {
      coming = openCapture(tabId, size, fps, ceiling).finally(() => capturing.delete(tabId))
      capturing.set(tabId, coming)
    }
    capture = await coming
  }
  capture.refs++
  return capture
}

async function openCapture(tabId, size, fps, ceiling) {
  ceiling = {
    width: Math.max(size.width, ceiling.width),
    height: Math.max(size.height, ceiling.height),
  }
  const media = await captureTab(tabId, ceiling, fps)
  const track = media.getVideoTracks()[0]
  await track.applyConstraints(exactSize(size)).catch(() => {})
  // What the streams send: the capture itself, or the same under its true name.
  const sent = MISNAMED ? namedTrack(track) : { track }
  const capture = { tabId, track, sent, refs: 0, size, ceiling, fps }
  captures.set(tabId, capture)
  askFrames(capture)
  track.addEventListener('ended', () => {
    // The tab closed (or Chromium took the capture away): every stream of
    // it is over.
    for (const stream of streams.values()) {
      if (stream.tabId === tabId) closeStream(stream.id, 'capture-ended')
    }
  })
  return capture
}

function releaseCapture(tabId) {
  const capture = captures.get(tabId)
  if (!capture) return
  capture.refs--
  if (capture.refs <= 0) {
    captures.delete(tabId)
    capture.track.stop()
  }
}

/** Exact sizes: with only a `max`, Chromium keeps the track's old aspect
 * ratio, and a pane resized to a new shape would get letterboxed frames. */
/** A tab grown past its capture's ceiling gets a new capture, swapped into
 * every stream of it in place (the viewer keeps its connection; the old
 * picture holds for the moment the swap takes). Chromium captures a tab
 * once at a time, so the old capture ends first. */
async function regrowCapture(tabId, size) {
  const old = captures.get(tabId)
  if (!old) return
  const mine = [...streams.values()].filter((s) => s.tabId === tabId)
  for (const stream of mine) await unpad(stream)
  // Its time was up meanwhile, and the next job made another.
  if (captures.get(tabId) !== old) return
  captures.delete(tabId)
  for (const stream of mine) stream.track.stop()
  old.track.stop()
  let fresh
  try {
    fresh = await acquireCapture(tabId, size, old.fps, old.ceiling)
  } catch (error) {
    // No capture came back: end the streams so each viewer reconnects
    // or falls back to the screencast instead of holding a dead picture.
    for (const stream of mine) {
      if (streams.has(stream.id)) closeStream(stream.id, 'capture-lost')
    }
    throw error
  }
  // A viewer can stop while the new capture is acquired: only the streams
  // still open hold it, and with none left it goes straight away.
  const live = mine.filter((stream) => streams.has(stream.id))
  fresh.refs += live.length - 1
  if (fresh.refs <= 0) {
    captures.delete(tabId)
    fresh.track.stop()
    return
  }
  for (const stream of live) {
    if (captures.get(tabId) !== fresh) return
    const track = fresh.sent.track.clone()
    track.contentHint = 'motion'
    stream.track = track
    await stream.transceiver?.sender.replaceTrack(track).catch(() => {})
  }
}

async function resizeCapture(tabId, size) {
  const capture = captures.get(tabId)
  if (!capture) return
  if (size.width > capture.ceiling.width || size.height > capture.ceiling.height) {
    await regrowCapture(tabId, size)
    return
  }
  const same = capture.size.width === size.width && capture.size.height === size.height
  capture.size = size
  if (!same) await capture.track.applyConstraints(exactSize(size)).catch(() => {})
  // Of the same size too: the page may have been at another meanwhile.
  askFrames(capture)
}

/** A page at rest paints nothing: a new capture of it can have no picture at
 * all, and after a resize the last one has the size of before, or is cut out of
 * the page as it was where that had not got there yet: at the right size, and
 * for as long as the page rests. Asked again until one was made of the page in
 * its new shape and the streams have it. */
async function askFrames(capture) {
  const { size, track, sent } = capture
  for (let tries = 0; tries < 20; tries++) {
    const made = await askFrame(track)
    if (capture.size !== size || track.readyState !== 'live') return
    const got = sent.size ? sent.size() : made
    if (got && sameShape(got.page, size) && sameShape(got, size)) return
    await new Promise((resolve) => setTimeout(resolve, 60))
  }
}

/** A picture's size, and that of the picture of its whole `page` it was cut out of. */
const sizeOf = (frame, page) => ({ width: frame.displayWidth, height: frame.displayHeight, page })
const pageOf = (frame) => ({ width: frame.codedWidth, height: frame.codedHeight })

/** The size of a picture made now (`sizeOf`). Chromium makes one for whoever
 * begins to read a track, and every other reader has it as well. */
async function askFrame(track) {
  const reader = new MediaStreamTrackProcessor({ track, maxBufferSize: 1 }).readable.getReader()
  const enough = setTimeout(() => reader.cancel().catch(() => {}), 500)
  const { value } = await reader.read().catch(() => ({}))
  const size = value && sizeOf(value, pageOf(value))
  value?.close()
  clearTimeout(enough)
  reader.cancel().catch(() => {})
  return size
}

/** A stream's own track at the size of its capture. A track made here
 * (`namedTrack`) is left alone: its frames come at that size already, and
 * Chromium works out what it is asked from the last frame that went through,
 * which just after a resize has the page's old shape, and then cuts every
 * frame to that. */
async function sizeTrack(stream) {
  const capture = captures.get(stream.tabId)
  if (!capture || capture.sent.again) return
  await stream.track.applyConstraints(exactSize(capture.size)).catch(() => {})
}

/** The frames a tab's streams want: its page at the density of its sharpest
 * viewer. */
function wantedSize(tabId) {
  const mine = [...streams.values()].filter((s) => s.tabId === tabId)
  if (!mine.length) return null
  const { width, height } = mine[mine.length - 1].viewport
  return frameSize(width, height, Math.max(...mine.map((s) => s.density)))
}

/** Fit the tab when its turn comes (`job`, which does). One that ends after its
 * time was up ran beside the next, and may have left the tab at the size it
 * began with: then once more. */
function fitSoon(tabId, job = () => fitTab(tabId)) {
  return onTab(tabId, job, () => fitSoon(tabId).catch(() => {}))
}

/** Bring a tab's capture, and every stream of it, to that size. */
async function fitTab(tabId) {
  const size = wantedSize(tabId)
  if (!size) return
  await resizeCapture(tabId, size)
  for (const stream of streams.values()) if (stream.tabId === tabId) await sizeTrack(stream)
}

/**
 * Whatever goes wrong between a page that changes its size and Chromium's
 * constraints, a stream does not keep a shape that is not its page's: viewers
 * refuse such frames. Looked at now and then; what is still wrong at the next
 * look is asked for again, and after that the capture is made anew. That stops
 * the picture for a moment, and where it did not help it comes later each time
 * (`REMADE_MS`), and no more after the last until the page has another size.
 */
const LOOK_MS = 500
const REMADE_MS = [10_000, 60_000, 60_000]
/** The captures made anew for their shape, by tab: { size, times, until }. */
const remade = new Map()
chrome.tabs.onRemoved.addListener((tabId) => remade.delete(tabId))

setInterval(() => {
  for (const [tabId, capture] of captures) {
    const mine = [...streams.values()].filter((s) => s.tabId === tabId)
    const wanted = wantedSize(tabId)
    // A padded picture has a shape of its own, for the while of a drag.
    if (!wanted || mine.some((s) => s.pad) || tabJobs.has(tabId)) continue
    const asked = capture.size.width === wanted.width && capture.size.height === wanted.height
    const named = capture.sent.size
    const sent = named ? [named()] : mine.map((s) => s.track.getSettings())
    const now = performance.now()
    let before = remade.get(tabId)
    if (before && (before.size.width !== wanted.width || before.size.height !== wanted.height)) {
      remade.delete(tabId)
      before = undefined
    }
    if (asked && sent.every((size) => size && sameShape(size, wanted))) {
      capture.wrong = 0
      if (before && now >= before.until) remade.delete(tabId)
      continue
    }
    capture.wrong = (capture.wrong ?? 0) + 1
    if (capture.wrong < 2 || (before && now < before.until)) continue
    const times = before?.times ?? 0
    if (times >= REMADE_MS.length) {
      if (!before.over) emit({ event: 'reshaped', target_id: mine[0].targetId, anew: false, over: true })
      before.over = true
      continue
    }
    const anew = times > 0 || capture.wrong > 4
    emit({ event: 'reshaped', target_id: mine[0].targetId, anew })
    if (anew) remade.set(tabId, { size: wanted, times: times + 1, until: now + REMADE_MS[times] })
    onTab(tabId, async () => {
      const size = wantedSize(tabId)
      if (!size || captures.get(tabId) !== capture) return
      if (anew) return regrowCapture(tabId, size)
      // Asked in full, though it was asked before.
      capture.size = { width: 0, height: 0 }
      await fitTab(tabId)
    }).catch(() => {})
  }
}, LOOK_MS)

/** Whether frames of `size` show all of a page of `wanted` ones, at any scale.
 * (A scaled frame has even sides; unknown sizes pass.) */
function sameShape(size, wanted) {
  if (!size?.width || !size.height) return true
  const width = (size.height * wanted.width) / wanted.height
  const height = (size.width * wanted.height) / wanted.width
  const near = (a, b) => Math.abs(a - b) <= Math.max(4, b * 0.02)
  return near(size.width, width) || near(size.height, height)
}

// ---------------------------------------------------------------------------
// Input: CDP Input.* through chrome.debugger

/** In-page watcher, in its own isolated world: reports the CSS cursor under
 * the pointer and the selected text, which a remote picture cannot show, and
 * how far the page is zoomed (`scale`, for this host alone: see `onPage`). */
const WATCHER = `(() => {
  const report = (event) => { try { __iiiLiveWatch(JSON.stringify(event)) } catch {} }
  const zoomed = () => { if (self === top) report({ t: 'scale', scale: visualViewport.scale }) }
  // Also for a host that attaches to a page watched before.
  zoomed()
  if (globalThis.__iiiLiveWatching) return
  globalThis.__iiiLiveWatching = true
  visualViewport.addEventListener('resize', zoomed)
  const editable = (el) => !!el && (el.isContentEditable ||
    (el.tagName === 'TEXTAREA') ||
    (el.tagName === 'INPUT' && !/^(button|checkbox|color|file|hidden|image|radio|range|reset|submit)$/i.test(el.type)))
  const cursorOf = (event) => {
    const el = event.target instanceof Element ? event.target : null
    if (!el) return 'default'
    const css = getComputedStyle(el).cursor
    if (css && css !== 'auto') return css
    if (editable(el)) return 'text'
    if (el.closest('a[href]')) return 'pointer'
    const range = document.caretRangeFromPoint?.(event.clientX, event.clientY)
    const node = range?.startContainer
    if (node && node.nodeType === 3 && node.textContent.trim()) {
      const r = document.createRange(); r.selectNodeContents(node)
      for (const box of r.getClientRects()) {
        if (event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom) return 'text'
      }
    }
    return 'default'
  }
  let cursor = ''
  addEventListener('mousemove', (event) => {
    const next = cursorOf(event)
    if (next !== cursor) { cursor = next; report({ t: 'cursor', cursor }) }
  }, { capture: true, passive: true })
  // A field that was a password stays one here, also while it is shown.
  const secrets = new WeakSet()
  const selected = () => {
    let el = document.activeElement
    while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement
    if (el?.type === 'password') secrets.add(el)
    if (secrets.has(el)) return ''
    if (el && (el.tagName === 'TEXTAREA' || el.tagName === 'INPUT')) {
      try { return el.value.slice(el.selectionStart ?? 0, el.selectionEnd ?? 0) } catch { return '' }
    }
    return String(getSelection() ?? '')
  }
  let selection = '', timer = 0
  document.addEventListener('selectionchange', () => {
    clearTimeout(timer)
    timer = setTimeout(() => {
      const next = selected()
      if (next !== selection) { selection = next; report({ t: 'selection', text: next.slice(0, 1 << 20) }) }
    }, 30)
  }, { capture: true, passive: true })
})()`

/** The extension keeps a tab's debugger when this page closes, crashes or is
 * loaded anew: nothing that waited there (`holdFrames`) would come in, and the
 * next host could not attach. So each lets go of what one before it left. */
const freed = getTargets()
  .then((targets) => {
    const tabs = targets.filter(({ attached, tabId }) => attached && tabId)
    // Refused for a tab that only another client is on.
    return Promise.allSettled(tabs.map(({ tabId }) => chrome.debugger.detach({ tabId })))
  })
  .then(() => emit({ event: 'holds', on: false }))
  .catch(() => {})

async function attachDebugger(tabId) {
  let debuggee = debuggees.get(tabId)
  if (!debuggee) {
    debuggee = {
      tabId,
      target: { tabId },
      refs: 0,
      scale: 1,
      // For fingers over frames of other sites (see `seeFrames`).
      frames: new Map(),
      known: null,
      touches: new Set(),
      presses: new Set(),
      holds: false,
    }
    debuggees.set(tabId, debuggee)
    debuggee.ready = watchPage(debuggee)
  }
  // Counted before it is there: Chromium refuses a second attach, and two
  // viewers that come at once share the one on its way.
  debuggee.refs++
  try {
    await debuggee.ready
  } catch (error) {
    if (debuggees.get(tabId) === debuggee) debuggees.delete(tabId)
    throw error
  }
  return debuggee
}

/** Attach to the tab, and have it report what a picture cannot show. */
async function watchPage({ target }) {
  await freed
  await chrome.debugger.attach(target, '1.3')
  const send = (method, params) => chrome.debugger.sendCommand(target, method, params)
  // The watcher runs in an isolated world the page cannot see, on this
  // document and every one after it. Without `Page` on a new document gets no
  // script, and without `Runtime` its world gets no binding.
  // Sent in order and not awaited: the page's main thread answers them, and a
  // page that is busy (or stuck) must not hold the stream that shows it.
  const settle = (method, params) => void send(method, params).catch(() => {})
  settle('Page.enable')
  settle('Runtime.enable')
  settle('Runtime.addBinding', {
    name: '__iiiLiveWatch',
    executionContextName: 'iii-live',
  })
  settle('Page.addScriptToEvaluateOnNewDocument', {
    source: WATCHER,
    worldName: 'iii-live',
    runImmediately: true,
  })
  settle('Target.setAutoAttach', FRAMES)
}

/** Tells of the page's frames of other sites (see `seeFrames`), those there and
 * those to come. Nothing is asked of their sessions but to come in. */
const FRAMES = {
  autoAttach: true,
  waitForDebuggerOnStart: false,
  flatten: true,
  filter: [{ type: 'iframe' }],
}
/** The same, and those to come wait to be let in. The page's workers do too,
 * told of or not, so they are told of. */
const FRAMES_HELD = {
  ...FRAMES,
  waitForDebuggerOnStart: true,
  filter: ['iframe', 'worker', 'worklet'].map((type) => ({ type })),
}
/** How long after the last finger frames still wait: the next one is often
 * there by then. */
const HELD_AFTER_MS = 500

/**
 * A finger is on the page: a frame of another site that comes waits for
 * `letIn`. Only then, and the worker looks after this page meanwhile (`holds`):
 * nobody else lets in what waits, and without this page a payment or a login
 * would stay blank, for the agent as well.
 */
function holdFrames(debuggee) {
  if (debuggee.holds) return
  debuggee.holds = true
  tellHolds()
  chrome.debugger.sendCommand(debuggee.target, 'Target.setAutoAttach', FRAMES_HELD).catch(() => {})
}

/** The finger is gone. All of it goes off and on again: with the waiting alone
 * off, a frame that waits just then loses its session and never comes in. */
async function freeFrames(debuggee) {
  await new Promise((resolve) => setTimeout(resolve, HELD_AFTER_MS))
  await Promise.all(debuggee.touches)
  // The tab may have another by now: a viewer that went and came back.
  if (debuggees.get(debuggee.tabId) !== debuggee) return
  if (debuggee.hand || !debuggee.holds) return
  debuggee.holds = false
  // They are told of again, as new.
  debuggee.known = new Map(debuggee.frames)
  const send = (params) => chrome.debugger.sendCommand(debuggee.target, 'Target.setAutoAttach', params)
  await Promise.allSettled([send({ ...FRAMES, autoAttach: false, filter: undefined }), send(FRAMES)])
  debuggee.known = null
  tellHolds()
}

let toldHolds = false
function tellHolds() {
  const on = [...debuggees.values()].some(({ holds }) => holds)
  if (on !== toldHolds) emit({ event: 'holds', on })
  toldHolds = on
}

/** What waits comes in. */
const comeIn = (tabId, sessionId) =>
  chrome.debugger.sendCommand({ tabId, sessionId }, 'Runtime.runIfWaitingForDebugger').catch(() => {})

function detachDebugger(tabId) {
  const debuggee = debuggees.get(tabId)
  if (!debuggee) return
  debuggee.refs--
  if (debuggee.refs <= 0) {
    debuggees.delete(tabId)
    // What waits comes in with this.
    chrome.debugger.detach(debuggee.target).then(tellHolds, tellHolds)
  }
}

chrome.debugger.onEvent.addListener((source, method, params) => {
  if (method === 'Target.attachedToTarget' && params) {
    const debuggee = debuggees.get(source.tabId)
    const { sessionId, targetInfo, waitingForDebugger } = params
    if (!debuggee || targetInfo?.type !== 'iframe') {
      if (waitingForDebugger) comeIn(source.tabId, sessionId)
      return
    }
    const { frames } = debuggee
    if (frames.size >= FRAMES_MOST) {
      const all = [...frames.values()]
      frames.delete((all.find(({ box }) => box === null) ?? all[0]).id)
    }
    const id = targetInfo.targetId
    // One that waits is new, also where it is: it went to another site.
    const known = waitingForDebugger ? undefined : debuggee.known?.get(id)
    const came = waitingForDebugger || known ? 0 : performance.now()
    const frame = Object.assign(known ?? { id }, { session: sessionId, came, gone: false })
    frames.set(id, frame)
    if (!known) letIn(debuggee, frame, waitingForDebugger)
    return
  }
  if (method === 'Target.detachedFromTarget') {
    const frames = debuggees.get(source.tabId)?.frames ?? []
    for (const [id, frame] of frames) {
      if (frame.session !== params?.sessionId) continue
      frame.gone = true
      frames.delete(id)
    }
    return
  }
  // Another page: what was flicked is gone.
  if (method === 'Runtime.executionContextsCleared') debuggees.get(source.tabId)?.fling?.stop()
  if (method !== 'Runtime.bindingCalled' || params?.name !== '__iiiLiveWatch') return
  let event
  try {
    event = JSON.parse(params.payload)
  } catch {
    return
  }
  if (event.t === 'scale') {
    const debuggee = debuggees.get(source.tabId)
    if (debuggee && event.scale > 0) debuggee.scale = event.scale
    return
  }
  for (const stream of streams.values()) {
    if (stream.tabId === source.tabId) sendControl(stream, event)
  }
})

chrome.debugger.onDetach.addListener((source, reason) => {
  const debuggee = debuggees.get(source.tabId)
  if (!debuggee) return
  debuggees.delete(source.tabId)
  tellHolds()
  // Closed tab: the capture ends too and closes the streams. Anything else
  // (another client took it over): attach again so input keeps working.
  if (reason === 'target_closed') return
  const { refs, hand, fling } = debuggee
  fling?.stop()
  // The hand is gone too: the button it may hold down is let go.
  const lost = () => hand?.mouse?.leave(true)
  attachDebugger(source.tabId).then(lost, () => {})
  debuggees.get(source.tabId).refs = refs
})

/** Chromium on macOS maps editing shortcuts in AppKit, which CDP input
 * bypasses, so they are named as editing commands (as Puppeteer does). */
const MAC_COMMANDS = {
  'Meta+KeyA': ['selectAll'],
  'Meta+KeyC': ['copy'],
  'Meta+KeyX': ['cut'],
  'Meta+KeyV': ['paste'],
  'Meta+KeyZ': ['undo'],
  'Meta+Shift+KeyZ': ['redo'],
  'Meta+ArrowLeft': ['moveToBeginningOfLine'],
  'Meta+ArrowRight': ['moveToEndOfLine'],
  'Meta+ArrowUp': ['moveToBeginningOfDocument'],
  'Meta+ArrowDown': ['moveToEndOfDocument'],
  'Meta+Shift+ArrowLeft': ['moveToBeginningOfLineAndModifySelection'],
  'Meta+Shift+ArrowRight': ['moveToEndOfLineAndModifySelection'],
  'Meta+Shift+ArrowUp': ['moveToBeginningOfDocumentAndModifySelection'],
  'Meta+Shift+ArrowDown': ['moveToEndOfDocumentAndModifySelection'],
  'Alt+ArrowLeft': ['moveWordLeft'],
  'Alt+ArrowRight': ['moveWordRight'],
  'Alt+Shift+ArrowLeft': ['moveWordLeftAndModifySelection'],
  'Alt+Shift+ArrowRight': ['moveWordRightAndModifySelection'],
  'Alt+Backspace': ['deleteWordBackward'],
  'Meta+Backspace': ['deleteToBeginningOfLine'],
}

/** CDP modifier bits: Alt=1, Ctrl=2, Meta=4, Shift=8. */
function commandsFor(code, modifiers) {
  if (!isMac || !modifiers) return undefined
  const names = []
  if (modifiers & 4) names.push('Meta')
  if (modifiers & 1) names.push('Alt')
  if (modifiers & 2) names.push('Control')
  if (modifiers & 8) names.push('Shift')
  return MAC_COMMANDS[[...names, code].join('+')]
}

const BUTTONS = ['left', 'middle', 'right', 'back', 'forward']
/** The same buttons in an event's `buttons`. */
const BUTTON_BITS = [1, 4, 2, 8, 16]

/**
 * Chromium's tab capturer locks onto a steady animation: once a region has
 * repainted at a steady rate for about a second (a held scroll repaints the
 * whole viewport every frame), it captures only frames that damage that
 * region, and for 250 ms after the animation stops it drops every other
 * frame (`AnimatedContentSampler` and the oracle's halt period; nothing a
 * capture client can turn off). The page's answer to the click or key that
 * follows a scroll, a pressed button or a typed letter, damages a small rect
 * and so shows a quarter second late.
 *
 * Within that window an input is followed by a few frames of damage over
 * the whole viewport: an invisible DevTools overlay highlight, shown and
 * hidden. Those frames match the locked region, so they are captured, and
 * they carry whatever the page painted in answer.
 */
const LOCK_IN_MS = 700
const HALT_MS = 400
const PULSE_FRAMES = 8
const CLEAR = { r: 0, g: 0, b: 0, a: 0 }

async function pulseDamage(debuggee) {
  const until = performance.now() + PULSE_FRAMES * 16
  if (debuggee.pulseUntil && debuggee.pulseUntil > performance.now()) {
    debuggee.pulseUntil = until
    return
  }
  debuggee.pulseUntil = until
  const send = (method, params) =>
    chrome.debugger.sendCommand(debuggee.target, method, params).catch(() => {})
  if (!debuggee.overlay) {
    debuggee.overlay = send('DOM.enable').then(() => send('Overlay.enable'))
  }
  await debuggee.overlay
  let shown = false
  while (performance.now() < debuggee.pulseUntil) {
    shown = !shown
    if (shown) {
      send('Overlay.highlightRect', { x: 0, y: 0, width: 100000, height: 100000, color: CLEAR })
    } else {
      send('Overlay.hideHighlight')
    }
    await new Promise((resolve) => setTimeout(resolve, 16))
  }
  if (shown) send('Overlay.hideHighlight')
  debuggee.pulseUntil = 0
}

/**
 * How many moves (and, separately, wheel ticks) may be in flight at once.
 * Chromium acks a synthetic wheel or move only once the renderer has
 * handled it, about two frames later; one at a time would cap scrolling
 * and hover at half the frame rate (measured: 29 scroll updates a second
 * from 60 wheel ticks, in double-size steps). A few in flight let every
 * tick through at 60 Hz while a slow page still can't build a backlog.
 */
const IN_FLIGHT = 3

/**
 * Finger moves go out as they come: Chromium folds what a slow page has not
 * taken yet, and it reads the speed of a fling from every one of them (a hole
 * of 40 ms between two makes it think the finger had stopped). Only a page
 * that is stuck holds them back, `TOUCH_IN_FLIGHT` unanswered, and then the
 * last `TOUCH_KEPT` wait: the tenth of a second a fling is measured on.
 */
const TOUCH_IN_FLIGHT = 24
const TOUCH_KEPT = 8
/** CSS px a finger moves before it moves something (see `touch`). */
const TOUCH_SLOP = 8
const isFar = (a, b) => Math.hypot(a.x - b.x, a.y - b.y) > TOUCH_SLOP

/**
 * Fingers over a frame of another site, which has a process of its own.
 * Chromium turns the place of an injected touch into the frame's, and does it
 * once more for the gesture it reads from the touches. So a tap there clicks
 * elsewhere in the frame, or nothing, and a finger that scrolls the page and
 * comes over a frame that stays put (a consent bar) makes the page jump by
 * the frame's place. There, the hand is a mouse (see `mouseHand`). On a page
 * without such frames nothing is asked and nothing waits.
 *
 * `box` is where the frame is in the picture, and `seen` where the finger was
 * when that was asked. `still`: the finger moves and the frame doesn't, or
 * nobody knows yet.
 * `came`: when it did, until it was seen once, for one that did not wait to be
 * let in (`letIn`). `asking`: what waits for the page's answer, `FRAMES_MS` at
 * most.
 */
function seeFrames(debuggee, seen, frames) {
  const send = (method, params) => chrome.debugger.sendCommand(debuggee.target, method, params)
  const where = async (frame) => {
    const { id } = frame
    frame.owner ??= (await send('DOM.getFrameOwner', { frameId: id })).backendNodeId
    const { quads } = await send('DOM.getContentQuads', { backendNodeId: frame.owner })
    if (!quads.length) return null
    const xs = quads.flatMap((quad) => quad.filter((_, i) => i % 2 === 0))
    const ys = quads.flatMap((quad) => quad.filter((_, i) => i % 2 === 1))
    return [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)]
  }
  const note = (frame, asking, box) => {
    if (frame.asking !== asking) return
    // The page has a frame nowhere for some ms while it takes it up.
    if (!box && frame.came && performance.now() - frame.came < FRAMES_MS) {
      frame.asking = null
      return
    }
    const same = frame.box && box?.every((edge, i) => Math.abs(edge - frame.box[i]) < 1)
    if (!frame.seen || Math.hypot(seen.x - frame.seen.x, seen.y - frame.seen.y) > 1) {
      frame.still = !frame.seen || !!same
    }
    Object.assign(frame, { box, seen, came: 0, asking: null })
  }
  const now = performance.now()
  const ask = (frame) => {
    const asking = { since: now }
    Object.assign(frame, { asking, asked: now })
    // An error: it isn't drawn, or is gone.
    const asked = where(frame).then(
      (box) => note(frame, asking, box),
      () => note(frame, asking, null),
    )
    const late = new Promise((resolve) => setTimeout(resolve, FRAMES_MS))
    asking.done = Promise.race([asked, late])
    return asking.done
  }
  return Promise.all(
    frames.map((frame) => {
      const { asking } = frame
      return asking && now - asking.since < FRAMES_LOST_MS ? asking.done : ask(frame)
    }),
  )
}

/** How far a finger is from a frame, by where that was last seen. */
const awayFrom = ({ x, y }, { box }) => {
  // Not seen yet, it may be anywhere; one that isn't drawn is nowhere.
  if (!box) return box === undefined ? -1e9 : 1e9
  const [left, top, right, bottom] = box
  return Math.max(left - x, x - right, top - y, y - bottom)
}

/** For a finger that lands: resolves when it is known what is under it. On a
 * page with many frames only the nearest are waited for. */
function seeLanding(debuggee, finger) {
  const frames = [...debuggee.frames.values()]
  for (const frame of frames) frame.seen = null
  frames.sort((a, b) => awayFrom(finger, a) - awayFrom(finger, b))
  const far = frames.findIndex(({ box }, i) => i >= FRAMES_AT_ONCE && box !== undefined)
  const near = far < 0 ? frames : frames.splice(0, far)
  const known = seeFrames(debuggee, finger, near)
  if (far > 0) seeFrames(debuggee, finger, frames)
  return known
}

/** For a finger that moves: those it may soon be over at every move, and now
 * and then the ones that weren't looked at for longest. */
function seeMove(debuggee, finger) {
  const frames = [...debuggee.frames.values()]
  const near = frames.filter((frame) => awayFrom(finger, frame) < FRAMES_NEAR)
  const now = performance.now()
  if (!(now - debuggee.sawFar < FRAMES_EVERY_MS)) {
    debuggee.sawFar = now
    frames.sort((a, b) => (a.asked ?? 0) - (b.asked ?? 0))
    near.push(...frames.slice(0, FRAMES_AT_ONCE))
  }
  seeFrames(debuggee, finger, [...new Set(near)])
}

/**
 * A frame of another site that comes while a finger is on the page. Chromium
 * looks up what is under a touch only when the page has painted next, so the
 * touches on their way as the frame shows would be read as places in it, and
 * the page jump by its place. So Chromium has the frame wait with its document
 * (`holdFrames`: nothing of it shows, and no touch goes to it),
 * until it is known where it is, a finger over it is a mouse, and the touches
 * sent before that are answered. What may still be a tap, or a pinch, ends
 * first. One that is nowhere may show at any moment (a bar that hides until it
 * has loaded): it waits for the finger to leave. A page that is stuck keeps its
 * frames waiting, but could not show them either. Without a finger on the page
 * they come at once.
 */
async function letIn(debuggee, frame, held) {
  const waits = () => {
    const { hand } = debuggee
    if (!hand || hand.mouse || frame.gone || debuggees.get(debuggee.tabId) !== debuggee) return false
    // `trail` is empty with several fingers.
    if (!frame.box || !hand.trail.length) return true
    return !!hand.landed && isOver(hand, frame, hand.last)
  }
  try {
    do {
      // Soon again, for the page has it nowhere for some ms while it takes it
      // up; then now and then: many never show. A finger that moves asks too.
      for (let pause = 16; waits(); pause = FRAMES_EVERY_MS) {
        const { last, landed } = debuggee.hand
        if (!(performance.now() - frame.asked < pause)) await seeFrames(debuggee, last ?? landed, [frame])
        if (waits()) await new Promise((resolve) => setTimeout(resolve, pause))
      }
      debuggee.hand?.leaves?.(frame)
      await Promise.all(debuggee.touches)
    } while (waits())
  } finally {
    if (held) comeIn(debuggee.tabId, frame.session)
  }
}

/** Whether a finger is over a frame of another site, as that was last seen.
 * One that moves went on while the page answered, and so did the finger: it is
 * where that was when it asked. Without an answer, the frame is where it was. */
function isOver({ covered }, frame, finger) {
  const { box, still, seen } = frame
  if (!box || covered.has(frame)) return false
  const { x, y } = still ? finger : (seen ?? finger)
  return x >= box[0] && y >= box[1] && x < box[2] && y < box[3]
}

/** The first of the frames of other sites that a finger is over. */
function frameUnder({ frames, hand }, finger) {
  for (const frame of frames.values()) if (isOver(hand, frame, finger)) return frame
  return null
}

/** A finger landed where a frame is: on the frame, or on something of the
 * page's that lies over it (a menu, a carousel over a map)? That takes fingers
 * as the rest of the page does, until the last one goes. Not asked again on
 * their way: a finger that comes over a frame cannot wait for the answer. */
async function seeCover(debuggee, hand, frame, { x, y }) {
  const send = (method, params) => chrome.debugger.sendCommand(debuggee.target, method, params)
  try {
    const { cssVisualViewport: view } = await send('Page.getLayoutMetrics')
    const at = { x: Math.floor(view.pageX + x), y: Math.floor(view.pageY + y) }
    const { backendNodeId } = await send('DOM.getNodeForLocation', at)
    if (backendNodeId !== frame.owner) hand.covered.add(frame)
  } catch {
    // Nothing there, or the page is on its way out.
  }
}

const within = (value, least, most) => Math.min(Math.max(value, least), most)

/** How long a finger that lands waits to know what is under it. A page that
 * takes longer is stuck, and gets the touch as it comes. */
const FRAMES_MS = 150
/** One without an answer for this long is asked again. */
const FRAMES_LOST_MS = 1000
/** While a finger moves: from how near (px) a frame is looked at every time,
 * and how often others are. */
const FRAMES_NEAR = 100
const FRAMES_EVERY_MS = 100
/** How many are looked at then, and waited for when a finger lands. */
const FRAMES_AT_ONCE = 32
/** How many are followed: with more, those not drawn go, then the first. */
const FRAMES_MOST = 200
/** A finger that rests this long over a frame of another site holds the
 * button down, for what is pressed and held, or dragged. */
const HOLD_MS = 500
/** The momentum of a flick there: how fast it fades, and over how long the
 * finger's speed is read. */
const FADE_MS = 325
const SPEED_MS = 100

/** The fingers of a message as CDP takes them. */
function touchPoints(list) {
  if (!Array.isArray(list)) return []
  return list
    .filter((point) => Array.isArray(point) && point.length >= 3 && point.every(Number.isFinite))
    .slice(0, 10)
    .map(([id, x, y]) => ({ id, x, y }))
}

/**
 * The hand on a tab: whose fingers are on the page, and its clock. One at a
 * time per tab: Chromium has one touch screen per debugger, and reads each
 * event as the whole of it, so two viewers' fingers in turn would lift each
 * other's. The first to touch keeps the page until its last finger goes.
 *
 * `begin`: this event may start a gesture. Null when the fingers are not
 * this stream's to move.
 */
function takeHand(stream, begin) {
  const debuggee = debuggees.get(stream.tabId)
  if (!debuggee) return null
  if (debuggee.hand) return debuggee.hand.stream === stream ? debuggee.hand : null
  if (!begin) return null
  let offset = Infinity
  let last = 0
  debuggee.hand = {
    stream,
    /** The fingers left when one of several was lifted, until they move. */
    left: null,
    /** Moves that wait for a slot (`TOUCH_IN_FLIGHT`): they go with the hand. */
    moves: [],
    /** The page has its touches. */
    down: false,
    // The rest is for a page with frames of other sites (see `seeFrames`).
    /** What came while the frames under the fingers were looked up. */
    waiting: null,
    /** What the fingers are over such a frame. */
    mouse: null,
    /** Where one finger went in the last `SPEED_MS`. */
    trail: [],
    /** Where it landed, until it goes further than a tap does. */
    landed: null,
    /** Where the page last had it. */
    last: undefined,
    /** Where the only finger landed, for a film of the page (`tapped`); null once
     * it is no tap. */
    tap: undefined,
    /** A frame comes in under it: it leaves the page's touches (`letIn`). */
    leaves: null,
    /** When the first finger landed. */
    since: performance.now(),
    /** The frames with something over them (`seeCover`). */
    covered: new Set(),
    /**
     * When the fingers moved, on this machine's clock, from the time the
     * device gave (`ts`, ms from any origin): the distances are the
     * device's, so a packet that comes late does not change the speed of a
     * fling. Never later than now: a first packet slower than the ones after
     * it (a radio waking up) would put those in the future, and Chromium
     * draws a scroll from there as if the finger were still behind.
     * `performance`, not `Date`: Chromium's event clock stands still while
     * the machine sleeps.
     */
    time(ts) {
      const now = performance.now()
      if (!Number.isFinite(ts)) ts = now - (offset === Infinity ? 0 : offset)
      offset = Math.min(offset, now - ts)
      last = Math.max(last, offset + ts)
      return (performance.timeOrigin + last) / 1000
    },
  }
  holdFrames(debuggee)
  return debuggee.hand
}

/** The hand leaves the page: its last finger was lifted (`touchEnd`), or the
 * gesture is off (`touchCancel`: the viewer took it, or went away).
 * Resolves once the page has it; undefined when there was no finger. */
function dropHand(stream, type = 'touchCancel', timestamp = undefined) {
  const debuggee = debuggees.get(stream.tabId)
  if (debuggee?.hand?.stream !== stream) return undefined
  const { mouse, down } = debuggee.hand
  debuggee.hand = null
  freeFrames(debuggee)
  if (mouse) return mouse.leave(type === 'touchCancel', timestamp)
  if (!down) return undefined
  return dispatchTouch(debuggee, type, [], timestamp)
}

/** A touch for the page. Resolves once the page has it; `letIn` waits for all
 * that are on their way, but not for an answer that went with its page. */
function dispatchTouch({ target, touches }, type, touchPoints, timestamp) {
  const sent = chrome.debugger
    .sendCommand(target, 'Input.dispatchTouchEvent', { type, touchPoints, timestamp })
    .catch(() => {})
  onItsWay(touches, sent)
  return sent
}

/** `sent` is one of `all` until the page has answered, or would have. */
function onItsWay(all, sent) {
  const lost = new Promise((resolve) => setTimeout(resolve, FRAMES_LOST_MS))
  const known = Promise.race([sent, lost])
  all.add(known)
  known.then(() => all.delete(known))
}

/** The viewer is gone, or may be: fingers, mouse buttons and keys it holds
 * leave the page, which would feel them held for good. (A button where the
 * mouse was last, as if the person had let go there.) What another viewer of
 * the tab holds as well stays down. Resolves once the page has it; undefined
 * when it held nothing. */
function letGo(stream) {
  stream.forget?.()
  const debuggee = debuggees.get(stream.tabId)
  if (debuggee?.fling?.stream === stream) debuggee.fling.stop()
  const { buttons, keys, at } = stream.held
  const others = [...streams.values()].filter((s) => s !== stream && s.tabId === stream.tabId)
  const theirs = new Set(others.flatMap((other) => [...other.held.buttons]))
  const sent = [dropHand(stream)]
  const send = (method, params) =>
    sent.push(chrome.debugger.sendCommand({ tabId: stream.tabId }, method, params).catch(() => {}))
  for (const button of [...buttons]) {
    buttons.delete(button)
    if (theirs.has(button)) continue
    send('Input.dispatchMouseEvent', {
      type: 'mouseReleased',
      ...at,
      button: BUTTONS[button] ?? 'left',
      buttons: [...buttons, ...theirs].reduce((bits, held) => bits | BUTTON_BITS[held], 0),
      clickCount: 1,
    })
  }
  // The last pressed goes first, as from a hand: a shortcut's modifier after
  // its letter.
  for (const [name, key] of [...keys].reverse()) {
    if (others.some((other) => other.held.keys.has(name))) continue
    send('Input.dispatchKeyEvent', { ...key, type: 'keyUp' })
  }
  keys.clear()
  const all = sent.filter(Boolean)
  return all.length ? Promise.all(all) : undefined
}

/** The pictures the worker takes, by id, from when it asks until they are over;
 * and the one of each tab that a press there waits for. */
const pictures = new Map()
const posing = new Map()
/** The longest that a press and a picture wait for each other, both from when
 * the picture is asked for. */
const POSE_MS = 500

/**
 * A picture can take a page to another scale for a moment, and what is pressed
 * meanwhile lands elsewhere than the person put it (`session/pose.rs`, which
 * keeps an agent's clicks out of it). So a press and a finger that lands wait
 * until it is `posed`, and the picture waits for those on the page already:
 * the worker takes it once this is back.
 */
async function pose({ target_id: targetId, picture }) {
  const tabId = [...streams.values()].find((stream) => stream.targetId === targetId)?.tabId
  if (tabId == null) return
  const one = { tabId, over: false }
  one.ended = new Promise((resolve) => {
    one.end = () => {
      one.over = true
      pictures.delete(picture)
      if (posing.get(tabId) === one) {
        posing.delete(tabId)
        for (const stream of streams.values()) if (stream.tabId === tabId) stream.goOn?.()
      }
      resolve()
    }
  })
  pictures.set(picture, one)
  // Of a page that is stuck, or a worker that is gone, nobody hears the end.
  setTimeout(one.end, POSE_MS)
  // What waited for the one before goes first. This one may be over by then:
  // the worker takes it without an answer, too.
  while (!one.over && posing.has(tabId)) await posing.get(tabId).ended
  if (one.over) return
  posing.set(tabId, one)
  const pressed = () => {
    const { hand, touches, presses } = debuggees.get(tabId) ?? {}
    // Without an answer to its last touch the page makes no click of a tap.
    if (hand || touches?.size || presses?.size) return true
    return [...streams.values()].some((one) => one.tabId === tabId && one.held.buttons.size)
  }
  while (!one.over && pressed()) await new Promise((resolve) => setTimeout(resolve, 8))
}

/** The picture is taken. Over frames of other sites it still counts until the
 * page has painted again. */
async function posed({ picture }) {
  const one = pictures.get(picture)
  if (!one) return
  const { frames, target } = debuggees.get(one.tabId) ?? {}
  if (frames?.size) {
    // Two are not always enough for the browser to have the first of them. A
    // page that nobody sees paints none.
    const expression = `document.hidden || new Promise((painted) => {
      const next = (left) => requestAnimationFrame(() => (left ? next(left - 1) : painted()))
      next(2)
    })`
    try {
      const params = { expression, awaitPromise: true }
      await chrome.debugger.sendCommand(target, 'Runtime.evaluate', params)
    } catch {
      // The page is gone, and nobody presses there.
    }
  }
  one.end()
}

/** A wheel that turns is told of this often. */
const WHEEL_MS = 5000

/** What a person wrote is in the page within this long after what was before
 * it, or what comes next no longer waits. */
const WRITTEN_MS = 1000

/**
 * The input pump of one stream. Ordered events (buttons, keys, text) are
 * dispatched at once and never awaited one by one: chrome.debugger keeps
 * them in order, and awaiting each would cost a renderer frame per event.
 * Moves and wheel ticks are the high-frequency ones: up to `IN_FLIGHT` of
 * each go out unanswered; past that the next move replaces the waiting one
 * (newest wins) and wheel deltas add up, so a burst never queues behind
 * itself.
 */
function inputPump(stream) {
  const send = (method, params) =>
    chrome.debugger.sendCommand({ tabId: stream.tabId }, method, params)

  /** A point of the picture as CDP takes it: CDP multiplies by the page's
   * zoom (a pinch, or a page wider than the phone it is shown on), and the
   * picture is already zoomed. */
  const onPage = ({ x, y }) => {
    const scale = debuggees.get(stream.tabId)?.scale ?? 1
    return { x: x / scale, y: y / scale }
  }

  /** A lane of one kind of event: `merge(waiting, next)` folds a burst. */
  const lane = (merge, most = IN_FLIGHT) => {
    let busy = 0
    let waiting = null
    const go = (params) => {
      if (busy >= most) {
        waiting = waiting ? merge(waiting, params) : params
        return
      }
      busy++
      send('Input.dispatchMouseEvent', params)
        .catch(() => {})
        .finally(() => {
          busy--
          const next = waiting
          waiting = null
          if (next) go(next)
        })
    }
    go.drop = () => {
      waiting = null
    }
    return go
  }
  /** A mouse button for the page, which has it once this resolves. */
  const sendButton = (params) => {
    const sent = send('Input.dispatchMouseEvent', params).catch(() => {})
    const { presses } = debuggees.get(stream.tabId) ?? {}
    if (presses) onItsWay(presses, sent)
    return sent
  }
  const move = lane((_, next) => next)
  // A wheel run: ticks less than a frame or two apart. A long one locks
  // the capturer onto the scroll (see `pulseDamage`).
  let runStart = 0
  let lastWheel = 0
  const kick = () => {
    const now = performance.now()
    if (now - lastWheel > HALT_MS || lastWheel - runStart < LOCK_IN_MS) return
    const debuggee = debuggees.get(stream.tabId)
    if (debuggee) pulseDamage(debuggee)
  }
  const turns = (waiting, next) => ({
    ...next,
    deltaX: waiting.deltaX + next.deltaX,
    deltaY: waiting.deltaY + next.deltaY,
  })
  const wheelLane = lane(turns)
  /** Over a frame of another site, one at a time: what the frame has no use
   * for goes on to the page, and a second one meanwhile loses it. */
  const frameWheelLane = lane(turns, 1)
  const wheel = (params, turn = wheelLane) => {
    const now = performance.now()
    if (now - lastWheel > 100) runStart = now
    lastWheel = now
    turn(params)
  }

  const sendTouch = (type, touchPoints, timestamp) => {
    const debuggee = debuggees.get(stream.tabId)
    return debuggee ? dispatchTouch(debuggee, type, touchPoints, timestamp) : Promise.resolve()
  }
  let touchesOut = 0
  /** The moves that wait go as slots come free, and all of them before what
   * comes after them (`all`). */
  const flushMoves = (all) => {
    const hand = debuggees.get(stream.tabId)?.hand
    if (hand?.stream !== stream) return
    const slots = all ? hand.moves.length : Math.max(0, TOUCH_IN_FLIGHT - touchesOut)
    for (const [points, timestamp] of hand.moves.splice(0, slots)) moveFingers(points, timestamp)
  }
  const moveFingers = (points, timestamp) => {
    touchesOut++
    sendTouch('touchMove', points, timestamp).finally(() => {
      touchesOut--
      flushMoves(false)
    })
  }
  /** A finger of several left, and the others went on: `left`, where they
   * were then. CDP lifts all or none, so all are lifted and those that are
   * still there touch again. */
  const touchAgain = (left, timestamp) => {
    sendTouch('touchEnd', [], timestamp)
    sendTouch('touchStart', left, timestamp)
  }
  /**
   * A hand over a frame of another site (see `seeFrames`), as a mouse: a tap
   * clicks, a drag turns the wheel, which goes on for a while after a flick,
   * and a finger that rests holds the button down. `frame`: the one it landed
   * on. Without one it came over a frame from the page, or stopped a flick,
   * and only scrolls: the wheel turns at `at`, still outside the frame.
   */
  const mouseHand = (hand, { x, y }, frame) => {
    let at = { x, y }
    let box = frame?.box
    const { trail } = hand
    let scrolls = !frame
    let pressed = false
    /** Where the fingers were, between them; null when one came or left. */
    let last = at
    let count = 1
    const button = (type, point) => {
      stream.held.at = point
      if (type === 'mousePressed') stream.held.buttons.add(0)
      else stream.held.buttons.delete(0)
      const buttons = type === 'mousePressed' ? 1 : 0
      return sendButton({ type, ...point, button: 'left', buttons, clickCount: 1 })
    }
    const press = () => {
      move.drop()
      send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...at }).catch(() => {})
      button('mousePressed', at)
    }
    const rest = setTimeout(() => {
      if (scrolls || frame.gone || debuggees.get(stream.tabId)?.hand !== hand) return
      pressed = true
      press()
    }, Math.max(0, HOLD_MS - (performance.now() - hand.since)))
    /** The content follows the finger by (dx, dy). CDP scales the place of a
     * wheel by the page's zoom, and not how far it turns. */
    const scroll = (dx, dy) => {
      const debuggee = debuggees.get(stream.tabId)
      if (!debuggee || (!dx && !dy)) return
      if (box) seeFrames(debuggee, at, [frame])
      const { scale } = debuggee
      // On the page, such a frame may come under it at any moment.
      wheel({ type: 'mouseWheel', ...at, deltaX: -dx * scale, deltaY: -dy * scale }, frameWheelLane)
    }
    /** When it is the page that scrolls, the wheel goes with the frame, or
     * the next thing that scrolls and comes under it would take it over. */
    const follow = () => {
      if (!box || !frame.box) return
      const { width, height } = stream.viewport
      const scale = debuggees.get(stream.tabId)?.scale ?? 1
      at = {
        x: within(at.x + frame.box[0] - box[0], 1, width / scale - 1),
        y: within(at.y + frame.box[1] - box[1], 1, height / scale - 1),
      }
      box = frame.box
    }
    const fling = () => {
      const debuggee = debuggees.get(stream.tabId)
      const [first, end] = [trail[0], trail.at(-1)]
      if (!debuggee || !(end?.time > first.time)) return
      const speed = [end.x - first.x, end.y - first.y].map((far) => far / (end.time - first.time))
      const far = Math.hypot(...speed) * FADE_MS
      if (far < 10) return
      const from = performance.now()
      let gone = 0
      const timer = setInterval(() => {
        const faded = 1 - Math.exp((from - performance.now()) / FADE_MS)
        follow()
        scroll(...speed.map((one) => one * FADE_MS * (faded - gone)))
        gone = faded
        if (far * (1 - faded) < 3) stop()
      }, 16)
      const stop = () => {
        clearInterval(timer)
        debuggee.fling = null
      }
      debuggee.fling = {
        stream,
        stop() {
          stop()
          frameWheelLane.drop()
        },
      }
    }
    return {
      move(points) {
        const x = points.reduce((sum, point) => sum + point.x, 0) / points.length
        const y = points.reduce((sum, point) => sum + point.y, 0) / points.length
        if (points.length !== count) last = null
        count = points.length
        if (count > 1) scrolls = true
        if (pressed) {
          // A second finger moves nothing, nor does the first one's leaving.
          if (count === 1 && last) at = { x: at.x + x - last.x, y: at.y + y - last.y }
          last = count === 1 ? { x, y } : null
          stream.held.at = at
          move({ type: 'mouseMoved', ...at, button: 'left', buttons: 1 })
          return
        }
        if (!scrolls && Math.hypot(x - at.x, y - at.y) <= TOUCH_SLOP) return
        // The way to where it starts to scroll is not scrolled, as by touch.
        if (scrolls && last) scroll(x - last.x, y - last.y)
        scrolls = true
        // The wheel stays over the frame.
        if (box) {
          box = frame.box ?? box
          at = { x: within(x, box[0] + 1, box[2] - 1), y: within(y, box[1] + 1, box[3] - 1) }
        }
        last = { x, y }
      },
      /** One of the fingers left: another that lands elsewhere is as far from
       * where it was, which nobody scrolled. */
      fewer() {
        count = 0
      },
      /** The last finger left (`off`: the gesture is off). */
      leave(off, timestamp) {
        clearTimeout(rest)
        if (pressed) {
          move.drop()
          return button('mouseReleased', stream.held.at)
        }
        if (off) {
          frameWheelLane.drop()
          return undefined
        }
        if (scrolls) {
          if (timestamp * 1000 - trail.at(-1)?.time < SPEED_MS / 2) fling()
          return undefined
        }
        if (frame.gone) return undefined
        press()
        const done = button('mouseReleased', at)
        kick()
        return done
      },
    }
  }

  /** Fingers (see `takeHand`): every message names those still on the page. */
  const touch = ({ k: kind, p, ts }) => {
    const points = touchPoints(p).map((point) => ({ ...point, ...onPage(point) }))
    const begins = kind === 's' && points.length > 0
    const hand = takeHand(stream, begins)
    if (!hand) return
    const debuggee = debuggees.get(stream.tabId)
    hand.leaves ??= (frame) => {
      if (hand.down && !hand.mouse && isOver(hand, frame, hand.last)) leaveTouches(hand)
    }
    const timestamp = hand.time(ts)
    const [finger] = points
    if (begins && hand.tap === undefined) hand.tap = debuggee.fling ? null : { ...finger, page: stream.viewport }
    if (hand.tap && finger && (points.length > 1 || isFar(finger, hand.tap))) hand.tap = null
    if (hand.tap && kind === 'e' && !finger) {
      const { x, y, page } = hand.tap
      tapped({ x: x * debuggee.scale, y: y * debuggee.scale, page })
    }
    if (debuggee.fling && begins) {
      // A finger that stops a flick clicks nothing.
      debuggee.fling.stop()
      hand.mouse ??= mouseHand(hand, points[0], null)
    }
    if (begins) hand.landed ??= points[0]
    if (hand.waiting) {
      hand.waiting.push([kind, points, timestamp])
      return
    }
    if (!begins || hand.mouse || !debuggee.frames.size) {
      fingers(hand, kind, points, timestamp)
      return
    }
    hand.waiting = [[kind, points, timestamp]]
    // Attached again meanwhile, the page has none of this hand's fingers.
    const here = () => debuggees.get(stream.tabId) === debuggee && debuggee.hand === hand
    const known = seeLanding(debuggee, points[0]).then(() => {
      if (!here()) return undefined
      return Promise.all(
        points.map((point) => {
          const frame = frameUnder(debuggee, point)
          return frame && seeCover(debuggee, hand, frame, point)
        }),
      )
    })
    const late = new Promise((resolve) => setTimeout(resolve, FRAMES_MS))
    Promise.race([known, late]).then(() => {
      const came = hand.waiting
      hand.waiting = null
      for (const one of came) if (here()) fingers(hand, ...one)
    })
  }

  /** The page's touches are over for a finger that scrolls: a frame of another
   * site is where it is now. The wheel goes on from there. */
  const leaveTouches = (hand, timestamp) => {
    flushMoves(true)
    sendTouch('touchCancel', [], timestamp)
    hand.mouse = mouseHand(hand, hand.last, null)
  }

  /** Fingers that landed or moved: true when they were not for the page's
   * touches, because of a frame of another site. */
  const overFrames = (hand, kind, points, timestamp) => {
    const debuggee = debuggees.get(stream.tabId)
    const [finger] = points
    // Written down on every page: such a frame may come later.
    const { trail, landed, last = landed } = hand
    const time = timestamp * 1000
    if (points.length > 1) trail.length = 0
    else trail.push({ ...finger, time })
    while (trail.length && time - trail[0].time > SPEED_MS) trail.shift()
    if (landed && Math.hypot(finger.x - landed.x, finger.y - landed.y) > TOUCH_SLOP) {
      hand.landed = null
    }
    hand.last = finger
    if (!hand.mouse && !debuggee.frames.size) return false
    if (hand.mouse) {
      hand.mouse.move(points)
      return true
    }
    if (kind === 's') {
      const frame = points.map((point) => frameUnder(debuggee, point)).find(Boolean)
      if (!frame) return false
      flushMoves(true)
      if (hand.down) sendTouch('touchCancel', [], timestamp)
      hand.mouse = mouseHand(hand, finger, points.length > 1 ? null : frame)
      return true
    }
    // Fingers that both landed on the page keep what is under them.
    if (points.length > 1) return false
    seeMove(debuggee, finger)
    // One that came unasked may be under the finger: known in a moment.
    const now = performance.now()
    const came = [...debuggee.frames.values()].some((one) => one.came && now - one.came < FRAMES_MS)
    const over = !came && frameUnder(debuggee, finger)
    if (!came && !over) return false
    // Not for the page: the next one starts from where the page left off.
    hand.last = last
    // Still a tap, of what it landed on.
    if (came || hand.landed) return true
    leaveTouches(hand, timestamp)
    hand.mouse.move(points)
    return true
  }

  /** When one finger of several leaves, nothing goes out until the others do
   * something, for if they only leave too, a moment later as they do after a
   * pinch, touching again would make a tap of it.
   * No `kick` here: a tap after a finger's scroll shows as soon as one at
   * rest does (74 ms), and the pulse only made it later (131 ms). */
  const fingers = (hand, kind, points, timestamp) => {
    if (points.length && (kind === 's' || kind === 'm') && overFrames(hand, kind, points, timestamp)) {
      return
    }
    if (hand.mouse) {
      if (!points.length || kind === 'c') {
        dropHand(stream, kind === 'e' ? 'touchEnd' : 'touchCancel', timestamp)
      } else if (kind === 'e') {
        hand.mouse.fewer()
      }
      return
    }
    if (kind === 'm') {
      if (!points.length) return
      if (hand.left) {
        const was = new Map(hand.left.map((point) => [point.id, point]))
        const moved = points.some(({ id, x, y }) => {
          const from = was.get(id)
          return !from || Math.hypot(x - from.x, y - from.y) > TOUCH_SLOP
        })
        if (!moved) return
        touchAgain(hand.left, timestamp)
        hand.left = null
      }
      if (touchesOut < TOUCH_IN_FLIGHT) moveFingers(points, timestamp)
      else hand.moves = [...hand.moves, [points, timestamp]].slice(-TOUCH_KEPT)
      return
    }
    flushMoves(true)
    if (kind === 's' && points.length) {
      if (hand.left) touchAgain(points, timestamp)
      else sendTouch('touchStart', points, timestamp)
      hand.down = true
      hand.left = null
    } else if (kind === 'e' && points.length) {
      hand.left = points
    } else {
      dropHand(stream, kind === 'e' ? 'touchEnd' : 'touchCancel', timestamp)
    }
  }

  /** What a person writes in a field goes to the worker, which puts it in the
   * page (`field.rs`). What comes after it waits until it is there, or it
   * would be before: Enter would send a form without its last letters. */
  let batches = 0
  /** The newest batch, until it is there: those before it are, too. */
  let writing = 0
  let patience = 0
  let after = []
  /** A press also waits for a picture (`pose`), and all that follows for it. */
  const waits = ({ t, k }) => {
    if (writing) return t !== 'e'
    if (!posing.has(stream.tabId)) return false
    if (t === 't') return k === 's' && !debuggees.get(stream.tabId)?.hand
    return t === 'd' && !stream.held.buttons.size
  }
  stream.goOn = () => {
    while (stream.inputAllowed && after.length && !waits(after[0])) give(after.shift())
  }
  const written = () => {
    clearTimeout(patience)
    writing = 0
    stream.goOn()
  }
  const wait = () => {
    clearTimeout(patience)
    patience = setTimeout(written, WRITTEN_MS)
  }
  stream.applied = (batch) => {
    if (!writing) return
    if (batch === writing) written()
    else wait()
  }
  /** The viewer is gone: what still waited would hold a key for good. */
  stream.forget = () => {
    after = []
  }
  const write = ({ f: field, e: edits }) => {
    if (typeof field !== 'string' || !Array.isArray(edits)) return
    writing = ++batches
    wait()
    emit({ event: 'edit', stream_id: stream.id, batch: writing, field, edits })
  }
  /** `touch`, `key`, `wheel`, or `up` for the end of one. */
  const pressed = (what) => emit({ event: 'pressed', stream_id: stream.id, what })
  /** What was pressed there was let go without a move: a film of the page shows
   * where. As parts of the picture, and of what size the page was as it was
   * pressed: it may have another by now. */
  const tapped = ({ x, y, page: { width, height } }) =>
    emit({ event: 'tapped', stream_id: stream.id, x: x / width, y: y / height, width, height })
  /** Where the mouse was pressed, until it is dragged. */
  let clicks = null
  let turned = -Infinity

  const take = (message) => {
    if (!stream.inputAllowed) return
    if (after.length || waits(message)) after.push(message)
    else give(message)
  }

  const give = (message) => {
    const modifiers = message.m | 0
    const { held } = stream
    if (Number.isFinite(message.x)) held.at = onPage(message)
    switch (message.t) {
      case 'e':
        write(message)
        kick()
        return
      case 't':
        if (message.k !== 'm') pressed(message.k === 's' ? 'touch' : 'up')
        touch(message)
        return
      case 'm':
        if (clicks && isFar(message, clicks)) clicks = null
        move({
          type: 'mouseMoved',
          ...onPage(message),
          modifiers,
          buttons: message.b | 0,
          button: message.b & 1 ? 'left' : message.b & 2 ? 'right' : message.b & 4 ? 'middle' : 'none',
        })
        // Hover answers count too, once the scroll itself has paused.
        if (performance.now() - lastWheel > 32) kick()
        return
      case 'd':
      case 'u':
        debuggees.get(stream.tabId)?.fling?.stop()
        // A press makes any waiting move stale: the press carries its point.
        move.drop()
        pressed(message.t === 'd' ? 'touch' : 'up')
        if (message.t === 'd') {
          clicks = held.buttons.size ? null : { ...message, page: stream.viewport }
          held.buttons.add(message.button | 0)
        } else {
          // `letGo` may have, long ago.
          const isHeld = held.buttons.delete(message.button | 0)
          if (isHeld && clicks && !isFar(message, clicks)) tapped(clicks)
          clicks = null
        }
        sendButton({
          type: message.t === 'd' ? 'mousePressed' : 'mouseReleased',
          ...onPage(message),
          modifiers,
          buttons: message.b | 0,
          button: BUTTONS[message.button] ?? 'left',
          clickCount: message.c || 1,
        })
        kick()
        return
      case 'w':
        debuggees.get(stream.tabId)?.fling?.stop()
        if (performance.now() - turned > WHEEL_MS) {
          turned = performance.now()
          pressed('wheel')
        }
        wheel({
          type: 'mouseWheel',
          ...onPage(message),
          deltaX: message.dx || 0,
          deltaY: message.dy || 0,
          modifiers,
        })
        return
      case 'k': {
        const down = message.type === 'down'
        const text = down ? message.text || undefined : undefined
        const key = {
          key: message.key,
          code: message.code,
          windowsVirtualKeyCode: message.kc | 0,
          nativeVirtualKeyCode: message.kc | 0,
          location: message.loc | 0,
          isKeypad: message.loc === 3,
        }
        const name = message.code || message.key
        if (down) pressed('key')
        if (!down) held.keys.delete(name)
        else if (!held.keys.has(name)) held.keys.set(name, key)
        send('Input.dispatchKeyEvent', {
          ...key,
          type: down ? (text ? 'keyDown' : 'rawKeyDown') : 'keyUp',
          text,
          unmodifiedText: text,
          autoRepeat: !!message.rep,
          modifiers,
          commands: down ? commandsFor(message.code, modifiers) : undefined,
        }).catch(() => {})
        if (down) kick()
        return
      }
      case 'i':
        if (typeof message.text === 'string' && message.text) {
          pressed('key')
          send('Input.insertText', { text: message.text }).catch(() => {})
          kick()
        }
        return
      default:
    }
  }
  return take
}

// ---------------------------------------------------------------------------
// Peer connections

function sendControl(stream, event) {
  const channel = stream.control
  if (channel?.readyState === 'open') channel.send(JSON.stringify(event))
}

/** Low-latency start for the sender's bandwidth estimate, written into the
 * answer's fmtp lines (Chromium reads x-google-* from the remote side). VP8
 * has no parameters and so no such line: it gets one, or it would start at
 * WebRTC's 300 kbit/s, a page unreadable for seconds. */
function tuneAnswer(sdp, startKbps, minKbps, maxKbps) {
  const rates = `x-google-start-bitrate=${startKbps};x-google-min-bitrate=${minKbps};x-google-max-bitrate=${maxKbps}`
  const tuned = new Set()
  const lines = sdp.replace(/^a=fmtp:(\d+) .*$/gm, (line, payload) => {
    tuned.add(payload)
    return /apt=/.test(line) || /x-google-/.test(line) ? line : `${line};${rates}`
  })
  return lines.replace(/^a=rtpmap:(\d+) (?:VP8|VP9|H264|H265|AV1)\/90000$/gm, (line, payload) =>
    tuned.has(payload) ? line : `${line}\r\na=fmtp:${payload} ${rates}`,
  )
}

function preferCodecs(transceiver, order) {
  const caps = RTCRtpSender.getCapabilities('video')?.codecs ?? []
  const rank = (codec) => {
    const name = codec.mimeType.split('/')[1]?.toUpperCase()
    const i = order.indexOf(name)
    if (i < 0) return order.length + 1
    // Prefer the constrained-baseline, packetization-mode=1 H.264 profile:
    // the one every browser and hardware decoder takes.
    if (name === 'H264' && !/packetization-mode=1/.test(codec.sdpFmtpLine ?? '')) return i + 0.5
    if (name === 'H264' && /profile-level-id=42e0/.test(codec.sdpFmtpLine ?? '')) return i + 0.1
    return i
  }
  const sorted = [...caps].sort((a, b) => rank(a) - rank(b))
  try {
    transceiver.setCodecPreferences(sorted)
  } catch {
    // Older Chromium: the default order (VP8 first) still works.
  }
}

/**
 * The page's picture, now. The capturer hands out a frame when the page
 * paints, or once a second: a page at rest would leave the viewer that just
 * connected waiting that second for its first frame. A track put on the
 * sender asks the capturer for a frame, so the same track goes off and on.
 */
async function showNow(stream) {
  const { sender } = stream.transceiver
  try {
    await sender.replaceTrack(null)
    await sender.replaceTrack(stream.track)
    await captures.get(stream.tabId)?.sent.again?.()
  } catch {
    // Closed meanwhile.
  }
}

/**
 * This machine's addresses, for the offer. All of them are there within a few
 * milliseconds; Chromium takes another tenth of a second for its TCP ones,
 * which only dial out and so are of no use between two peers. Without a
 * server to ask, the offer goes when no more come for `ICE_QUIET_MS`.
 */
const ICE_QUIET_MS = 30

function waitForIce(pc, ms, servers) {
  if (pc.iceGatheringState === 'complete') return Promise.resolve()
  return new Promise((resolve) => {
    const done = () => {
      if (pc.iceGatheringState === 'complete') resolve()
    }
    let quiet
    pc.addEventListener('icegatheringstatechange', done)
    if (!servers) {
      pc.addEventListener('icecandidate', () => {
        clearTimeout(quiet)
        quiet = setTimeout(resolve, ICE_QUIET_MS)
      })
    }
    setTimeout(resolve, ms)
  })
}

function closeStream(id, reason) {
  const stream = streams.get(id)
  if (!stream) return false
  streams.delete(id)
  clearTimeout(stream.unanswered)
  clearTimeout(stream.lost)
  stopPad(stream)
  const lifted = letGo(stream)
  try {
    stream.pc.close()
  } catch {}
  stream.track?.stop()
  releaseCapture(stream.tabId)
  if (stream.debugger) {
    // A detach on the heels of this can lose it, and the page would keep a
    // finger or a key down. A page that is stuck does not hold the debugger.
    if (lifted) {
      const enough = new Promise((resolve) => setTimeout(resolve, 1000))
      Promise.race([lifted, enough]).then(() => detachDebugger(stream.tabId))
    } else detachDebugger(stream.tabId)
  }
  emit({ event: 'closed', stream_id: id, reason })
  return true
}

/** How long a connection that says nothing may take to come back before what
 * its viewer holds on the page is let go: a radio that blinks does not end a
 * drag. The viewers wait as long before they call it lost. */
const LOST_MS = 2500

/** How long a stream waits for its viewer's answer. The offer may never have
 * reached it, and the tab would stay captured for nobody. */
const ANSWER_MS = 30_000

async function openStream(options) {
  const {
    stream_id: id,
    target_id: targetId,
    width,
    height,
    density = 1,
    fps = 60,
    max_bitrate_kbps: maxKbps = 25000,
    start_bitrate_kbps: startKbps = 8000,
    min_bitrate_kbps: minKbps = 600,
    codecs = ['H264', 'VP8'],
    ice_servers: iceServers = [],
    input = true,
    screen = null,
  } = options
  if (streams.has(id)) closeStream(id, 'replaced')
  const tabId = await tabIdOf(targetId)
  const size = frameSize(width, height, density)
  const ceiling = screen
    ? frameSize(Math.max(width, screen.width), Math.max(height, screen.height), density)
    : size
  const capture = await onTab(
    tabId,
    () => acquireCapture(tabId, size, fps, ceiling),
    () => releaseCapture(tabId),
  )
  const stream = {
    id,
    tabId,
    targetId,
    pc: null,
    track: capture.sent.track.clone(),
    inputAllowed: !!input,
    // What its viewer presses on the page, and where the mouse was last.
    held: { buttons: new Set(), keys: new Map(), at: { x: 0, y: 0 } },
    debugger: false,
    viewport: { width, height },
    density,
    opened: Date.now(),
  }
  streams.set(id, stream)
  try {
    // 'motion': hold the frame rate and let resolution give way under a
    // tight network, the trade a live browser wants while it scrolls.
    stream.track.contentHint = 'motion'
    // Beside other viewers: the page they see is this one's as well, and has
    // one size, at the density of the sharpest.
    for (const other of streams.values()) if (other.tabId === tabId) other.viewport = stream.viewport
    await fitSoon(tabId)
    const pc = new RTCPeerConnection({ iceServers, bundlePolicy: 'max-bundle' })
    stream.pc = pc
    const transceiver = pc.addTransceiver(stream.track, { direction: 'sendonly' })
    preferCodecs(transceiver, codecs)
    stream.transceiver = transceiver
    // Two channels: ordered and reliable for presses, keys and text (and
    // everything the host says back); unordered without retransmits for
    // hover moves, where a late move is worse than a lost one.
    stream.control = pc.createDataChannel('input', { ordered: true })
    stream.hover = pc.createDataChannel('hover', { ordered: false, maxRetransmits: 0 })
    if (stream.inputAllowed) {
      const attached = await attachDebugger(tabId).then(
        () => true,
        () => false,
      )
      // Closed meanwhile, without this one to let go of.
      if (attached && streams.get(id) !== stream) detachDebugger(tabId)
      else stream.debugger = attached
      if (!attached) stream.inputAllowed = false
    }
    const pump = inputPump(stream)
    const onMessage = (event) => {
      let message
      try {
        message = JSON.parse(event.data)
      } catch {
        return
      }
      if (typeof message !== 'object' || !message) return
      if (message.t === 'ping') {
        sendControl(stream, { t: 'pong', id: message.id, at: Date.now() })
        return
      }
      if (message.t === 'pad') {
        if (stream.pad) settlePadLater(stream)
        else onTab(stream.tabId, () => padStream(stream)).catch(() => {})
        return
      }
      pump(message)
    }
    stream.control.onmessage = onMessage
    stream.hover.onmessage = onMessage
    stream.control.onopen = () => sendSize(stream)
    // `hover` may be open yet, and what it holds back would be held for good.
    stream.control.onclose = () => {
      stream.inputAllowed = false
      letGo(stream)
    }
    pc.onconnectionstatechange = () => {
      const state = pc.connectionState
      emit({ event: 'state', stream_id: id, state })
      if (state === 'connected') showNow(stream)
      clearTimeout(stream.lost)
      if (state === 'disconnected') stream.lost = setTimeout(() => letGo(stream), LOST_MS)
      if (state === 'failed' || state === 'closed') closeStream(id, state)
    }
    const params = transceiver.sender.getParameters()
    params.degradationPreference = 'maintain-framerate'
    params.encodings = (params.encodings?.length ? params.encodings : [{}]).map((encoding) => ({
      ...encoding,
      maxBitrate: maxKbps * 1000,
      maxFramerate: fps,
      priority: 'high',
      networkPriority: 'high',
    }))
    await transceiver.sender.setParameters(params).catch(() => {})
    stream.bitrates = { startKbps, minKbps, maxKbps }
    await pc.setLocalDescription(await pc.createOffer())
    await waitForIce(pc, 1500, iceServers.length > 0)
    stream.unanswered = setTimeout(() => closeStream(id, 'unanswered'), ANSWER_MS)
    return {
      sdp: pc.localDescription.sdp,
      ...frameNow(tabId, size),
      input: stream.inputAllowed,
    }
  } catch (error) {
    closeStream(id, 'open-failed')
    throw error
  }
}

async function answerStream({ stream_id: id, sdp }) {
  const stream = streams.get(id)
  if (!stream) throw new Error(`unknown stream ${id}`)
  clearTimeout(stream.unanswered)
  const { startKbps, minKbps, maxKbps } = stream.bitrates
  await stream.pc.setRemoteDescription({
    type: 'answer',
    sdp: tuneAnswer(sdp, startKbps, minKbps, maxKbps),
  })
  return true
}

/** The size of a tab's frames, as the worker is told; null when its capture
 * ended. */
function frameNow(tabId, size) {
  const now = captures.get(tabId)?.size ?? size
  return now ? { frame_width: now.width, frame_height: now.height } : null
}

/** The latest size asked of each tab, by target id (see `resizeTab`). */
const wantedSizes = new Map()

/** The tab's viewport (CSS px) or a viewer's density (`moved`) changed. While the
 * pane is dragged these come back to back: each waits for the one before
 * it, and only the newest still waiting is applied. */
async function resizeTab(args) {
  const { target_id: targetId } = args
  const first = [...streams.values()].find((s) => s.targetId === targetId)
  if (!first) return null
  const { tabId } = first
  // Its viewer went to another screen: at once, for of the sizes only the
  // newest is applied.
  const moved = streams.get(args.moved?.stream_id)
  if (moved) moved.density = args.moved.density
  wantedSizes.set(targetId, args)
  return fitSoon(tabId, async () => {
    const wanted = wantedSizes.get(targetId)
    const mine = [...streams.values()].filter((s) => s.targetId === targetId)
    if (!mine.length) return null
    if (!wanted) return frameNow(tabId)
    wantedSizes.delete(targetId)
    const { width, height } = wanted
    for (const stream of mine) stream.viewport = { width, height }
    await fitTab(tabId)
    for (const stream of mine) {
      if (stream.pad) {
        stream.pad.sizes.push({ width, height })
        if (stream.pad.sizes.length > 64) stream.pad.sizes.shift()
        settlePadLater(stream)
      }
      sendSize(stream)
    }
    return frameNow(tabId)
  })
}

function sendSize(stream) {
  sendControl(stream, {
    t: 'size',
    w: stream.viewport.width,
    h: stream.viewport.height,
    d: stream.density,
    // The padded picture's size and density, so the viewer can tell its
    // frames from the plain track's and show both at page scale.
    pad: stream.pad
      ? { w: stream.pad.width, h: stream.pad.height, d: stream.pad.density }
      : false,
    input: stream.inputAllowed,
    touch: stream.inputAllowed,
    mac: isMac,
  })
}

// ---------------------------------------------------------------------------
// Live resize

/**
 * While its pane is dragged a stream sends a fixed-size picture: each
 * captured frame drawn at its own size into the top left of a canvas as
 * large as the capture can get, the rest filled by stretching the frame's
 * last column and row (the page's own edge colour). The page then reflows
 * at the frame rate the way a window does, and the encoded size never
 * changes: every new size would otherwise cost a new encoder session and a
 * key frame on the way and a decoder reset on the viewer, about 150 ms of
 * frozen picture each, so a drag showed 20 frames a second of a page that
 * caught up in jumps (measured: 55-58 frames a second and the page at
 * every size in between with the canvas, for ~4 ms a frame here). The
 * canvas holds at most `PAD_PIXELS`, drawn at a lower density if the
 * screen is larger (a 3600x2338 canvas took the encoder 35 ms a frame): a
 * drag shows the page a little softer and live, and the plain track is
 * back at full density the moment it ends.
 * The viewer asks for it as a drag starts (`t: 'pad'`); half a second
 * after the last resize the stream goes back to its plain track, now at
 * the final size.
 */
const PAD_SETTLE_MS = 500
const PAD_PIXELS = 2_400_000

async function padStream(stream) {
  if (stream.pad || !stream.transceiver) return
  const capture = captures.get(stream.tabId)
  if (!capture || typeof MediaStreamTrackGenerator === 'undefined') return
  const fit = Math.min(1, Math.sqrt(PAD_PIXELS / (capture.ceiling.width * capture.ceiling.height)))
  const even = (n) => Math.max(2, Math.floor(n / 2) * 2)
  const W = even(capture.ceiling.width * fit)
  const H = even(capture.ceiling.height * fit)
  const scale = W / capture.ceiling.width
  // Free of size constraints: frames come in the tab's own shape, scaled to
  // fit the ceiling, so the page drawn is always the page as it is, never
  // stretched to a size it has not reached yet.
  const source = capture.track.clone()
  await source.applyConstraints({ resizeMode: 'none', frameRate: { max: 60 } }).catch(() => {})
  // Closed meanwhile: nobody would end what begins here.
  if (streams.get(stream.id) !== stream || stream.pad) {
    source.stop()
    return
  }
  const generator = new MediaStreamTrackGenerator({ kind: 'video' })
  generator.contentHint = 'motion'
  const canvas = new OffscreenCanvas(W, H)
  const g = canvas.getContext('2d', { alpha: false, desynchronized: true })
  const reader = new MediaStreamTrackProcessor({ track: source, maxBufferSize: 1 }).readable.getReader()
  const writer = generator.writable.getWriter()
  const pad = {
    source,
    generator,
    reader,
    writer,
    timer: undefined,
    width: W,
    height: H,
    density: stream.density * scale,
    // The viewport sizes asked for lately (CSS px): a frame's shape tells
    // which one the page had reached when it was drawn.
    sizes: [{ ...stream.viewport }],
  }
  stream.pad = pad
  ;(async () => {
    for (;;) {
      let frame
      try {
        const next = await reader.read()
        if (next.done) return
        frame = next.value
        const named = MISNAMED ? await trulyNamed(frame).catch(() => null) : null
        if (named) {
          frame.close()
          frame = named
        }
      } catch {
        return
      }
      const w = frame.displayWidth
      const h = frame.displayHeight
      const page = shapedLike(pad.sizes, w / h)
      const dw = Math.min(W, Math.round(page.width * pad.density))
      const dh = Math.min(H, Math.round(page.height * pad.density))
      g.drawImage(frame, 0, 0, w, h, 0, 0, dw, dh)
      // The edges come from just inside the drawn page: a scaled frame's
      // outermost column and row can be black.
      const ex = Math.max(0, dw - 2)
      const ey = Math.max(0, dh - 2)
      if (dw < W) g.drawImage(canvas, ex, 0, 1, dh, dw, 0, W - dw, dh)
      if (dh < H) g.drawImage(canvas, 0, ey, W, 1, 0, dh, W, H - dh)
      const out = new VideoFrame(canvas, { timestamp: frame.timestamp })
      frame.close()
      if (stream.pad !== pad) {
        out.close()
        return
      }
      write(writer, out)
    }
  })()
  await stream.transceiver.sender.replaceTrack(generator).catch(() => {})
  settlePadLater(stream)
  sendSize(stream)
}

/** Of `sizes`, the latest whose shape is nearest `aspect`. */
function shapedLike(sizes, aspect) {
  let best = sizes[sizes.length - 1]
  let miss = Infinity
  for (let i = sizes.length - 1; i >= 0; i--) {
    const size = sizes[i]
    const off = Math.abs(Math.log(size.width / size.height / aspect))
    if (off < miss - 1e-4) {
      best = size
      miss = off
    }
  }
  return best
}

function settlePadLater(stream) {
  const pad = stream.pad
  if (!pad) return
  clearTimeout(pad.timer)
  pad.timer = setTimeout(() => {
    onTab(stream.tabId, () => unpad(stream)).catch(() => {})
  }, PAD_SETTLE_MS)
}

/** Back to the plain track (sized by the last resize). */
async function unpad(stream) {
  const pad = stream.pad
  if (!pad) return
  stream.pad = null
  clearTimeout(pad.timer)
  if (stream.track.readyState === 'live') {
    await stream.transceiver?.sender.replaceTrack(stream.track).catch(() => {})
  }
  stopPad({ pad })
  if (streams.get(stream.id) === stream) sendSize(stream)
}

function stopPad(stream) {
  const pad = stream.pad
  if (!pad) return
  stream.pad = null
  clearTimeout(pad.timer)
  pad.reader.cancel().catch(() => {})
  pad.source.stop()
  pad.generator.stop()
}

async function streamStats({ stream_id: id }) {
  const stream = streams.get(id)
  if (!stream) return null
  const report = await stream.pc.getStats()
  let out = null
  report.forEach((entry) => {
    if (entry.type === 'outbound-rtp' && entry.kind === 'video') {
      out = {
        encoder: entry.encoderImplementation ?? null,
        hardware: entry.powerEfficientEncoder ?? null,
        fps: entry.framesPerSecond ?? 0,
        width: entry.frameWidth ?? 0,
        height: entry.frameHeight ?? 0,
        frames_sent: entry.framesSent ?? 0,
        bytes_sent: entry.bytesSent ?? 0,
        limitation: entry.qualityLimitationReason ?? 'none',
        target_bitrate: entry.targetBitrate ?? 0,
      }
    }
  })
  return out
}

/**
 * Start the hardware encoder once, before any viewer needs it. The first
 * VideoToolbox H.264 session in a Chromium process takes about two seconds
 * to come up (measured on Chrome 158, macOS); every later one starts in
 * tens of milliseconds. A loopback call of a small canvas pays that cost
 * when the host opens, so a viewer's first frame does not.
 */
let warmEncoder = null
async function warmUp(codecs = ['H264', 'VP8'], ms = 6000) {
  const html = document.createElement('canvas')
  html.width = 1280
  html.height = 720
  const g = html.getContext('2d')
  let frame = 0
  const paint = setInterval(() => {
    g.fillStyle = frame++ % 2 ? '#123' : '#321'
    g.fillRect(0, 0, 1280, 720)
  }, 33)
  const track = html.captureStream(30).getVideoTracks()[0]
  const a = new RTCPeerConnection()
  const b = new RTCPeerConnection()
  a.onicecandidate = (e) => e.candidate && b.addIceCandidate(e.candidate).catch(() => {})
  b.onicecandidate = (e) => e.candidate && a.addIceCandidate(e.candidate).catch(() => {})
  const transceiver = a.addTransceiver(track, { direction: 'sendonly' })
  preferCodecs(transceiver, codecs)
  const started = performance.now()
  try {
    await a.setLocalDescription(await a.createOffer())
    await b.setRemoteDescription(a.localDescription)
    await b.setLocalDescription(await b.createAnswer())
    await a.setRemoteDescription(b.localDescription)
    const end = started + ms
    while (performance.now() < end) {
      await new Promise((resolve) => setTimeout(resolve, 50))
      let encoded = 0
      ;(await a.getStats()).forEach((entry) => {
        if (entry.type === 'outbound-rtp') {
          encoded = entry.framesEncoded ?? 0
          warmEncoder = entry.encoderImplementation ?? warmEncoder
        }
      })
      if (encoded > 0) break
    }
  } finally {
    clearInterval(paint)
    track.stop()
    a.close()
    b.close()
  }
  const took = Math.round(performance.now() - started)
  emit({ event: 'warm', ms: took, encoder: warmEncoder })
  return { ms: took, encoder: warmEncoder }
}

// Only a Mac has an encoder that is slow to start; elsewhere the warm-up would
// compete with the first stream, which is what opens this page there.
const warm = isMac ? warmUp().catch(() => -1) : Promise.resolve(null)

globalThis.iiiLive = {
  version: 1,
  warm: () => warm,
  open: openStream,
  answer: answerStream,
  resize: resizeTab,
  pose,
  posed,
  close: ({ stream_id: id, reason }) => closeStream(id, reason ?? 'stopped'),
  applied: ({ stream_id: id, batch }) => streams.get(id)?.applied?.(batch),
  stats: streamStats,
  list: () => [...streams.values()].map((s) => ({ stream_id: s.id, target_id: s.targetId })),
}
