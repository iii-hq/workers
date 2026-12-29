/**
 * What a chat costs on the line, part of `pnpm test:cold-start`.
 *
 * Every byte between the page and the engine is counted, with a real engine,
 * the real `ade` and session-manager and a browser, while a person opens a
 * long chat, scrolls back once, looks into another one and returns, loses the
 * connection, and while an answer arrives in a chat that is not open.
 *
 * Bytes and calls, not time: the machine hardly moves them.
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
/** Nothing has come for this long: the step is over. */
const QUIET_MS = 1_500
const EXCHANGES = 150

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

interface Cost {
  /** Received from the engine. */
  kilobytes: number
  /** Functions the page called, with the size of what each answered. */
  calls: Record<string, { times: number; kilobytes: number }>
}

/** Counts what the page and the engine say to each other. */
function meter(page: Page) {
  let received = 0
  let last = Date.now()
  let calls = new Map<string, { times: number; bytes: number }>()
  const asked = new Map<string, string>()
  page.on('websocket', (socket) => {
    if (!/\/ws(\?|$)/.test(socket.url())) return
    socket.on('framesent', ({ payload }) => {
      const message = parsed(payload)
      const { invocation_id, function_id } = message
      if (!invocation_id || !function_id) return
      asked.set(invocation_id, function_id)
      const call = calls.get(function_id) ?? { times: 0, bytes: 0 }
      calls.set(function_id, { ...call, times: call.times + 1 })
    })
    socket.on('framereceived', ({ payload }) => {
      const bytes = Buffer.byteLength(payload)
      received += bytes
      last = Date.now()
      const name = asked.get(parsed(payload).invocation_id ?? '')
      const call = name ? calls.get(name) : undefined
      if (call) call.bytes += bytes
    })
  })
  return {
    /** What `act` costs, until nothing more comes. */
    async cost(act: () => Promise<unknown>): Promise<Cost> {
      received = 0
      calls = new Map()
      last = Date.now()
      await act()
      while (Date.now() - last < QUIET_MS) await sleep(100)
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
  invocation_id?: string
  function_id?: string
} {
  try {
    return JSON.parse(payload.toString()) ?? {}
  } catch {
    return {}
  }
}

const open = (page: Page, title: string) =>
  page
    .getByRole('button', { name: `open ${title}`, exact: true })
    .click({ position: { x: 40, y: 8 } })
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
    costs.console = await line.cost(async () => {
      await page.goto(door.url)
      await expect(
        page.getByRole('button', { name: 'open Garden', exact: true }),
      ).toBeVisible()
    })
    costs.open = await line.cost(async () => {
      await open(page, 'Garden')
      await shown(page, newest)
    })
    costs.scrollBack = await line.cost(async () => {
      await page.locator('[data-tail-scroll]:visible').first().hover()
      await page.mouse.wheel(0, -20_000)
      await sleep(500)
    })
    costs.switch = await line.cost(async () => {
      await open(page, 'Kitchen')
      await shown(page, `about Kitchen`)
    })
    costs.back = await line.cost(async () => {
      await open(page, 'Garden')
      await shown(page, `about Garden`)
    })
    costs.reconnect = await line.cost(async () => {
      door.takeOver(stack.adePort)
      await sleep(4_000)
    })
    costs.elsewhere = await line.cost(async () => {
      await worker.call({
        function_id: 'session::append-many',
        payload: {
          session_id: 'cellar',
          messages: longChat('Cellar').slice(-4),
        },
      })
    })
  } finally {
    await context.close()
    door.close()
    await worker.shutdown()
    await stack.stop()
  }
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
})
