import net from 'node:net'
import { listen } from './cold-start-stack'

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/**
 * The address the browser knows. Who answers there can change, for all
 * connections or for the engine's alone, and the engine's can be held back.
 */
export async function address(to: number, latency = 0) {
  const state = { to, engineTo: null as number | null, holdEngine: 0 }
  const open = new Set<net.Socket>()
  const pass = (from: net.Socket, on: net.Socket) => {
    from.on('data', (chunk) => {
      if (!latency) on.write(chunk)
      else setTimeout(() => on.destroyed || on.write(chunk), latency)
    })
    from.on('close', () => setTimeout(() => on.destroy(), latency))
  }
  const server = net.createServer((browser) => {
    open.add(browser)
    browser.on('close', () => open.delete(browser))
    browser.on('error', () => {})
    browser.setNoDelay(true)
    browser.once('data', async (first) => {
      const engine = /^GET \/ws[? ]/.test(first.toString('latin1'))
      if (engine) await sleep(state.holdEngine)
      // Gone while it was held back: nobody would end the other half.
      if (browser.destroyed) return
      const port = (engine && state.engineTo) || state.to
      const ade = net.connect(port, '127.0.0.1')
      ade.on('error', () => browser.destroy())
      ade.setNoDelay(true)
      await sleep(latency)
      if (browser.destroyed) return void ade.destroy()
      ade.write(first)
      pass(browser, ade)
      pass(ade, browser)
    })
  })
  const port = await listen(server)
  const cut = () => {
    for (const socket of open) socket.destroy()
  }
  return {
    url: `http://127.0.0.1:${port}/`,
    state,
    /** Another project has the address: old connections end. */
    takeOver(next: number) {
      state.to = next
      cut()
    },
    close() {
      cut()
      server.close()
    },
  }
}
