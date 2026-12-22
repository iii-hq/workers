/**
 * The worker's built assets (dist/) in a real browser, in a page with a
 * made-up ADE around them. Every request that leaves the page's own origin is
 * answered here and counted. Playwright comes from ade/web's install.
 */

import { readFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import path from 'node:path'
import esbuild from 'esbuild'

const ui = path.resolve(import.meta.dirname, '..')
const dist = path.resolve(process.env.CANVAS_DIST ?? path.join(ui, 'dist'))
const require = createRequire(path.join(ui, 'package.json'))
const { chromium } = createRequire(
  path.resolve(ui, '../../ade/web/package.json'),
)('@playwright/test')

const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
)

const REACT = ['react', 'react-dom', 'react-dom/client', 'react/jsx-runtime']

/** A React package as a module with its names, as the ADE's import map has it. */
const reexport = (name) => {
  const names = Object.keys(require(name)).filter((key) => key !== 'default')
  return `import all from '${name}'; export default all; export const { ${names.join(', ')} } = all`
}

const CONSOLE_UI = `
  import { createElement as h, forwardRef, useImperativeHandle } from 'react'
  const box = (tag) => ({ children, className, onClick, title, disabled }) =>
    h(tag, { className, onClick, title, disabled }, children)
  export const Badge = box('span'), Button = box('button'), PageBody = box('div'), PageMain = box('main'),
    PageShell = box('div'), PageSidebar = box('aside'), StatusPanel = box('div'), StatusDot = () => h('i')
  export const PageHeader = ({ title, actions }) => h('header', null, title, actions)
  export const EmptyState = ({ title, children }) => h('div', null, title, children)
  export const useConfirm = () => async () => true
  export const uiClasses = { eyebrow: '', pulse: '' }
  export const CodeEditor = forwardRef(({ value, onChange }, ref) => {
    useImperativeHandle(ref, () => ({ focus() {} }))
    return h('textarea', { value, onChange: (e) => onChange(e.target.value) })
  })`

const BOOT = `
  import { createElement as h } from 'react'
  import { createRoot } from 'react-dom/client'
  const { default: setup } = await import(new URL('ui/canvas/page.js', document.baseURI).href)
  let page, card, record, changed, key = 0
  window.saved = []
  setup({
    useTheme: () => 'light',
    pages: { register: (p) => { page = p } },
    functionCalls: { register: (r) => { card = r } },
    iii: {
      browserId: 'b',
      on: (_, handler) => { changed = handler; return () => {} },
      observe: () => () => {},
      call: async (id, payload) => {
        if (id === 'canvas::list') return { canvases: [record] }
        if (id === 'canvas::get') return record
        if (id !== 'canvas::update') throw new Error(id)
        window.saved.push(payload.source)
        return (record = { ...record, source: payload.source, updated_at: record.updated_at + 1 })
      },
    },
  })
  const root = createRoot(document.getElementById('root'))
  const show = (child) => root.render(h('div', { key: ++key, 'data-iii-ui': 'canvas', style: { height: '100vh' } }, child))
  window.openCanvas = (format, source) => {
    record = { id: 'acme0001', name: 'Order flow', format, family: null, source, created_at: 1, updated_at: 1 }
    show(page.render({ panelSide: 'left', onRequestClose() {}, panelContext: { id: key + 1, context: { canvasId: record.id } } }))
  }
  window.updateCanvas = (source) => {
    record = { ...record, source, updated_at: record.updated_at + 1 }
    changed({ type: 'state', event_type: 'state:updated', scope: 'canvas', key: 'record/' + record.id })
  }
  window.showCall = (source, running) => show(card.tryRender({
    functionId: 'canvas::create', running,
    input: { name: 'Order flow', format: 'mermaid', source },
    output: running ? undefined : { id: 'acme0001', name: 'Order flow', format: 'mermaid', source },
  }))`

const bundle = async (contents, external) => {
  const { outputFiles } = await esbuild.build({
    stdin: { contents, resolveDir: ui },
    bundle: true,
    write: false,
    format: 'esm',
    define: { 'process.env.NODE_ENV': '"production"' },
    banner: {
      js: external.includes('react')
        ? 'import * as __react from "react"; var require = () => __react.default;'
        : '',
    },
    plugins: [
      {
        name: 'react',
        setup(build) {
          build.onResolve({ filter: /^react(-dom)?(\/|$)/ }, ({ path: name }) =>
            external.includes(name) ? { path: name, external: true } : undefined,
          )
        },
      },
    ],
  })
  return outputFiles[0].text
}

export async function startBrowser() {
  const modules = new Map()
  for (const name of REACT) {
    modules.set(name, await bundle(reexport(name), name === 'react' ? [] : ['react']))
  }
  modules.set('@iii-workers/icons', await bundle(`export * from '@iii-workers/icons'`, REACT))
  modules.set('@iii-dev/console-ui', await bundle(CONSOLE_UI, REACT))
  modules.set('boot', await bundle(BOOT, REACT))
  const imports = Object.fromEntries(
    [...modules.keys()].map((name) => [name, `./m/${encodeURIComponent(name)}`]),
  )
  const html = `<!doctype html><script type="importmap">${JSON.stringify({ imports })}</script>
    <link rel="stylesheet" href="./ui/canvas/styles.css"><style>* { box-sizing: border-box } body { margin: 0 } .canvas-freeform, .cv-pane { height: 700px !important }</style>
    <div id="root"></div><script type="module">import 'boot'</script>`

  const missing = []
  const server = createServer(async (request, response) => {
    const { pathname } = new URL(request.url, 'http://ade.test')
    const send = (type, body) => {
      response.setHeader('content-type', type)
      response.end(body)
    }
    if (pathname === '/') return send('text/html', html)
    if (pathname.startsWith('/m/')) {
      return send('text/javascript', modules.get(decodeURIComponent(pathname.slice(3))))
    }
    const file = path.join(dist, path.basename(pathname))
    const body = pathname.startsWith('/ui/canvas/') && (await readFile(file).catch(() => null))
    if (body) return send(file.endsWith('.css') ? 'text/css' : 'text/javascript', body)
    // The ADE hands these out from the worker (src/ui.rs).
    const own = pathname.split('/ui-files/canvas/')[1]
    const font = own && (await readFile(path.join(dist, 'files', own)).catch(() => null))
    if (font) return send('font/woff2', font)
    missing.push(pathname)
    response.statusCode = 404
    response.end()
  })
  // Before the server listens: a browser that doesn't start leaves nothing open.
  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL })
  await new Promise((listening) => server.listen(0, '127.0.0.1', listening))
  const origin = `http://127.0.0.1:${server.address().port}`

  return {
    /** What the pages asked their own origin for and didn't get. */
    missing,
    /** A fresh page; `asked` grows with each request to another origin. */
    async open() {
      const context = await browser.newContext({ viewport: { width: 1200, height: 800 } })
      context.setDefaultTimeout(10_000)
      const page = await context.newPage()
      const asked = []
      await context.route(
        (url) => url.protocol.startsWith('http') && url.origin !== origin,
        (route) => {
          asked.push(route.request().url())
          return route.fulfill({ contentType: 'image/png', body: PNG })
        },
      )
      await page.goto(`${origin}/`)
      await page.waitForFunction(() => 'showCall' in window)
      return { page, asked }
    },
    async close() {
      await browser.close()
      server.close()
    },
  }
}
