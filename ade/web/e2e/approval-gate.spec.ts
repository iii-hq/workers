import { spawn } from 'node:child_process'
import { once } from 'node:events'
import type { Locator, Page } from '@playwright/test'
import {
  test as base,
  expect,
  expectPassingResult,
  type HarnessStack,
  openSession,
} from './harness-stack'

/*
 * A call that waits for approval, against the real engine, harness and
 * approval-gate (harness integration UI-013 and UI-014). Only the model is
 * scripted: each turn calls the run's own `water` function once, always with
 * the id `call_0`.
 *
 * The runner doesn't start the gate, so the `gate` fixture does. With its
 * shipped rules and mode `manual` it holds every call. "Another device" is
 * the stack's own SDK connection, which calls `approval::resolve`.
 *
 * How often `water` ran, and with what, is the scenario's own check
 * (`verify`, read here as the playground result).
 */
const CALL_ID = 'call_0'
const TOMATOES_DONE = 'The tomatoes are watered.'
const BEANS_MESSAGE = 'Now please water the beans in the garden as well.'
const BEANS_DONE = 'The beans are watered.'

const PRE_CALL_HOOK = 'harness::hook::on-pre-call'
const LIST_PENDING = 'approval::list-pending'

/** The functions the harness asks before it runs a call. */
async function preCallObservers(stack: HarnessStack): Promise<string[]> {
  const { hooks } = (await stack.invoke('harness::hooks::list', {})) as {
    hooks: { function_id: string; observers: { target: string }[] }[]
  }
  const hook = hooks.find((row) => row.function_id === PRE_CALL_HOOK)
  return hook?.observers.map((observer) => observer.target) ?? []
}

const test = base.extend<{ gate: undefined }>({
  gate: [
    async ({ stack }, use, testInfo) => {
      const bin = process.env.APPROVAL_GATE_BIN
      if (!bin) throw new Error('APPROVAL_GATE_BIN is required for this spec')
      // Only what the runner passes on to its own workers.
      const { PATH, HOME, LANG, RUST_LOG, LLVM_PROFILE_FILE } = process.env
      const child = spawn(bin, ['--url', stack.ready.engine_url], {
        cwd: stack.ready.run_root,
        env: { PATH, HOME, LANG, RUST_LOG, LLVM_PROFILE_FILE },
        stdio: ['ignore', 'pipe', 'pipe'],
      })
      const output: Buffer[] = []
      child.stdout.on('data', (chunk: Buffer) => output.push(chunk))
      child.stderr.on('data', (chunk: Buffer) => output.push(chunk))
      const exited = once(child, 'exit').then(([code, signal]) => {
        throw new Error(`approval-gate exited (code=${code}, signal=${signal})`)
      })
      try {
        await Promise.race([
          exited,
          expect
            .poll(() => preCallObservers(stack), { timeout: 30_000 })
            .toContain('approval::gate'),
        ])
        await stack.invoke('approval::set-mode', {
          session_id: stack.ready.session.id,
          mode: 'manual',
        })
        await use(undefined)
      } finally {
        child.kill()
        await exited.catch(() => undefined)
        await testInfo.attach('approval-gate.log', {
          body: Buffer.concat(output),
          contentType: 'text/plain',
        })
      }
    },
    { auto: true },
  ],
})

/** What the gate holds in this chat. */
async function heldCalls(stack: HarnessStack): Promise<unknown[]> {
  const { pending } = (await stack.invoke(LIST_PENDING, {
    session_id: stack.ready.session.id,
  })) as { pending: unknown[] }
  return pending
}

/** How often the page has had the gate's list of waiting calls. */
function countListsRead(page: Page): () => number {
  let read = 0
  page.on('websocket', (socket) => {
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string' || !payload.includes(LIST_PENDING)) return
      const frame = JSON.parse(payload)
      if (
        frame.type === 'invocationresult' &&
        frame.function_id === LIST_PENDING &&
        !frame.error
      )
        read += 1
    })
  })
  return () => read
}

function waterRows(page: Page, stack: HarnessStack): Locator {
  const functionId = stack.ready.functions.water
  expect(functionId).toBeTruthy()
  return page.locator(
    `[data-chat-session-id="${stack.ready.session.id}"] ` +
      `[data-message-role="function-call"][data-function-id="${functionId}"]`,
  )
}

const questions = (page: Page) => page.locator('[data-approval-actions]')

const reply = (page: Page, text: string) =>
  page.locator('[data-message-role="assistant"]', { hasText: text })

/** It is the transcript's row, not one the page made for the gate's word. */
async function expectRowOfTurn(row: Locator, turnId: string): Promise<void> {
  await expect(row).toHaveAttribute(
    'data-message-id',
    new RegExp(`^e_${turnId}_0_assistant:`),
  )
}

