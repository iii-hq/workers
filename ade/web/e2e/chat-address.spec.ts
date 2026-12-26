import type { Page } from '@playwright/test'
import { expect, test } from './harness-stack'

/**
 * A chat at its own address. Going to another one reloads the page, so it
 * waits until a message on its way out has reached the harness.
 */

test.use({ scenario: 'console-streamed-text' })

/** Holds `harness::send` back on its way to the engine until it is let go. */
async function holdSends(page: Page) {
  const held: (() => void)[] = []
  let open = false
  await page.routeWebSocket('**/ws', (socket) => {
    const server = socket.connectToServer()
    socket.onMessage((message) => {
      const frame =
        typeof message === 'string'
          ? (JSON.parse(message) as { type?: string; function_id?: string })
          : null
      if (
        !open &&
        frame?.type === 'invokefunction' &&
        frame.function_id === 'harness::send'
      )
        held.push(() => server.send(message))
      else server.send(message)
    })
    server.onMessage((message) => socket.send(message))
  })
  return {
    count: () => held.length,
    letGo: () => {
      open = true
      for (const send of held) send()
    },
  }
}

const shows = (page: Page, session: string) =>
  expect(page.locator(`[data-chat-session-id="${session}"]`)).toHaveAttribute(
    'data-chat-session-hydrated',
    'true',
  )

test('waits for a message on its way out before it goes to another chat', async ({
  page,
  stack,
}) => {
  const chat = stack.ready.session.id
  const { session_id: other } = (await stack.invoke('session::create', {
    title: 'Another chat',
  })) as { session_id: string }
  const completed = stack.waitForTurnCompleted()
  const sends = await holdSends(page)
  await page.goto(
    new URL(`/#/chat/${encodeURIComponent(chat)}`, stack.consoleUrl).href,
  )
  await shows(page, chat)

  const composer = page.getByLabel('message composer')
  await composer.pressSequentially(stack.ready.message)
  await expect(composer).toHaveText(stack.ready.message)
  await page.getByRole('button', { name: 'send message' }).click()
  await expect.poll(sends.count).toBe(1)

  // The address changes while the message has not left. A reload would lose
  // this mark, and with it the message.
  await page.evaluate((id) => {
    Object.assign(window, { samePage: true })
    window.location.hash = `#/chat/${encodeURIComponent(id)}`
  }, other)
  await expect(page.locator('[data-chat-window-notice]')).toBeVisible()
  await shows(page, chat)
  expect(await page.evaluate(() => 'samePage' in window)).toBe(true)

  sends.letGo()
  await shows(page, other)
  expect(await page.evaluate(() => 'samePage' in window)).toBe(false)
  expect(await completed).toMatchObject({
    session_id: chat,
    status: 'completed',
  })

  // Back in the first chat: there once, and not in the composer any more.
  await page.goBack()
  await shows(page, chat)
  await expect(
    page.locator('[data-message-role="user"]', {
      hasText: stack.ready.message,
    }),
  ).toHaveCount(1)
  await expect(composer).toHaveText('')
  const { meta } = (await stack.invoke('session::get', {
    session_id: chat,
  })) as { meta: { draft?: string } }
  expect(meta.draft ?? '').toBe('')
  expect(sends.count()).toBe(1)

  // Not `expectPassingResult`: the page left in the middle of the turn, so the
  // engine's last calls to it fail, which the scenario's trace rule counts.
  const { evidence } = await stack.finish()
  expect(evidence).toMatchObject({
    generations_consumed: 1,
    status: { status: 'completed', turn_count: 1 },
  })
})
