// iii's `on-pre-call` hooks in a Claude Code conversation, over everything the
// call crosses: Claude Code's own PreToolUse hook, the worker's gate, the
// engine, the harness and the hook's worker.
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { after, before, test } from 'node:test'
import { sleep, startStack, until } from './stack.mjs'

const REASON = 'Run the tests before you push.'
const CHAT = 's_hooks'

let stack
let failed = false
/** What the hook that names `claude-code` was asked. */
const asked = []
/** What the hook that names no harness was asked. */
const others = []
/** What the hook that hears of ended calls was told. */
const heard = []
/** Runs while the first one thinks. */
let meanwhile = async () => {}
/** Its observer, and what sets it up again. */
let check
let observeCheck

const ran = (file) => existsSync(path.join(stack.project, file))
const chat = async () => JSON.stringify(await stack.call('session::messages', { session_id: CHAT }))

async function send(message) {
  const options = { metadata: { fs_scope: { root: stack.project } } }
  return stack.call('harness::send', { session_id: CHAT, harness: 'claude-code', message, options }, 60_000)
}

/** Sends `message` and waits for its turn to end. */
async function turn(message) {
  const { turn_id } = await send(message)
  return until(`the turn of "${message}"`, async () => {
    const status = await stack.call('harness::status', { session_id: CHAT, verbose: true })
    return status.turn_id === turn_id && status.status !== 'running' && status
  }, 90)
}

/** A step of one conversation: the ones after a failed step say nothing. */
const step = (name, run) =>
  test(name, async (t) => {
    if (failed) return t.skip('an earlier step failed')
    failed = true
    await run()
    failed = false
  })

before(async () => {
  assert.ok(process.env.E2E_BIN, 'E2E_BIN names the folder with iii and the workers (run-tests.sh sets it)')
  stack = await startStack(process.env.E2E_BIN)
  stack.iii.registerFunction('rules::check', async (input) => {
    asked.push(input)
    await meanwhile()
    return input.call.arguments.command.includes('pushed') ? { decision: 'deny', reason: REASON } : { decision: 'continue' }
  })
  stack.iii.registerFunction('rules::iii-only', async (input) => {
    others.push(input)
    return { decision: 'deny', reason: 'never here' }
  })
  // What it answers counts for nothing: the call is over.
  stack.iii.registerFunction('rules::heard', async (input) => {
    heard.push(input)
    return { decision: 'hold' }
  })
  const ended = { function_id: 'harness::hook::on-post-call', args: { harnesses: ['claude-code'] } }
  stack.iii.observe(ended, 'rules::heard')
  const point = 'harness::hook::on-pre-call'
  observeCheck = () => stack.iii.observe({ function_id: point, args: { harnesses: ['claude-code'], timeout_ms: 20_000 } }, 'rules::check')
  check = observeCheck()
  stack.iii.observe({ function_id: point }, 'rules::iii-only')
  await until('the hooks', async () => {
    const { hooks } = await stack.call('harness::hooks::list', {})
    const observers = (point) => hooks.find((hook) => hook.point === point).observers.length
    return observers('pre_call') >= 2 && observers('post_call') >= 1
  })
})

after(async () => {
  if (failed && stack) console.log(`the logs are in ${stack.logs}`)
  await stack?.stop({ keep: failed })
})

step('the harness says that a hook can refuse there', async () => {
  const entry = await until('Claude Code', async () => {
    const { harnesses } = await stack.call('harness::harnesses::list', {})
    return harnesses.find((harness) => harness.id === 'claude-code' && harness.state === 'ready')
  })
  assert.deepEqual(entry.hooks.pre_call, { can: ['deny'] })
  assert.deepEqual(entry.hooks.post_call, { can: [] })
})

step('a call no hook refuses runs', async () => {
  await turn('RUN touch allowed')
  assert.ok(ran('allowed'), await chat())
  const [input] = asked
  assert.equal(input.harness, 'claude-code')
  assert.equal(input.session_id, CHAT)
  assert.equal(input.call.function_id, 'claude-code::Bash')
  assert.equal(input.call.arguments.command, 'touch allowed')
})

