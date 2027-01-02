// Run: node --test test/words.test.ts (Node >= 23.6 strips types). Outside
// src/, which the build type-checks without node's types.
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { simulatorRowSummary } from '../src/words.ts'

const ok = (details: unknown) => ({ content: [], details })
const failed = (message: string) => ({ output: { error: { kind: 'function_error', message } } })
const waiting = { pendingApproval: true, output: undefined }

const words = (op: string, input: unknown, output: unknown = {}, extra: object = {}) =>
  simulatorRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `ios-simulator::${op}`,
    input,
    output: ok(output),
    createdAt: 0,
    ...extra,
  })

const udid = 'U-1'
const device = { udid, name: 'Checkout iPhone', state: 'Booted' }
const link = {
  text: 'Checkout iPhone',
  to: { page: 'ios-simulator', context: { tenant: 'default', udid } },
}

describe('ios-simulator rows', () => {
  const rows: [op: string, input: unknown, output: unknown, summary: unknown][] = [
    ['devices::boot', { udid }, { tenant: 'default', device }, { title: 'Started Checkout iPhone', link }],
    [
      'devices::create',
      { name: 'Checkout iPhone' },
      { tenant: 'default', device },
      { title: 'Created the simulator Checkout iPhone', link },
    ],
    [
      'screenshot',
      { udid },
      { content: [{ type: 'text', text: 'x' }], details: { device: 'Checkout iPhone', width: 1, height: 1 } },
      { title: 'Took a screenshot of Checkout iPhone', link },
    ],
    ['devices::list', {}, { devices: [device] }, { title: 'Listed 1 simulator' }],
    ['devices::delete', { udid }, { ok: true }, { title: 'Deleted a simulator with its screenshots and recordings' }],
    [
      'recording::stop',
      { udid },
      { ok: false, duration_ms: 0 },
      { title: 'Found no recording to stop', subtitle: 'None was running' },
    ],
    ['media::delete', { name: 'U-1/a.png' }, { ok: true, removed: false }, { title: 'Found no a.png to delete' }],
    ['gesture', { udid, kind: 'tap' }, { ok: true }, { title: 'Tapped on the simulator' }],
    ['gesture', undefined, {}, null],
    ['button', { udid, button: 'home' }, { ok: true }, { title: 'Pressed the home button of the simulator' }],
    ['type', { udid, text: 'SECRET' }, { ok: true }, { title: 'Typed on the simulator' }],
    ['key', { udid, keys: ['cmd', 'a'] }, { ok: true }, { title: 'Pressed cmd+a on the simulator' }],
    ['key', { udid, keys: ['S'] }, { ok: true }, { title: 'Pressed a key on the simulator' }],
    [
      'open-url',
      { udid, url: 'https://example.com/a' },
      { ok: true },
      {
        title: 'Opened example.com/a on the simulator',
        link: { text: 'example.com/a', to: { url: 'https://example.com/a' } },
      },
    ],
    ['open-url', { udid, url: 'https://example.com/a?t=SECRET' }, { ok: true }, { title: 'Opened example.com/a on the simulator' }],
    [
      'open-url',
      { udid, url: 'https://example.com/a#access_token=SECRET' },
      { ok: true },
      {
        title: 'Opened example.com/a on the simulator',
        link: { text: 'example.com/a', to: { url: 'https://example.com/a' } },
      },
    ],
    ['open-url', { udid, url: 'http://nas.local/' }, { ok: true }, { title: 'Opened nas.local on the simulator' }],
    ['open-url', { udid, url: 'http://localhost:3000/' }, { ok: true }, { title: 'Opened localhost:3000 on the simulator' }],
    [
      'open-url',
      { udid, url: 'shop://pay?token=SECRET' },
      { ok: true },
      { title: 'Opened a link for an app (shop) on the simulator' },
    ],
    ['watch', { udid }, {}, null],
  ]
  for (const [op, input, output, summary] of rows)
    it(`${op} ${JSON.stringify(input)}`, () => assert.deepEqual(words(op, input, output), summary))

  it('follows the state of the call, and links nothing before it is done', () => {
    assert.deepEqual(words('devices::boot', { udid }, 0, { running: true, output: undefined }), {
      title: 'Starting a simulator',
    })
    assert.deepEqual(words('devices::erase', { udid }, 0, waiting), { title: 'Erase all apps and data on a simulator' })
    assert.deepEqual(
      words('devices::boot', { udid }, 0, { output: { error: { details: { status: 'denied', denied_by: 'user' } } } }),
      { title: 'Declined to start a simulator' },
    )
  })

  it('a page links only once the simulator opened it', () => {
    const input = { udid, url: 'https://example.com/a' }
    const declined = { output: { error: { details: { status: 'denied', denied_by: 'user' } } } }
    const running = { running: true, output: undefined }
    for (const extra of [waiting, declined, running, failed('no')]) {
      assert.equal(words('open-url', input, 0, extra)?.link, undefined)
    }
  })

  it('a failure does not repeat an address or a key', () => {
    const url = 'https://example.com/a?t=SECRET'
    assert.deepEqual(words('open-url', { udid, url }, 0, failed(`simctl openurl ${url} failed`)), {
      title: 'Failed to open example.com/a on the simulator',
      subtitle: 'The simulator could not open it',
    })
    assert.deepEqual(words('key', { udid, keys: ['SECRET'] }, 0, failed("unknown key 'SECRET'")), {
      title: 'Failed to press a key on the simulator',
      subtitle: 'The simulator has no such key',
    })
  })

  it('a value the parser quotes stays off the row', () => {
    const summary = simulatorRowSummary({
      id: 'm',
      role: 'function-call',
      functionId: 'ios-simulator::type',
      input: { text: 4821 },
      output: { error: { kind: 'function_error', message: 'invalid type: integer `4821`, expected a string', content: [] } },
      createdAt: 0,
    })
    assert.deepEqual(summary, {
      title: 'Failed to type on the simulator',
      subtitle: 'The call had a value of the wrong kind',
    })
  })
})
