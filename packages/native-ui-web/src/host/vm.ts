/**
 * Where a bundle runs: a dedicated Web Worker, isolated from the page (its
 * own global, no DOM), with the globals the SDK expects from a native-ui VM
 * (`vm-globals.d.ts`, design §3.1): `console`, `performance.now`, timers,
 * `queueMicrotask`, `__host_send` and no `eval`, `new Function`, `fetch`,
 * `XMLHttpRequest`, `WebSocket`, `importScripts`, `URL`, `TextEncoder`,
 * `atob`/`btoa` or `Intl` once the bundle is in. The host talks to it in
 * json-v0 text both ways.
 */

/** What the VM sends the host. */
export type VmMessage =
  | { t: 'send'; text: string }
  | { t: 'log'; level: number; text: string }
  | { t: 'exception'; where: string; message: string }
  | { t: 'loaded' }
  | { t: 'fail'; kind: string; message: string }
  | { t: 'pong'; seq: number }

/** A running bundle, as the host sees it. */
export interface VmTransport {
  /** Host → VM: one json-v0 message for `__vm_receive`. */
  deliver(text: string): void
  /** Liveness check: the VM answers `pong` with the same `seq` once it is idle again. */
  ping(seq: number): void
  terminate(): void
}

/** Starts `bundle`; `onMessage` gets everything it sends, starting with its `ready` during the load. */
export type VmFactory = (bundle: string, onMessage: (message: VmMessage) => void, options: VmOptions) => VmTransport

export interface VmOptions {
  /** limits.maxMessageBytes: a larger batch throws RangeError in `__host_send` (the SDK then halves it). */
  maxMessageBytes: number
  /** How far the app's clock is from the real one, ms (WebHostOptions.now): `Date` in the VM says the app's. */
  clockShift?: number
}

/**
 * The worker's bootstrap, a classic script. It installs the VM globals, then
 * loads the bundle (a blob URL from the first message) with importScripts,
 * and closes the door behind it.
 */
