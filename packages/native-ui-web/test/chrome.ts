/**
 * A page in a real browser, for what jsdom can't tell. It needs Chrome or Chromium (CHROME_PATH, or one in PATH, as
 * CI's runners have); without one `chrome` is undefined and those tests are skipped, and say so.
 */
import { spawn, spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

export const chrome =
  process.env.CHROME_PATH ??
  ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser'].find(
    (name) => spawnSync(name, ['--version']).status === 0,
  )

const FLAGS = [
  ...['--headless=new', '--no-sandbox', '--no-first-run', '--disable-gpu', '--no-proxy-server'],
  // Or it waits for a keyring and for its own updates first.
  ...['--password-store=basic', '--disable-background-networking', '--disable-component-update', '--disable-sync'],
]

/** Opens `html` and gives what its script posts to /done. */
export async function inChrome(html: string): Promise<string> {
  let done = (_said: string) => {}
  const finished = new Promise<string>((ready) => {
    done = ready
  })
  const server = createServer(async (req, res) => {
    res.setHeader('content-type', 'text/html')
    if (req.url !== '/done') return res.end(html)
    let said = ''
    for await (const part of req) said += part
    res.end()
    done(said)
  })
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready))
  const profile = mkdtempSync(join(tmpdir(), 'nui-chrome-'))
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`
  const browser = spawn(chrome as string, [...FLAGS, `--user-data-dir=${profile}`, url], { stdio: 'ignore' })
  const gone = new Promise<void>((ready) => browser.on('exit', () => ready()))
  try {
    return await Promise.race([
      finished,
      gone.then(() => {
        throw new Error('the browser went away before the page was done')
      }),
    ])
  } finally {
    browser.kill('SIGKILL')
    await gone
    server.close()
    server.closeAllConnections()
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
  }
}
