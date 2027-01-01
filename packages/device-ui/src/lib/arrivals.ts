import type { Host } from '@iii-dev/console-ui'

/** Workers come and go in bursts, each with many functions. */
const SETTLE_MS = 500

/** Call `run` after workers connected or left, once they settled. Returns what ends it. */
export function whenWorkersChange(host: Host, name: string, run: () => void): () => void {
  let timer = 0
  const handler = `iii::device-ui::${name}`
  const offs = [
    host.iii.on(handler, () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(run, SETTLE_MS)
    }),
  ]
  try {
    offs.push(host.iii.observe('engine::on-functions-changed', `${handler}::${host.iii.browserId}`))
  } catch (err) {
    console.warn('[device-ui] cannot follow workers that come and go', err)
  }
  return () => {
    window.clearTimeout(timer)
    for (const off of offs) off()
  }
}
