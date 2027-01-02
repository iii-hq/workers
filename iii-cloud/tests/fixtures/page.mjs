// A page of the ADE as `ade/web/src/lib/iii-client.ts` makes one, on the real `iii-browser-sdk`: its handlers end in the
// page's own id, and it is pressed while an observer of its own runs. Called by `who_engine.rs`:
//   node page.mjs <the SDK's index.mjs> <the engine> <the hand-off's id>
import { pathToFileURL } from 'node:url'

const [, , sdk, url, handoff] = process.argv
const { registerWorker } = await import(pathToFileURL(sdk).href)
const iii = registerWorker(url)
const page = `console-${crypto.randomUUID()}`

let running = false
let over = () => {}
const target = `test::on-tick::${page}`
iii.registerFunction(
  target,
  async () => {
    running = true
    await new Promise((done) => {
      over = done
    })
    return null
  },
  { metadata: { internal: true } },
)
await iii.observe('test::tick', target).ready()

const call = (function_id, payload) => iii.call({ function_id, payload })
const until = async (is) => {
  while (!is()) await new Promise((r) => setTimeout(r, 10))
}
void call('test::tick', {})
await until(() => running)

const out = {}
try {
  out.seen = await call('test::raw', {})
  const ask = { handoff_id: handoff, reach: 'production' }
  out.first = await call('iii-cloud::handoff::reach', ask)
  const { confirm } = out.first
  out.second = await call('iii-cloud::handoff::reach', { ...ask, confirm })
} catch (e) {
  out.error = { code: e?.code, message: e?.message }
}
over()
console.log(JSON.stringify(out))
process.exit(0)
