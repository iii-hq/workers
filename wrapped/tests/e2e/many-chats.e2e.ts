/**
 * What a year of 2,000 chats costs: the time a person waits for the first look
 * and the next one, and the worker's memory. It took 3.5 s, 0.4 s and 264 MB on
 * a runner with 4 cores, and 5.8 s, 0.3 s and 325 MB on a busy server. The
 * budgets leave room for a slow machine. What they catch is a second count that
 * reads the year again, and a count that keeps or reads several times as much.
 */
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import type { Response } from '../../src/report/types.ts'
import { call, MINUTE, worker, YEAR } from './stack.ts'

const BUDGET = { firstSeconds: 15, nextSeconds: 2, workerMb: 500 }
const CHATS = 2_000
const PROMPTS = 11
const STEPS = 7
const FIRST = Date.UTC(YEAR, 0, 2, 12)
const MODELS = [
  ['anthropic', 'claude-opus-5-6'],
  ['openai-codex', 'gpt-6-astra'],
  ['google', 'gemini-3.8-flash'],
]
const words = (length: number) => 'made up words about nothing at all, '.repeat(length / 36)

/** 11 prompts, each with 7 calls, their results and an answer: 176 messages. */
async function write(n: number) {
  const { session_id } = await call<{ session_id: string }>('session::create', { title: `Made-up chat ${n}` })
  const [provider, model] = MODELS[n % MODELS.length]!
  // All in the year's first days, so that they are in the past whenever this runs but on New Year's.
  let at = FIRST + n * 10
  for (let prompt = 0; prompt < PROMPTS; prompt += 1) {
    const text = [{ type: 'text', text: words(400) }]
    await call('session::append', {
      session_id,
      entry_id: `e_idem_msg-many-${n}-${prompt}`,
      message: { role: 'user', timestamp: at, content: text },
    })
    const answer = { role: 'assistant', provider, model, usage: { input: 9_000, output: 300, cost_usd: 0.01 } }
    const messages: Record<string, unknown>[] = []
    for (let step = 0; step < STEPS; step += 1) {
      const id = `call-${n}-${prompt}-${step}`
      const made = { type: 'function_call', id, function_id: 'shell::exec', arguments: { command: words(200) } }
      messages.push(
        { ...answer, stop_reason: 'function_call', timestamp: at + step * 2_000, content: [...text, made] },
        {
          role: 'function_result',
          function_call_id: id,
          function_id: 'shell::exec',
          timestamp: at + step * 2_000 + 1_000,
          content: [{ type: 'text', text: words(3_000) }],
        },
      )
    }
    messages.push({ ...answer, stop_reason: 'end', timestamp: at + MINUTE, content: text })
    await call('session::append-many', { session_id, messages })
    at += 2 * MINUTE
  }
}

/** The most memory the worker ever had. Only Linux tells. */
const peakMb = () =>
  process.platform === 'linux'
    ? Number(/VmHWM:\s+(\d+)/.exec(readFileSync(`/proc/${worker.pid}/status`, 'utf8'))?.[1]) / 1024
    : 0

const timed = async () => {
  const start = performance.now()
  const { report, unread_chats } = await call<Response>('wrapped::report', { year: YEAR }, 5 * MINUTE)
  assert.equal(unread_chats, 0)
  assert.equal(report.prompts, CHATS * PROMPTS)
  return (performance.now() - start) / 1_000
}

test('2,000 chats are counted within the budget', async (t) => {
  let next = 0
  const start = performance.now()
  await Promise.all(
    Array.from({ length: 24 }, async () => {
      while (next < CHATS) await write(next++)
    }),
  )
  t.diagnostic(`written in ${Math.round((performance.now() - start) / 1_000)} s`)
  const took = { firstSeconds: await timed(), nextSeconds: await timed(), workerMb: peakMb() }
  t.diagnostic(JSON.stringify(took))
  for (const [what, budget] of Object.entries(BUDGET))
    assert.ok(took[what as keyof typeof took] <= budget, `${what}: ${took[what as keyof typeof took]}, over ${budget}`)
})
