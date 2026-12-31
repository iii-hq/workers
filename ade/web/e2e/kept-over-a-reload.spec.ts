import type { Page } from '@playwright/test'
import { type ISdk, registerWorker } from 'iii-browser-sdk'
import {
  expect,
  expectPassingResult,
  type HarnessStack,
  openSession,
  test,
} from './harness-stack'

/**
 * A reload in the middle of a send, or of an edit in the queue, against the real
 * engine and harness of UI-012 (`console-kept-over-a-reload`). Its first turn
 * stands still until this spec answers `console-e2e::let-go`. Between the page and
 * the engine, a file's upload and the answer to a send can get lost.
 */

/** What the page kept of messages that are not settled yet. */
const kept = (page: Page) =>
  page.evaluate(
    () =>
      new Promise<string[]>((resolve) => {
        const open = indexedDB.open('iii-console-outbox')
        open.onerror = () => resolve([])
        // Not there yet: the page makes it, not this.
        open.onupgradeneeded = () => open.transaction?.abort()
        open.onsuccess = () => {
          const all = open.result
            .transaction('messages')
            .objectStore('messages')
            .getAll()
          all.onsuccess = () => {
            open.result.close()
            resolve(all.result.map((message) => message.text))
          }
        }
      }),
  )

/** The page's socket, where uploads or the answers to sends get lost. */
async function losing(page: Page) {
  const lost = { uploads: false, answers: false }
  const sends = new Set<string>()
  const parse = (message: string | Buffer) =>
    typeof message === 'string' ? JSON.parse(message) : {}
  await page.routeWebSocket(/.*/, (socket) => {
    const server = socket.connectToServer()
    socket.onMessage((message) => {
      const frame = parse(message)
      const calls = frame.type === 'invokefunction' ? frame.function_id : ''
      if (lost.uploads && calls === 'session::put-attachment') return
      if (lost.answers && calls === 'harness::send')
        sends.add(frame.invocation_id)
      server.send(message)
    })
    server.onMessage((message) => {
      const frame = parse(message)
      if (frame.type === 'invocationresult' && sends.has(frame.invocation_id))
        return
      socket.send(message)
    })
  })
  return lost
}

async function reload(page: Page, stack: HarnessStack) {
  await page.reload()
  const { id, title } = stack.ready.session
  await page
    .getByRole('button', { name: `open ${title}`, exact: true })
    .getByText(title, { exact: true })
    .click({ position: { x: 4, y: 4 } })
  await expect(page.locator(`[data-chat-session-id="${id}"]`)).toHaveAttribute(
    'data-chat-session-hydrated',
    'true',
  )
}

test.use({ scenario: 'console-kept-over-a-reload' })

let worker: ISdk | undefined
test.afterEach(async () => {
  await worker?.shutdown().catch(() => undefined)
})

test('a reload brings back an edit and an unsent message, and sends nothing twice', async ({
  page,
  stack,
}) => {
  let letGo = () => {}
  const gone = new Promise<void>((resolve) => {
    letGo = resolve
  })
  worker = registerWorker(stack.ready.engine_url)
  worker.registerFunction('console-e2e::let-go', async () => {
    await gone
    return {}
  })
  const lost = await losing(page)
  const composer = page.getByLabel('message composer')
  const waiting = page.locator('section[aria-label="queued messages"]')
  const said = (text: string) =>
    page.locator('[data-message-role="user"]', { hasText: text })

  await openSession(page, stack)
  await stack.send()
  await expect(said(stack.ready.message)).toHaveCount(1)

  // An edit of a waiting message.
  await composer.pressSequentially('The berries')
  await composer.press('Enter')
  const row = waiting.locator('li', { hasText: 'berries' })
  await expect(row).toHaveCount(1)
  await row.hover()
  await row.getByLabel('Edit', { exact: true }).click()
  await expect(composer).toHaveText('The berries')
  await composer.press('ControlOrMeta+a')
  await composer.pressSequentially('The ripe berries')
  await expect.poll(() => kept(page)).toEqual(['The ripe berries'])
  await reload(page, stack)
  await expect(composer).toHaveText('The ripe berries')
  await composer.press('Enter')
  await expect(row).toContainText('The ripe berries')
  await expect(composer).toHaveText('')

  // A message whose file never got up.
  lost.uploads = true
  await page
    .locator('.composer-shell input[type=file]')
    .first()
    .setInputFiles({
      name: 'map.pdf',
      mimeType: 'application/pdf',
      buffer: Buffer.from('%PDF-1.4 map'),
    })
  await expect(composer).toContainText('map.pdf')
  await composer.press('ControlOrMeta+End')
  await composer.pressSequentially('The plums')
  await composer.press('Enter')
  await expect(composer).toHaveText('')
  await expect
    .poll(async () => (await kept(page)).join())
    .toContain('The plums')
  lost.uploads = false
  await reload(page, stack)
  await expect(composer).toContainText('The plums')
  await expect(composer).toContainText('map.pdf')
  await expect(waiting).not.toContainText('The plums')
  await expect(said('The plums')).toHaveCount(0)
  await composer.press('ControlOrMeta+a')
  await composer.press('Backspace')
  await expect(composer).toHaveText('')

  // The model gets the words of the edit: UI-012 matches the request.
  const first = stack.waitForTurnCompleted()
  letGo()
  expect(await first).toMatchObject({ status: 'completed' })
  await expect(said('The ripe berries')).toHaveCount(1)

  // A message that arrived, and whose answer did not.
  lost.answers = true
  const second = stack.waitForTurnCompleted()
  await composer.pressSequentially('And the pears')
  await composer.press('Enter')
  expect(await second).toMatchObject({ status: 'completed' })
  await expect.poll(() => kept(page)).toEqual(['And the pears'])
  lost.answers = false
  await reload(page, stack)
  // Asked, and settled: it is there.
  await expect.poll(() => kept(page)).toEqual([])
  await expect(said('And the pears')).toHaveCount(1)
  await expect(composer).toHaveText('')

  expectPassingResult(await stack.finish())
})
