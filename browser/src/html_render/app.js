// The chat around an MCP App, for a page that is drawn alone. An app expects to be in a frame, asks `parent` who is
// there (`ui/initialize`), and is then told its tool's arguments and result. This runs before the page's own scripts,
// stands in for `parent`, says those three things and refuses the rest: nobody is there to click, and no server.
// It returns nothing to the page but `globalThis[name]`, a promise that is kept once the app has its result.
((name, text) => {
  // Not in a frame of the app's own: that one's parent is the app.
  if (window !== window.top) return
  const { arguments: given, result, context } = JSON.parse(text)
  const soon = window.setTimeout.bind(window)

  // A document without an origin throws where a page only looks for a cookie, or for what it kept the last time.
  Object.defineProperty(document, 'cookie', { configurable: true, get: () => '', set: () => {} })
  for (const storage of ['localStorage', 'sessionStorage']) {
    const kept = new Map()
    const value = {
      getItem: (key) => kept.get(String(key)) ?? null,
      setItem: (key, value) => void kept.set(String(key), String(value)),
      removeItem: (key) => void kept.delete(String(key)),
      clear: () => kept.clear(),
      key: (at) => [...kept.keys()][at] ?? null,
      get length() {
        return kept.size
      },
    }
    Object.defineProperty(window, storage, { configurable: true, value })
  }

  const chat = {
    closed: false,
    postMessage(message) {
      const said = structuredClone(message)
      soon(() => hear(said))
    },
  }
  Object.defineProperty(window, 'parent', { configurable: true, value: chat })

  const tell = (message, then) =>
    soon(() => {
      const event = new MessageEvent('message', { data: { jsonrpc: '2.0', ...message }, origin: 'https://chat.invalid' })
      // Only a window may be given to the constructor.
      Object.defineProperty(event, 'source', { value: chat })
      window.dispatchEvent(event)
      then?.()
    })

  let given_out = false
  let done
  Object.defineProperty(globalThis, name, { value: new Promise((resolve) => (done = resolve)) })

  const answers = {
    'ui/initialize': () => ({
      protocolVersion: '2026-01-26',
      hostInfo: { name: 'iii', version: '1' },
      hostCapabilities: {},
      hostContext: context,
    }),
    ping: () => ({}),
    'ui/request-display-mode': () => ({ mode: 'inline' }),
  }

  const hear = (message) => {
    if (message?.jsonrpc !== '2.0' || typeof message.method !== 'string') return
    const { id, method } = message
    if (id === undefined || id === null) {
      if (method !== 'ui/notifications/initialized' || given_out) return
      given_out = true
      tell({ method: 'ui/notifications/tool-input', params: { arguments: given } })
      tell({ method: 'ui/notifications/tool-result', params: result }, done)
      return
    }
    const answer = Object.hasOwn(answers, method) ? answers[method] : undefined
    if (answer) return tell({ id, result: answer() })
    tell({ id, error: { code: -32601, message: `${method} is not supported: this is a picture of the app` } })
  }
})