export const WORKER_BOOTSTRAP = `(function (scope) {
  'use strict'
  var post = scope.postMessage.bind(scope)
  var load = scope.importScripts.bind(scope)
  var perf = scope.performance
  var t0 = perf.now()
  var stringify = JSON.stringify
  var define = function (key, value) {
    try { Object.defineProperty(scope, key, { value: value, writable: true, enumerable: false, configurable: true }) } catch (e) {}
  }
  var show = function (v) {
    if (typeof v === 'string') return v
    if (v instanceof Error) return v.name + ': ' + v.message + (v.stack ? '\\n' + v.stack : '')
    try { var s = stringify(v); return s === undefined ? String(v) : s } catch (e) { return String(v) }
  }
  var logger = function (level) {
    return function () {
      var parts = []
      for (var i = 0; i < arguments.length; i++) parts.push(show(arguments[i]))
      post({ t: 'log', level: level, text: parts.join(' ') })
    }
  }
  define('console', { debug: logger(0), log: logger(1), info: logger(1), warn: logger(2), error: logger(3) })
  define('performance', { now: function () { return perf.now() - t0 } })
  var maxBytes = 8388608
  var maxDepth = 64
  var deep = function (v, depth) {
    if (v === null || typeof v !== 'object') return true
    if (depth > maxDepth) return false
    var values = Array.isArray(v) ? v : Object.keys(v).map(function (k) { return v[k] })
    for (var i = 0; i < values.length; i++) if (!deep(values[i], depth + 1)) return false
    return true
  }
  define('__host_send', function (entries) {
    if (!Array.isArray(entries)) throw new TypeError('__host_send takes the array of entries')
    if (!deep(entries, 1)) throw new RangeError('__host_send: the message is nested deeper than ' + maxDepth)
    var text = stringify(entries)
    if (text.length > maxBytes) throw new RangeError('__host_send: the message is larger than limits.maxMessageBytes')
    post({ t: 'send', text: text })
  })
  scope.addEventListener('error', function (event) {
    post({ t: 'exception', where: 'script', message: event.message || show(event.error) })
    event.preventDefault()
  })
  scope.addEventListener('unhandledrejection', function (event) {
    post({ t: 'exception', where: 'promise', message: show(event.reason) })
    event.preventDefault()
  })
  // No eval: eval(), new Function() and every function constructor throw (IIIUI_NO_EVAL).
  var deny = function (what) { return function () { throw new EvalError(what + ' is not available in a native-ui VM') } }
  var F = deny('new Function')
  F.prototype = Function.prototype
  try {
    Object.defineProperty(Function.prototype, 'constructor', { value: F, writable: false, configurable: false })
    var samples = [async function () {}, function* () {}, async function* () {}]
    for (var i = 0; i < samples.length; i++) {
      Object.defineProperty(Object.getPrototypeOf(samples[i]), 'constructor', { value: deny('new Function'), writable: false, configurable: false })
    }
  } catch (e) {}
  define('Function', F)
  define('eval', deny('eval'))
  var started = false
  scope.addEventListener('message', function (event) {
    var m = event.data
    if (!m || typeof m !== 'object') return
    if (m.t === 'load' && !started) {
      started = true
      maxBytes = m.maxMessageBytes || maxBytes
      if (m.clockShift) {
        var RealDate = scope.Date
        var shift = m.clockShift
        define('Date', class Date extends RealDate {
          constructor() { if (arguments.length) super(...arguments); else super(RealDate.now() + shift) }
          static now() { return RealDate.now() + shift }
        })
      }
      try {
        load(m.url)
      } catch (err) {
        post({ t: 'fail', kind: 'load', message: show(err) })
        return
      }
      // What a native-ui VM lacks, gone once the bundle is in.
      var gone = ['importScripts', 'fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource', 'WebTransport',
        'indexedDB', 'caches', 'BroadcastChannel', 'URL', 'TextEncoder', 'TextDecoder', 'atob', 'btoa', 'Intl']
      for (var j = 0; j < gone.length; j++) define(gone[j], undefined)
      // After the load's microtasks: the SDK sends ready at the end of its first turn.
      setTimeout(function () { post({ t: 'loaded' }) }, 0)
      return
    }
    if (m.t === 'recv') {
      var receive = scope.__vm_receive
      if (typeof receive !== 'function') {
        post({ t: 'fail', kind: 'protocol', message: 'the bundle defines no __vm_receive' })
        return
      }
      try { receive(m.text) } catch (err) { post({ t: 'exception', where: 'deliver', message: show(err) }) }
      return
    }
    if (m.t === 'ping') {
      // After the turn's microtasks: a script stuck in a promise chain never answers.
      setTimeout(function () { post({ t: 'pong', seq: m.seq }) }, 0)
    }
  })
})(self)
`

/** The browser's VM: a dedicated Web Worker made from blob URLs (no file to serve, any basePath). */
export const createWorkerVm: VmFactory = (bundle, onMessage, options) => {
  const bootUrl = URL.createObjectURL(new Blob([WORKER_BOOTSTRAP], { type: 'text/javascript' }))
  const bundleUrl = URL.createObjectURL(new Blob([bundle], { type: 'text/javascript' }))
  const worker = new Worker(bootUrl, { name: 'native-ui-vm' })
  let revoked = false
  const revoke = () => {
    if (revoked) return
    revoked = true
    URL.revokeObjectURL(bootUrl)
    URL.revokeObjectURL(bundleUrl)
  }
  worker.onmessage = (event: MessageEvent<VmMessage>) => {
    if (event.data?.t === 'loaded' || event.data?.t === 'fail') revoke()
    onMessage(event.data)
  }
  worker.onerror = (event) => {
    event.preventDefault()
    onMessage({ t: 'exception', where: 'worker', message: event.message || 'the VM worker failed' })
  }
  worker.postMessage({
    t: 'load',
    url: bundleUrl,
    maxMessageBytes: options.maxMessageBytes,
    clockShift: options.clockShift ?? 0,
  })
  return {
    deliver: (text) => worker.postMessage({ t: 'recv', text }),
    ping: (seq) => worker.postMessage({ t: 'ping', seq }),
    terminate: () => {
      worker.terminate()
      revoke()
    },
  }
}
