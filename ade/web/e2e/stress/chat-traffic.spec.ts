/**
 * What a chat costs on the line, part of `pnpm test:cold-start`.
 *
 * What the page receives from the engine is counted, with a real engine, the
 * real `ade` and session-manager and a browser, while a person opens a
 * long chat, scrolls back once, looks into another one and returns, loses the
 * connection, while an answer arrives in a chat that is not open, and while an
 * agent works in the open one.
 *
 * Bytes and calls, not time: the machine hardly moves them.
 * `STRESS_BASELINE=1` prints them without failing.
 */

import { mkdirSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { expect, type Page, test } from '@playwright/test'
import { registerWorker } from 'iii-browser-sdk'
import { address } from './address'
import { startColdStartStack } from './cold-start-stack'

const REPORT_DIR = path.resolve(
  process.env.CONSOLE_STRESS_ARTIFACTS_DIR ??
    path.join(import.meta.dirname, '../../../../target/console-stress'),
)
const BASELINE = process.env.STRESS_BASELINE === '1'
/** Nothing has come for this long: the step is over. */
const QUIET_MS = 1_500
/** A step that is not over by then hangs. */
const STEP_MS = 30_000
const EXCHANGES = 150
/**
 * How many files the agent reads in the open chat. Each is about 20 kB, and
 * its result carries it twice: for the model and for the row.
 */
const FILES = 20
/** How often the answer in the other chat grows. */
const STREAMED = 40
const LAST = 'The late answer is complete.'
/** How long the engine stays away once the page has noticed. */
const GONE_MS = 1_500
/** A port where nobody answers. */
const NOBODY = 1

/**
 * The most each step may receive, in kB, and how often it may read a piece of
 * a transcript. A change that makes a step cheaper lowers its limit here.
 *
 * Most of what is not the transcript is the engine's function list, 63 kB with
 * the few workers of this engine and many times that in a full install.
 */
const LIMITS: Record<string, { kilobytes: number; pages: number }> = {
  /**
   * The console, up to the chat list. The function list 8 times, and pushed
   * twice more, or three times where the workers register further apart: 640 or
   * 705 kB.
   */
  console: { kilobytes: 770, pages: 0 },
  open: { kilobytes: 265, pages: 1 },
  scrollBack: { kilobytes: 190, pages: 1 },
  switch: { kilobytes: 265, pages: 1 },
  /** To a chat that was left a moment ago. */
  back: { kilobytes: 300, pages: 1 },
  /**
   * Mostly the console once more where the page loads anew. The chat is read
   * before that, and once more where the reload brings it back.
   */
  reconnect: { kilobytes: 1_250, pages: 2 },
  /** An answer is written, word by word, in a chat that is not open. */
  elsewhere: { kilobytes: 10, pages: 0 },
  /** An agent reads 20 files in the open chat. */
  working: { kilobytes: 900, pages: 0 },
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

function required(name: string): string {
  const value = process.env[name]
  if (!value) throw new Error(`${name} is not set (see e2e/stress/README.md)`)
  return path.resolve(value)
}

/** A question, a call with a long result and the answer, many times. */
function longChat(title: string) {
  const text = (words: string) => [{ type: 'text', text: words }]
  const reply = { role: 'assistant', model: 'made-up', provider: 'made-up' }
  return Array.from({ length: EXCHANGES }, (_, n) => {
    const at = n * 4 + 1
    const id = `call-${n}`
    return [
      {
        role: 'user',
        content: text(`Question ${n} about ${title}`),
        timestamp: at,
      },
      {
        ...reply,
        stop_reason: 'function_call',
        content: [
          {
            type: 'function_call',
            id,
            function_id: 'shell::exec',
            arguments: { command: `cat bed-${n}.txt` },
          },
        ],
        timestamp: at + 1,
      },
      {
        role: 'function_result',
        function_call_id: id,
        function_id: 'shell::exec',
        content: text(`line of bed ${n}\n`.repeat(1_200)),
        timestamp: at + 2,
      },
      {
        ...reply,
        stop_reason: 'end',
        content: text(`Answer ${n}. ${'It grows well. '.repeat(40)}`),
        timestamp: at + 3,
      },
    ]
  }).flat()
}

/** An agent reads files one after another and says so. */
function filesRead() {
  const reply = { role: 'assistant', model: 'made-up', provider: 'made-up' }
  const at = 1_000_000
  return [
    ...Array.from({ length: FILES }, (_, n) => {
      const file = `/work/plan-${n}.txt`
      const results = [
        { path: file, success: true, content: `a row of ${n}\n`.repeat(1_500) },
      ]
      const call = { id: `read-${n}`, function_id: 'coder::read-file' }
      return [
        {
          ...reply,
          stop_reason: 'function_call',
          content: [
            { type: 'function_call', ...call, arguments: { paths: [file] } },
          ],
          timestamp: at + n * 2,
        },
        {
          role: 'function_result',
          function_call_id: call.id,
          function_id: call.function_id,
          is_error: false,
          details: { results },
          content: [{ type: 'text', text: JSON.stringify({ results }) }],
          timestamp: at + n * 2 + 1,
        },
      ]
    }).flat(),
    {
      ...reply,
      stop_reason: 'end',
      content: [{ type: 'text', text: 'All of them are read.' }],
      timestamp: at + FILES * 2,
    },
  ]
}

interface Cost {
  /** Received from the engine. */
  kilobytes: number
  /** Functions the page called, with the size of what each answered. */
  calls: Record<string, { times: number; kilobytes: number }>
}

/** The Traces pane beside the chat reads at its own pace, and not for the chat. */
const NOT_THE_CHATS = /^engine::traces::/

/** What the page receives from the engine, before compression. */
function meter(page: Page) {
  let received = 0
  let last = Date.now()
  let calls = new Map<string, { times: number; bytes: number }>()
  /** Every question so far, and the ones without an answer. */
  const asked = new Map<string, string>()
  const waiting = new Map<string, string>()
  const count = (name: string, times: number, bytes: number) => {
    const call = calls.get(name) ?? { times: 0, bytes: 0 }
    calls.set(name, { times: call.times + times, bytes: call.bytes + bytes })
  }
  page.on('websocket', (socket) => {
    if (!/\/ws(\?|$)/.test(socket.url())) return
    // Nobody answers what was asked on a connection that is gone.
    socket.on('close', () => waiting.clear())
    socket.on('framesent', ({ payload }) => {
      const { type, action, invocation_id: id, function_id } = parsed(payload)
      if (type !== 'invokefunction' || !id || !function_id) return
      asked.set(id, function_id)
      if (NOT_THE_CHATS.test(function_id)) return
      if (!action) waiting.set(id, function_id)
      count(function_id, 1, 0)
    })
    socket.on('framereceived', ({ payload }) => {
      const { type, invocation_id: id, function_id } = parsed(payload)
      const question = asked.get(id ?? '')
      waiting.delete(id ?? '')
      if (question && NOT_THE_CHATS.test(question)) return
      const bytes = Buffer.byteLength(payload)
      received += bytes
      last = Date.now()
      if (question) count(question, 0, bytes)
      else {
        // Sent by the engine on its own: an event, or a word about the line.
        const event = function_id?.replace(/::console-[0-9a-f-]+$/, '')
        count(`(event) ${event ?? type ?? 'unknown'}`, 1, bytes)
      }
    })
  })
  return {
    /** What `act` costs, until every question is answered and nothing comes. */
    async cost(step: string, act: () => Promise<unknown>): Promise<Cost> {
      received = 0
      calls = new Map()
      last = Date.now()
      await act()
      // What it did elsewhere, as another client, may only be on its way here.
      last = Date.now()
      const deadline = Date.now() + STEP_MS
      while (waiting.size > 0 || Date.now() - last < QUIET_MS) {
        if (Date.now() > deadline) {
          const open = [...new Set(waiting.values())].join(', ')
          throw new Error(`${step} does not end; unanswered: ${open || 'none'}`)
        }
        await sleep(100)
      }
      const kilobytes = (bytes: number) => Math.round(bytes / 102.4) / 10
      return {
        kilobytes: kilobytes(received),
        calls: Object.fromEntries(
          [...calls]
            .sort(([, a], [, b]) => b.bytes - a.bytes)
            .map(([name, { times, bytes }]) => [
              name,
              { times, kilobytes: kilobytes(bytes) },
            ]),
        ),
      }
    },
  }
}

function parsed(payload: string | Buffer): {
  type?: string
  action?: unknown
  invocation_id?: string
  function_id?: string
} {
  try {
    return JSON.parse(payload.toString()) ?? {}
  } catch {
    return {}
  }
}

/** Reads of a transcript, whichever way. */
const pagesOf = ({ calls }: Cost) =>
  Object.entries(calls).reduce(
    (sum, [name, { times }]) =>
      /^session::messages/.test(name) ? sum + times : sum,
    0,
  )

function report(costs: Record<string, Cost>) {
  mkdirSync(REPORT_DIR, { recursive: true })
  writeFileSync(
    path.join(REPORT_DIR, 'chat-traffic.json'),
    JSON.stringify(costs, null, 2),
  )
  for (const [step, { kilobytes, calls }] of Object.entries(costs)) {
    console.log(`${step}: ${kilobytes} kB`)
    for (const [name, call] of Object.entries(calls))
      console.log(`    ${call.times} × ${name}, ${call.kilobytes} kB`)
  }
}

const row = (page: Page, title: string) =>
  page.getByRole('button', { name: `open ${title}`, exact: true })
const listed = (page: Page, title: string) =>
  expect(row(page, title)).toBeVisible()
const open = (page: Page, title: string) =>
  row(page, title).click({ position: { x: 40, y: 8 } })
const shown = (page: Page, text: string) =>
  expect(page.getByText(text, { exact: false }).first()).toBeVisible()

test('a chat sends no more than it has to', async ({ browser }) => {
  const stack = await startColdStartStack({
    engineBin: required('III_ENGINE_BIN'),
    adeBin: required('COLD_START_ADE_BIN'),
    logDir: path.join(REPORT_DIR, 'cold-start-logs', 'traffic'),
    sessions: {
      managerBin: required('COLD_START_SESSION_MANAGER_BIN'),
      titles: ['Garden', 'Kitchen', 'Cellar'],
      chat: longChat,
    },
  })
  const door = await address(stack.adePort)
  const context = await browser.newContext()
  const worker = registerWorker(stack.engineUrl)
  const costs: Record<string, Cost> = {}
  try {
    const page = await context.newPage()
    const line = meter(page)
    const newest = `Answer ${EXCHANGES - 1}.`
    costs.console = await line.cost('console', async () => {
      await page.goto(door.url)
      await listed(page, 'Garden')
    })
    costs.open = await line.cost('open', async () => {
      await open(page, 'Garden')
      await shown(page, newest)
    })
    costs.scrollBack = await line.cost('scrollBack', async () => {
      await page.locator('[data-tail-scroll]:visible').first().hover()
      await page.mouse.wheel(0, -20_000)
      await sleep(500)
    })
    costs.switch = await line.cost('switch', async () => {
      await open(page, 'Kitchen')
      await shown(page, `about Kitchen`)
    })
    costs.back = await line.cost('back', async () => {
      await open(page, 'Garden')
      await shown(page, `about Garden`)
    })
    costs.reconnect = await line.cost('reconnect', async () => {
      const overlay = page.locator('[data-engine-overlay]')
      door.state.engineTo = NOBODY
      door.takeOver(stack.adePort)
      await expect(overlay).toHaveAttribute('data-engine-overlay', 'lost')
      await sleep(GONE_MS)
      door.state.engineTo = null
      // The page loads anew or stays: both are fine, the bytes count.
      await expect(overlay).toHaveCount(0, { timeout: STEP_MS })
      await listed(page, 'Garden')
    })
    costs.elsewhere = await line.cost('elsewhere', async () => {
      const session_id = 'cellar'
      const { entry_ids } = await worker.call<
        { session_id: string; messages: unknown[] },
        { entry_ids: string[] }
      >({
        function_id: 'session::append-many',
        payload: { session_id, messages: longChat('Cellar').slice(-4) },
      })
      for (let words = 1; words <= STREAMED; words++) {
        await worker.call({
          function_id: 'session::update-message',
          payload: {
            session_id,
            entry_id: entry_ids.at(-1),
            content: [
              { type: 'text', text: `${'word '.repeat(words)}${LAST}` },
            ],
            ...(words < STREAMED
              ? { streaming: true }
              : { stop_reason: 'end' }),
          },
        })
      }
    })
    // The page was connected meanwhile, and the answer is there to be read.
    await line.cost('the other chat', async () => {
      await open(page, 'Cellar')
      await shown(page, LAST)
    })
    costs.working = await line.cost('working', async () => {
      // One call or result at a time: what a page does for each would be done
      // once for all of them in a burst.
      for (const message of filesRead()) {
        await worker.call({
          function_id: 'session::append-many',
          payload: { session_id: 'cellar', messages: [message] },
        })
        await sleep(50)
      }
      await shown(page, 'All of them are read.')
    })
  } finally {
    report(costs)
    await context.close()
    door.close()
    await worker.shutdown()
    await stack.stop()
  }
  if (BASELINE) return
  for (const [step, limit] of Object.entries(LIMITS)) {
    const cost = costs[step]
    expect
      .soft(cost.kilobytes, `${step}: kB received`)
      .toBeLessThanOrEqual(limit.kilobytes)
    expect
      .soft(pagesOf(cost), `${step}: pages of a transcript`)
      .toBeLessThanOrEqual(limit.pages)
  }
  // These read a page the browser does not have: none means nothing happened.
  for (const step of ['open', 'scrollBack', 'switch'])
    expect.soft(pagesOf(costs[step]), `${step}: read something`).toBe(1)
})