async function expectAsks(row: Locator): Promise<void> {
  await expect(row).toHaveAttribute('data-function-status', 'pending')
  await expect(row.locator('[data-message-action="approve"]')).toBeEnabled()
  await expect(row.locator('[data-message-action="deny"]')).toBeEnabled()
}

async function expectFinished(row: Locator): Promise<void> {
  await expect(row).toHaveAttribute('data-function-status', 'done')
}

async function send(
  stack: HarnessStack,
  message: string,
  key: string,
): Promise<string> {
  const sent = (await stack.invoke('harness::send', {
    ...stack.ready.send,
    message,
    idempotency_key: `${stack.ready.run_id}:${key}`,
  })) as { turn_id: string }
  return sent.turn_id
}

/** Send the first message, see its call ask, and allow it on another device. */
async function waterTomatoes(page: Page, stack: HarnessStack): Promise<string> {
  const rows = waterRows(page, stack)
  const completed = stack.waitForTurnCompleted()
  const turnId = await send(stack, stack.ready.message, 'tomatoes')

  // Once the row is the transcript's and asks, the page has heard of the call
  // from both sides: a second row would stand there by now.
  await expectRowOfTurn(rows.first(), turnId)
  await expectAsks(rows.first())
  await expect(rows).toHaveCount(1)
  await expect(questions(page)).toHaveCount(1)
  const held = { turn_id: turnId, function_call_id: CALL_ID }
  expect(await heldCalls(stack)).toMatchObject([held])

  expect(
    await stack.invoke('approval::resolve', {
      session_id: stack.ready.session.id,
      function_call_id: CALL_ID,
      decision: 'allow',
    }),
  ).toEqual({ resolved: true, turn_resumed: true })
  expect(await completed).toMatchObject({
    turn_id: turnId,
    status: 'completed',
  })
  await expect(reply(page, TOMATOES_DONE)).toHaveCount(1)
  await expectFinished(rows.first())
  await expect(rows).toHaveCount(1)
  await expect(questions(page)).toHaveCount(0)
  return turnId
}

/** Load the page again and open the chat, up to the gate's list being read. */
async function reopen(
  page: Page,
  stack: HarnessStack,
  listsRead: () => number,
): Promise<void> {
  const before = listsRead()
  await openSession(page, stack)
  await expect.poll(listsRead).toBeGreaterThan(before)
}

test.describe('a call approved on another device', () => {
  test.use({ scenario: 'console-held-call' })

  test('asks once, runs once, and does not ask again after a reload', async ({
    page,
    stack,
  }) => {
    const listsRead = countListsRead(page)
    await openSession(page, stack)
    const turnId = await waterTomatoes(page, stack)
    expect(await heldCalls(stack)).toEqual([])

    await reopen(page, stack, listsRead)
    const rows = waterRows(page, stack)
    await expect(reply(page, TOMATOES_DONE)).toHaveCount(1)
    await expect(rows).toHaveCount(1)
    await expectRowOfTurn(rows.first(), turnId)
    await expectFinished(rows.first())
    await expect(questions(page)).toHaveCount(0)

    expectPassingResult(await stack.finish())
  })
})

test.describe('a later call with the id of a finished one', () => {
  test.use({ scenario: 'console-held-call-same-id' })

  test('asks on its own row and runs once approved in the page', async ({
    page,
    stack,
  }) => {
    const listsRead = countListsRead(page)
    await openSession(page, stack)
    const tomatoes = await waterTomatoes(page, stack)

    const rows = waterRows(page, stack)
    const [first, second] = [rows.nth(0), rows.nth(1)]
    const completed = stack.waitForTurnCompleted()
    const beans = await send(stack, BEANS_MESSAGE, 'beans')

    await expectRowOfTurn(second, beans)
    await expectAsks(second)
    await expectRowOfTurn(first, tomatoes)
    await expectFinished(first)
    await expect(rows).toHaveCount(2)
    await expect(questions(page)).toHaveCount(1)
    const held = { turn_id: beans, function_call_id: CALL_ID }
    expect(await heldCalls(stack)).toMatchObject([held])

    await second.locator('[data-message-action="approve"]').click()
    expect(await completed).toMatchObject({
      turn_id: beans,
      status: 'completed',
    })
    await expect(reply(page, BEANS_DONE)).toHaveCount(1)

    const expectBothFinished = async () => {
      await expect(rows).toHaveCount(2)
      await expectRowOfTurn(first, tomatoes)
      await expectFinished(first)
      await expectRowOfTurn(second, beans)
      await expectFinished(second)
      await expect(questions(page)).toHaveCount(0)
    }
    await expectBothFinished()
    await reopen(page, stack, listsRead)
    await expectBothFinished()

    expectPassingResult(await stack.finish())
  })
})
