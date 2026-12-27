import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'
import { test } from 'node:test'

// The worker registers on import: the SDK it gets here only keeps what it registers.
const registered = new Map()
globalThis.testWorker = {
  registerFunction: (id, _handler, options) => registered.set(id, options),
  observe: () => ({ onStateChange: () => {} }),
}
const sdk = `data:text/javascript,${encodeURIComponent('export const registerWorker = () => globalThis.testWorker')}`
registerHooks({
  resolve: (specifier, context, next) =>
    specifier === 'iii-sdk' ? { url: sdk, shortCircuit: true } : next(specifier, context),
})

test('the worker says of every function whether a person must allow each call an agent makes', async () => {
  await import('../src/index.mjs')
  const marks = [...registered].map(([id, options]) => [id, options.metadata?.needs_human ?? null])
  assert.deepEqual(Object.fromEntries(marks), {
    'learn-iii::progress::get': null,
    'learn-iii::steps::complete': null,
    'learn-iii::steps::reset': null,
    'learn-iii::subscribe': true,
    'learn-iii::tours::get': false,
    'learn-iii::tours::list': false,
    'learn-iii::ui-content': null,
  })
})