step('a refused call does not run, and Claude and the person read why', async () => {
  const before = asked.length
  const { status } = await turn('RUN touch pushed')
  assert.ok(asked.length > before)
  assert.ok(!ran('pushed'))
  assert.equal(status, 'completed')
  assert.ok(stack.api.requests.some((request) => request.includes(REASON)))
  assert.ok((await chat()).includes(REASON))
})

step('a hook hears of the call that ran, and not of the refused one', async () => {
  const [input] = await until('the hook hears of it', () => heard.length > 0 && heard)
  assert.equal(input.harness, 'claude-code')
  assert.equal(input.session_id, CHAT)
  assert.equal(input.call.function_id, 'claude-code::Bash')
  assert.equal(input.call.arguments.command, 'touch allowed')
  assert.equal(input.result.is_error, false)
  assert.ok(Array.isArray(input.result.content))
  await sleep(1000)
  assert.equal(heard.length, 1)
})

step('a hook that names no harness is not asked', async () => {
  assert.deepEqual(others, [])
})

// Twenty seconds, as long as an update takes. The hook that was being asked is
// asked again.
step('a call that comes as the harness restarts waits for it, and runs', async () => {
  const before = asked.length
  let restarted
  meanwhile = async () => {
    if (restarted) return
    stack.kill('harness')
    restarted = sleep(20_000).then(stack.harness)
  }
  const { turn_id } = await send('RUN touch waited')
  await until('the command runs', () => ran('waited'), 90)
  meanwhile = async () => {}
  assert.ok(restarted && asked.length >= before + 2)
  await until('its turn ends', async () => {
    const status = await stack.call('harness::status', { session_id: CHAT, verbose: true })
    return status.turn_id === turn_id && status.status !== 'running'
  })
  assert.ok(!(await chat()).includes('could not be asked'))
})

// Claude Code's own rules allow every `touch` here, so the card is the hook's.
step('once the hook is gone, the person decides', async () => {
  const observers = async () => {
    const { hooks } = await stack.call('harness::hooks::list', {})
    return hooks.find((hook) => hook.point === 'pre_call').observers.length
  }
  const before = await observers()
  await check.dispose()
  await until('the hook is gone', async () => (await observers()) < before)
  await send('RUN touch without THEN touch without-too')
  const card = await until('the card', async () => {
    const { entries } = await stack.call('harness::ask::list', { session_id: CHAT })
    return entries.find((entry) => entry.state === 'open')
  }, 60)
  assert.ok(!ran('without'))
  assert.match(card.questions[0].question, /isn't there any more/)
  const answers = [{ header: 'Permission', choice: 'Go on without the hook' }]
  await stack.call('harness::ask::answer', { session_id: CHAT, question_id: card.question_id, answers, by: { channel: 'chat' } })
  await until('both commands run', () => ran('without') && ran('without-too'), 60)
  check = observeCheck()
  await until('the hook is back', async () => (await observers()) >= before)
  await turn('RUN touch pushed-again')
  assert.ok(!ran('pushed-again'))
})

// The first call loses its answer as the harness goes. For the second one the
// engine says "function not found", as it would of a harness that is too old to
// be asked: that one must not pass for it.
step('with the harness stopped, no call a hook must agree to runs', async () => {
  const before = asked.length
  meanwhile = async () => stack.kill('harness')
  await send('RUN touch while-away THEN touch still-away')
  await until('the hook is asked', () => asked.length > before)
  const refusals = () => Math.max(...stack.api.requests.map((request) => request.split('could not be asked').length - 1))
  await until('Claude reads twice that nobody could be asked', () => refusals() >= 2, 150)
  assert.ok(!ran('while-away') && !ran('still-away'))
  assert.equal(asked.length, before + 1)
})
