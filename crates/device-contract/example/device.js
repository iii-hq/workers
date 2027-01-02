import { registerWorker } from 'https://cdn.jsdelivr.net/npm/iii-browser-sdk@0.28.2/dist/index.mjs'

const output = document.querySelector('output')
const media = navigator.mediaDevices

async function list() {
  if (!media) throw new Error('NOT_AVAILABLE: Open the page on localhost or HTTPS.')
  const devices = await media.enumerateDevices().catch(error => {
    if (error.name === 'NotAllowedError') throw new Error('PERMISSION_MISSING: Allow the camera.')
    throw new Error('NOT_AVAILABLE: Check the cameras.')
  })
  const cameras = devices.filter(d => d.kind === 'videoinput').map(d => ({
    // Until permission the browser hides the id and shows only the default.
    id: d.deviceId || 'default', name: d.label || 'Camera', connected: true,
  }))
  return { cameras }
}

function picture(video, camera_id) {
  const taken_at_ms = Date.now()
  const canvas = document.createElement('canvas')
  canvas.width = video.videoWidth
  canvas.height = video.videoHeight
  const context = canvas.getContext('2d')
  while (canvas.width && canvas.height) {
    context.drawImage(video, 0, 0, canvas.width, canvas.height)
    // A shutter can leave the camera connected and every pixel black.
    const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data
    if (!pixels.some((value, i) => i % 4 !== 3 && value !== 0)) return
    for (const quality of [0.9, 0.75, 0.6]) {
      const data = canvas.toDataURL('image/jpeg', quality).split(',')[1]
      if (data && data.length <= 200000) {
        return {
          content: [{ type: 'image', mime: 'image/jpeg', data }],
          details: { camera_id, width: canvas.width, height: canvas.height, taken_at_ms },
        }
      }
    }
    canvas.width *= 0.75
    canvas.height *= 0.75
  }
}

async function openCamera(id, cameras) {
  if (id === 'front' || id === 'back') {
    const exact = id === 'front' ? 'user' : 'environment'
    if (!media.getSupportedConstraints().facingMode) return
    return media.getUserMedia({ video: { facingMode: { exact } } })
  }
  if (!cameras.some(c => c.id === id)) return
  return media.getUserMedia({ video: id === 'default' ? true : { deviceId: { exact: id } } })
}

async function capture({ camera, require_person = false, upload }, signal) {
  if (require_person !== false || upload != null) {
    throw new Error('NOT_AVAILABLE: This page only takes small photos without a person check.')
  }
  const { cameras } = await list()
  if (!cameras.length) throw new Error('NOT_AVAILABLE: Connect a camera.')
  const choices = camera === undefined ? [cameras[0].id] : Array.isArray(camera) ? camera : [camera]
  if (!choices.length || choices.some(id => typeof id !== 'string' || !id)) {
    throw new Error('Give at least one camera id.')
  }
  for (const id of choices) {
    signal.throwIfAborted()
    let stream
    const stop = () => stream?.getTracks().forEach(track => track.stop())
    try {
      stream = await openCamera(id, cameras)
      if (!stream) continue
      signal.throwIfAborted()
      signal.addEventListener('abort', stop, { once: true })
      const frame = document.createElement('video')
      frame.muted = true
      frame.srcObject = stream
      await frame.play()
      signal.throwIfAborted()
      const photo = picture(frame, stream.getVideoTracks()[0].getSettings().deviceId || id)
      if (photo) return photo
    } catch (error) {
      signal.throwIfAborted()
      if (error.name === 'NotAllowedError') throw new Error('PERMISSION_MISSING: Allow the camera.')
      // A camera can fail after it appeared in the list. Try the next one.
      if (!(error instanceof DOMException)) throw error
    } finally {
      signal.removeEventListener('abort', stop)
      stop()
    }
  }
  throw new Error('NOT_AVAILABLE: Check the cameras and their shutters.')
}

async function current({ max_age_ms }) {
  if (max_age_ms != null && (!Number.isInteger(max_age_ms) || max_age_ms < 0)) throw new Error('Give an age in milliseconds.')
  const position = await new Promise((resolve, reject) => {
    navigator.geolocation.getCurrentPosition(resolve, reject, { maximumAge: max_age_ms ?? 0, timeout: 10000 })
  }).catch(error => {
    if (error.code === 1) throw new Error('PERMISSION_MISSING: Allow location access.')
    throw new Error('NOT_AVAILABLE: Check location services.')
  })
  const { latitude, longitude, accuracy } = position.coords
  return { latitude, longitude, accuracy_m: accuracy, measured_at_ms: position.timestamp }
}

function plain(text) {
  return text.replace(/[\p{Cc}\p{Cf}]/gu, c => '[U+' + c.codePointAt(0).toString(16) + ']')
}

let rings = []
function show({ id, revision = 0, title, body, silent = false }) {
  const text = (value, min, max) => typeof value === 'string' && [...value].length >= min && [...value].length <= max
  if (!text(id, 1, 128) || !text(title, 1, 100) || (body != null && !text(body, 0, 1000)) ||
      !Number.isSafeInteger(revision) || revision < 0 || typeof silent !== 'boolean') {
    throw new Error('Give a notification id, title and valid options.')
  }
  const tag = 'iii:' + id
  const last = localStorage.getItem(tag)
  if (last !== null && Number(last) >= revision) return { shown: true }
  if (Notification.permission !== 'granted') return { shown: false }
  const now = Date.now()
  rings = rings.filter(time => now - time < 60000)
  if (!silent && rings.length >= 5) throw new Error('TOO_MANY: Try again in a minute.')
  // A browser cannot tell whether the lock screen will show these words.
  const words = plain(title + (body ? ' · ' + body : ''))
  const notice = new Notification('iii', { body: 'New notification from iii', tag, silent })
  notice.onclick = () => window.focus()
  document.querySelector('article').textContent = words
  localStorage.setItem(tag, String(revision))
  if (!silent) rings.push(now)
  return { shown: true }
}

const abilities = {
  camera: { 'camera::list': list, 'camera::capture': capture },
  location: { 'location::current': current },
  notifications: { 'notification::show': show },
}

function recordUse(action) {
  const uses = document.querySelector('ol')
  const entry = document.createElement('li')
  const time = new Date().toTimeString().slice(0, 5)
  entry.textContent = action + ' ' + time
  uses.prepend(entry)
  if (uses.children.length > 10) uses.lastElementChild.remove()
}

function connect(address) {
  const url = new URL(address)
  if (!['ws:', 'wss:'].includes(url.protocol) || !['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname)) {
    output.textContent = 'Give a local WebSocket address.'
    return
  }
  const iii = registerWorker(url.href, { namespace: 'laptop' })
  iii.addConnectionStateListener(state => { output.textContent = url.origin + ' · ' + state })
  for (const box of document.querySelectorAll('input')) {
    let controller
    let refs = []
    box.checked = false
    box.disabled = false
    box.onchange = () => {
      if (!box.checked) {
        controller.abort()
        for (const ref of refs) ref.unregister()
        return
      }
      if (box.id === 'notifications') Notification.requestPermission()
      controller = new AbortController()
      const { signal } = controller
      refs = Object.entries(abilities[box.id]).map(([id, handler]) =>
        iii.registerFunction(id, async request => {
          signal.throwIfAborted()
          const answer = await handler(request, signal)
          signal.throwIfAborted()
          if (id === 'camera::capture') recordUse('Photo taken')
          if (id === 'location::current') recordUse('Location sent')
          return answer
        }, { observable: false }),
      )
    }
  }
}

const engine = new URLSearchParams(location.search).get('engine')
if (engine) connect(engine)
