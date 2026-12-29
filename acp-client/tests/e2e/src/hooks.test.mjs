// iii's `on-pre-call` hooks in the conversation of an ACP agent, over
// everything a permission request crosses: the agent, acp-client, the engine,
// the harness and the hook's worker.
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { after, before, test } from 'node:test'
import { startStack, until } from './stack.mjs'

const REASON = 'Run the tests before you push.'
const HARNESS = 'acp-scripted'
const CHAT = 's_hooks'

let stack
let failed = false
/** What the hook that names the agent was asked. */
const asked = []
/** What the hook that names no harness was asked. */
const others = []
/** Runs while the first one thinks. */
let meanwhile = async () => {}

const ran = (file) => existsSync(path.join(stack.project, file))
/** The transcript with its notices, which are no messages. */
const chat = async () => JSON.stringify(await stack.call('session::messages', { session_id: CHAT, include_custom: true }))

async function send(message) {
  const options = { metadata: { fs_scope: { root: stack.project } } }
  return stack.call('harness::send', { session_id: CHAT, harness: HARNESS, message, options }, 60_000)
}

/** Sends `message` and waits for its turn to end. */
async function turn(message) {
  const { turn_id } = await send(message)
  return until(`the turn of "${message}"`, async () => {
    const status = await stack.call('harness::status', { session_id: CHAT, verbose: true })
    return status.turn_id === turn_id && status.status !== 'running' && status
  })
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
  const point = 'harness::hook::on-pre-call'
  stack.iii.observe({ function_id: point, args: { harnesses: [HARNESS], timeout_ms: 20_000 } }, 'rules::check')
  stack.iii.observe({ function_id: point }, 'rules::iii-only')
  await until('both hooks', async () => {
    const { hooks } = await stack.call('harness::hooks::list', {})
    return hooks.find((hook) => hook.point === 'pre_call').observers.length >= 2
  })
})

after(async () => {
  if (failed && stack) console.log(`the logs are in ${stack.logs}`)
  await stack?.stop({ keep: failed })
})

step('the harness says that a hook can refuse what the agent asks for', async () => {
  const entry = await until('the agent', async () => {
    const { harnesses } = await stack.call('harness::harnesses::list', {})
    return harnesses.find((harness) => harness.id === HARNESS && harness.state === 'ready')
  })
  assert.deepEqual(entry.hooks, { pre_call: { can: ['deny'], only_when_asked: true } })
})

step('a request no hook refuses goes on, and the command runs', async () => {
  await turn('RUN touch allowed')
  assert.ok(ran('allowed'), await chat())
  assert.deepEqual(stack.answers(), ['yes touch allowed'])
  const [input] = asked
  assert.equal(input.harness, HARNESS)
  assert.equal(input.session_id, CHAT)
  assert.equal(input.call.arguments.command, 'touch allowed')
})

// "Allow every request" is on: the hook comes before it.
step('a refused command does not run, and the chat says why', async () => {
  const { status } = await turn('RUN touch pushed')
  assert.equal(stack.answers().at(-1), 'no touch pushed')
  assert.ok(!ran('pushed'))
  assert.equal(status, 'completed')
  assert.ok((await chat()).includes(`Scripted may not run “touch pushed” here. ${REASON}`), await chat())
})

step('a hook that names no harness is not asked', async () => {
  assert.deepEqual(others, [])
})

// The first request loses its answer as the harness goes. For the second one
// the engine says "function not found", as it would of a harness that is too
// old to be asked: that one must not pass for it.
step('with the harness stopped, no command a hook must agree to runs', async () => {
  const [before, answered] = [asked.length, stack.answers().length]
  meanwhile = async () => stack.kill('harness')
  await send('RUN touch while-away THEN touch still-away')
  await until('both requests are answered', () => stack.answers().length >= answered + 2, 90)
  assert.deepEqual(stack.answers().slice(answered), ['no touch while-away', 'no touch still-away'])
  assert.ok(!ran('while-away') && !ran('still-away'))
  assert.equal(asked.length, before + 1)
})
