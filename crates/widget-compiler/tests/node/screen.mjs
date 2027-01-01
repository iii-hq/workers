// One screen of the iii app, for cockpit/tests/widgets/support/app.rs, which is the app: the
// SDK's test host runs the script in the file named first. Lines of JSON come
// in, what to do, and go out, what the script asks and what came of each.
import { readFileSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { createTestHost } from './kit.mjs'
import { drawn, keep } from './rules.mjs'

/**
 * A script reaches the app by the SDK alone: it has no `eval`, no `globalThis`
 * and no name of what the app put there. For the test of what holds one that
 * found the way all the same (cockpit/tests/widgets/widgets/escape.tsx), here it is.
 */
const FOUND = "Object.defineProperty(Object.prototype, 'outside', { value: (...all) => __iiiui_request(...all) });\n"

const say = (line) => process.stdout.write(`${JSON.stringify(line)}\n`)
const calls = []
const host = await createTestHost({
  bundle: FOUND + readFileSync(process.argv[2], 'utf8'),
  ns: 'widget',
  strict: false,
  rawRequests: true,
  calls: {
    'widget::call': (payload) =>
      new Promise((resolve) => {
        say({ call: calls.push(resolve) - 1, payload })
      }),
  },
})

keep(host)

let known = new Map()
/** What the script observes now, against what it did. */
function observed() {
  const now = new Map(host.subscriptions)
  for (const [sub, { args }] of now) if (!known.has(sub)) say({ on: sub, args })
  for (const sub of known.keys()) if (!now.has(sub)) say({ off: sub })
  known = now
}

let message
const does = {
  mount: async () => {
    message = await host.mountMessage('main', [{ fn: 'widget::call', input: {}, output: null, state: 'done' }], { w: 340 })
    // What is read where it isn't drawn.
    return host.messageShows(message).text
  },
  press: (text) => host.press({ type: 'Button', text }),
  /** What the app answered the call with. */
  answer: (call, value) => calls[call](value),
  event: (event) => host.emitObserved('widget::feed', event),
  tree: () => host.tree(message),
  errors: () => host.errors.map(({ message }) => message),
  toasts: () => host.toasts.map(({ text }) => text),
  /** What the app would stop the script for. */
  wrong: () => drawn(host),
}

for await (const line of createInterface({ input: process.stdin })) {
  const { id, run, args } = JSON.parse(line)
  try {
    const value = await does[run](...args)
    await host.settle()
    observed()
    say({ done: id, value: value ?? null })
  } catch (error) {
    say({ done: id, error: error.message })
  }
}
host.dispose()
