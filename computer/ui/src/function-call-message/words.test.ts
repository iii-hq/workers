// Run: node --test src/function-call-message/words.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { computerRowSummary } from './words.ts'

const ok = (details: unknown) => ({ content: [], details })
const running = { running: true, output: undefined }
const waiting = { pendingApproval: true, output: undefined }
const declined = { output: { error: { details: { status: 'denied', denied_by: 'user' } } } }
const failed = { output: { error: { kind: 'function_error', message: 'busy' } } }

const words = (op: string, input: unknown, output: unknown = {}, extra: object = {}) =>
  computerRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `computer::${op}`,
    input,
    output: ok(output),
    createdAt: 0,
    ...extra,
  })

function table(rows: [op: string, input: unknown, output: unknown, summary: unknown][]) {
  for (const [op, input, output, summary] of rows)
    it(`${op} ${JSON.stringify(input)} ${JSON.stringify(output)}`, () => {
      assert.deepEqual(words(op, input, output), summary)
    })
}

describe('computer::act', () => {
  const pressed = 'dispatched invoke on e3 (button "Save \\"all\\""); effect not verified'
  table([
    ['act', { action: 'click', x: 1, y: 2 }, { ok: true, detail: '' }, { title: 'Clicked on the screen' }],
    ['act', { action: 'scroll', scroll_y: -3 }, { ok: true }, { title: 'Scrolled up on the screen' }],
    ['act', { action: 'type', text: 'SECRET' }, { ok: true }, { title: 'Typed on the computer' }],
    ['act', { action: 'press', keys: ['ctrl', 'c'] }, { ok: true }, { title: 'Pressed ctrl+c' }],
    ['act', { action: 'press', keys: ['S', 'E'] }, { ok: true }, { title: 'Pressed a key' }],
    ['act', { action: 'press', keys: ['shift', 'S'] }, { ok: true }, { title: 'Pressed a key' }],
    ['act', { action: 'invoke', ref: 'e3' }, { ok: true, detail: pressed }, { title: 'Pressed “Save "all"”' }],
    [
      'act',
      { action: 'set_value', ref: 'e4', text: 'SECRET' },
      { ok: true, detail: 'dispatched set_value on e4 (text_field "SECRET")' },
      { title: 'Filled in a field on the screen' },
    ],
    ['act', undefined, {}, null],
  ])

  it('follows the state of the call', () => {
    const input = { action: 'click' }
    assert.equal(words('act', input, 0, running)?.title, 'Clicking on the screen')
    assert.equal(words('act', input, 0, waiting)?.title, 'Click on the screen')
    assert.equal(words('act', input, 0, declined)?.title, 'Declined to click on the screen')
    assert.equal(words('act', input, 0, failed)?.title, 'Failed to click on the screen')
  })
})

describe('computer::run', () => {
  const run = { goal: 'Log in with SECRET', app_name: 'Notes' }
  const step = { operation: 'CLICK', changed: true }
  table([
    ['run', run, { status: 'done', steps: [step, step] }, { title: 'Took 2 steps in Notes' }],
    ['run', run, { status: 'running', steps: [] }, { title: 'Started clicking and typing in Notes' }],
    [
      'run',
      run,
      { status: 'blocked', steps: [step] },
      { title: 'Took 1 step in Notes', subtitle: 'It found no way to go on', failed: true },
    ],
    [
      'run',
      run,
      { status: 'judge_unavailable', steps: [] },
      {
        title: 'Failed to click and type in Notes',
        subtitle: 'No judge was there to choose the steps',
        failed: true,
      },
    ],
    [
      'run::status',
      {},
      { run: { run: 'r', app: 'Notes', stage: 'ended', status: 'stalled' } },
      { title: 'Checked the work in Notes', subtitle: 'Nothing changed in the app any more', failed: true },
    ],
    ['run::stop', {}, { ok: true, was_running: false }, { title: 'Found no work in an app to stop' }],
  ])

  it('an approval says what it will do, not the goal', () => {
    assert.deepEqual(words('run', run, 0, waiting), { title: 'Click and type in Notes' })
  })
})

describe('the rest of the computer', () => {
  const noTree = {
    content: [{ type: 'image' }, { type: 'text', text: 'Desktop\na11y tree unavailable: busy: x' }],
    details: { session_id: 'c1' },
  }
  table([
    ['screenshot', {}, { content: [], details: {} }, { title: 'Took a screenshot of the computer' }],
    [
      'observe',
      { include_a11y: true, app_name: 'Notes' },
      noTree,
      { title: 'Read what Notes shows', subtitle: 'Only as a picture: the controls could not be read' },
    ],
    [
      'find',
      { selector: "text_field[name='Title'][value='SECRET']", app_name: 'Notes' },
      { matches: 1 },
      { title: 'Looked for “Title” in Notes' },
    ],
    [
      'find',
      { selector: "button[value='SECRET']" },
      { matches: 0, truncated: true },
      {
        title: 'Found no such control on the screen',
        subtitle: 'The search ended early, so it may still be there',
      },
    ],
    ['sessions::start', {}, { endpoint: 'native' }, { title: 'Took control of this machine' }],
    ['sessions::start', { image: 'desktop' }, { endpoint: 'sandbox:x' }, { title: 'Took control of a new sandbox desktop' }],
    [
      'sessions::start',
      {},
      { endpoint: 'wss://me:SECRET@pc.example:8000/ws?token=SECRET' },
      { title: 'Took control of the computer at pc.example:8000' },
    ],
    [
      'sessions::stop',
      {},
      { ok: true, was_running: false },
      { title: 'Found no computer to let go of', subtitle: 'Its session had already ended' },
    ],
    ['displays', {}, { displays: [] }, { title: 'Found no displays' }],
    ['journal::keep', { enabled: false }, {}, { title: 'Deleted the record of what was done on the computers' }],
    ['frame', {}, {}, null],
  ])
})
