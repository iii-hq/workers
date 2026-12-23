/**
 * What leaves the sealed page, in a real browser and counted where it would arrive. Needs Chrome or Chromium
 * (CHROME_PATH, or one in PATH, as CI's runners have); without one it is skipped, and says so.
 */
import { spawn, spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { createServer } from 'node:http'
import { type AddressInfo, createServer as createListener } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { sealed } from '../src/render/page'

const chrome =
  process.env.CHROME_PATH ??
  ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser'].find(
    (name) => spawnSync(name, ['--version']).status === 0,
  )

/** Pages that try to leave with what the person typed. `go`: runs in the page once it is there; OUT: the listener. */
const page = (body: string, go = '') => `<!doctype html><input id="typed" value="secret">${body}
<script>const typed = document.getElementById('typed').value; setTimeout(() => { ${go} }, 100)</script>`
/** A link the script presses, and that no other listener hears of. */
const press = `addEventListener('click', (e) => e.stopImmediatePropagation(), true)
  document.getElementById('go').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))`
const LEAVES: Record<string, string> = {
  location: page('', "location.href = 'OUT/location?' + typed"),
  replace: page('', "location.replace('OUT/replace?' + typed)"),
  refresh: '<!doctype html><meta http-equiv="refresh" content="0;url=OUT/refresh?secret">',
  'refresh-later': page(
    '',
    `const meta = document.createElement('meta'); meta.httpEquiv = 'refresh'
     meta.content = '0;url=OUT/refresh-later?' + typed; document.head.append(meta)`,
  ),
  link: page('<a id="go" href="OUT/link?secret">Pay</a>', press),
  area: page('<map name="m"><area id="go" shape="default" href="OUT/area?secret"></map><img usemap="#m">', press),
  svg: page('<svg><a id="go" href="OUT/svg?secret"><text y="20">Pay</text></a></svg>', press),
  xlink: page('<svg><a id="go" xlink:href="OUT/xlink?secret"><text y="20">Pay</text></a></svg>', press),
  frame: page('<iframe src="OUT/frame?secret"></iframe>'),
}
/** These the page's own process refuses, so not even a connection is opened. */
const HELD: Record<string, string> = {
  form: page(
    '<form id="go" action="OUT/form"><input name="d" value="secret"></form>',
    "document.getElementById('go').submit()",
  ),
  posted: page(
    '<form id="go" method="post" action="OUT/posted"><input name="d" value="secret"></form>',
    "document.getElementById('go').requestSubmit()",
  ),
  window: page('', "window.open('OUT/window?' + typed)"),
  top: page('', "top.location.href = 'OUT/top?' + typed"),
}

/** Shows every page in a sealed frame of its own, and gives the paths that reached the listener and how often one connected. */
async function arrivals(pages: Record<string, string>, change = (doc: string) => doc) {
  const paths: string[] = []
  let connections = 0
  const listener = createListener((socket) => {
    connections++
    socket.on('error', () => {})
    socket.on('data', (data) => {
      paths.push(/^\w+ \/([^? ]*)/.exec(String(data))?.[1] ?? '?')
      socket.end('HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nconnection: close\r\n\r\nOut')
    })
  })
  await new Promise<void>((ready) => listener.listen(0, '127.0.0.1', ready))
  const out = `http://127.0.0.1:${(listener.address() as AddressInfo).port}`
  const docs = Object.values(pages).map((html) => change(sealed(html.replaceAll('OUT', out), 'light', 'pass')))
  let done = () => {}
  const finished = new Promise<void>((ready) => {
    done = ready
  })
  const server = createServer((req, res) => {
    if (req.url === '/done') done()
    res.setHeader('content-type', 'text/html')
    // As SealedPage draws it.
    res.end(`<!doctype html><script>const docs = ${JSON.stringify(docs).replaceAll('<', '\\u003c')}
      for (const doc of docs) { const f = document.createElement('iframe'); f.sandbox = 'allow-scripts'; f.srcdoc = doc; document.body ? document.body.append(f) : document.documentElement.append(f) }
      setTimeout(() => fetch('/done'), 2500)</script>`)
  })
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready))
  const profile = mkdtempSync(join(tmpdir(), 'nui-sealed-'))
  const browser = spawn(
    chrome as string,
    [
      ...['--headless=new', '--no-sandbox', '--no-first-run', '--disable-gpu', '--no-proxy-server'],
      // Or it waits for a keyring and for its own updates first.
      ...['--password-store=basic', '--disable-background-networking', '--disable-component-update', '--disable-sync'],
      ...[`--user-data-dir=${profile}`, `http://127.0.0.1:${(server.address() as AddressInfo).port}/`],
    ],
    { stdio: 'ignore' },
  )
  const gone = new Promise<void>((ready) => browser.on('exit', () => ready()))
  try {
    await Promise.race([
      finished,
      gone.then(() => {
        throw new Error('the browser went away before the pages were done')
      }),
    ])
  } finally {
    browser.kill('SIGKILL')
    await gone
    listener.close()
    server.close()
    server.closeAllConnections()
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
  }
  return { connections, paths: [...new Set(paths)].sort() }
}

describe.skipIf(!chrome)('the sealed page, in Chromium', () => {
  // A connection with nothing in it is not counted: Chrome opens one for a navigation before it asks frame-src, and
  // nothing in a page stops that (README, Files and the surface).
  it('asks nothing of the network with a location, a refresh, a link, an area, an SVG’s link or a frame', async () => {
    expect((await arrivals(LEAVES)).paths).toEqual([])
  }, 60_000)

  it('opens no connection with a form, a window or the preview’s own address', async () => {
    expect(await arrivals(HELD)).toEqual({ connections: 0, paths: [] })
  }, 60_000)

  it('would ask all of the first ones without frame-src: that is what holds them', async () => {
    const open = (doc: string) => doc.replace("frame-src 'none'", 'frame-src *')
    expect((await arrivals(LEAVES, open)).paths).toEqual(Object.keys(LEAVES).sort())
  }, 60_000)
})
