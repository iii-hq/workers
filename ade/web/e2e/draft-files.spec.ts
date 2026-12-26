import type { Page } from '@playwright/test'
import {
  expect,
  expectPassingResult,
  type HarnessStack,
  openSession,
  test,
} from './harness-stack'

/**
 * A file parked with a draft whose stored copy is gone: session-manager
 * refuses the draft's list of files from then on, words included.
 */

test.use({ scenario: 'streamed-text' })

const BYTES = 'a,b\n1,2\n'

interface Draft {
  draft?: string
  draft_attachments?: { attachment_id: string; name: string }[]
}
/** The draft as the session has it, its files by name. */
async function draftOf(stack: HarnessStack) {
  const { meta } = (await stack.invoke('session::get', {
    session_id: stack.ready.session.id,
  })) as { meta: Draft }
  return {
    // Each chip leaves a space in the words.
    words: (meta.draft ?? '').replace(/\s+/g, ' ').trim(),
    files: Object.fromEntries(
      (meta.draft_attachments ?? []).map((a) => [a.name, a.attachment_id]),
    ),
  }
}
const namesOf = async (stack: HarnessStack) =>
  Object.keys((await draftOf(stack)).files).sort()

const attach = (page: Page, name: string) =>
  page
    .locator('input[type=file]')
    .first()
    .setInputFiles({ name, mimeType: 'text/csv', buffer: Buffer.from(BYTES) })
const chip = (page: Page, name: string) =>
  page.getByRole('button', { name: `remove ${name}`, exact: true })

/** A chat with `numbers.csv` in its draft: the id of the stored copy. */
async function withFile(page: Page, stack: HarnessStack): Promise<string> {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  await openSession(page, stack)
  await page.getByLabel('message composer').click()
  await page.keyboard.type('See the numbers')
  await attach(page, 'numbers.csv')
  await expect(chip(page, 'numbers.csv')).toBeVisible()
  await expect.poll(() => namesOf(stack)).toEqual(['numbers.csv'])
  return (await draftOf(stack)).files['numbers.csv']
}
async function expectStoredAgain(stack: HarnessStack, before: string) {
  const { files } = await draftOf(stack)
  expect(files['numbers.csv']).not.toBe(before)
  const stored = (await stack.invoke('session::get-attachment', {
    session_id: stack.ready.session.id,
    attachment_id: files['numbers.csv'],
  })) as { data: string }
  expect(Buffer.from(stored.data, 'base64').toString()).toBe(BYTES)
}

test('words are saved although a file was deleted behind the draft, and it is stored again', async ({
  page,
  stack,
}) => {
  const before = await withFile(page, stack)
  expect(
    await stack.invoke('session::delete-attachment', {
      session_id: stack.ready.session.id,
      attachment_id: before,
    }),
  ).toMatchObject({ deleted: true })
  expect(await namesOf(stack)).toEqual([])

  // Going on: more words, and a second file, which names the whole list.
  await page.keyboard.press('End')
  await page.keyboard.type('and the letters')
  await attach(page, 'letters.csv')
  await expect
    .poll(() => namesOf(stack))
    .toEqual(['letters.csv', 'numbers.csv'])
  expect((await draftOf(stack)).words).toBe('See the numbers and the letters')
  await expectStoredAgain(stack, before)
  await expect(page.locator('[data-not-in-draft]')).toHaveCount(0)

  expectPassingResult(await stack.finish())
})

test('a file removed and brought back by an undo is stored again, also over a reload', async ({
  page,
  stack,
}) => {
  const before = await withFile(page, stack)
  await chip(page, 'numbers.csv').click()
  await expect.poll(() => namesOf(stack)).toEqual([])
  await page.getByLabel('message composer').click()
  await page.keyboard.press('ControlOrMeta+z')
  await expect(chip(page, 'numbers.csv')).toBeVisible()
  await expect.poll(() => namesOf(stack)).toEqual(['numbers.csv'])
  await expectStoredAgain(stack, before)

  await page.reload()
  await openSession(page, stack)
  await expect(chip(page, 'numbers.csv')).toBeVisible()
  await expect(page.getByLabel('message composer')).toContainText(
    'See the numbers',
  )

  expectPassingResult(await stack.finish())
})

test('a file that can not be stored again says so at its chip, and takes no words with it', async ({
  page,
  stack,
}) => {
  const before = await withFile(page, stack)

  // The page loads the draft again, and never gets the bytes of its file.
  let dropped = 0
  await page.routeWebSocket('**/ws', (socket) => {
    const server = socket.connectToServer()
    server.onMessage((message) => {
      if (typeof message === 'string') {
        const response = JSON.parse(message)
        if (
          response.type === 'invocationresult' &&
          response.function_id === 'session::get-attachment'
        ) {
          dropped += 1
          return
        }
      }
      socket.send(message)
    })
  })
  await page.reload()
  await openSession(page, stack)
  await expect(chip(page, 'numbers.csv')).toBeVisible()
  await expect.poll(() => dropped).toBeGreaterThan(0)
  const lost = page.locator('[data-not-in-draft]')
  await expect(lost).toHaveCount(0)

  expect(
    await stack.invoke('session::delete-attachment', {
      session_id: stack.ready.session.id,
      attachment_id: before,
    }),
  ).toMatchObject({ deleted: true })
  // Not a click: the middle of the composer can be the chip's remove button.
  await page.getByLabel('message composer').focus()
  await page.keyboard.press('End')
  await page.keyboard.type(' and the letters')
  await attach(page, 'letters.csv')

  await expect(lost).toHaveCount(1)
  await expect(lost).toContainText('numbers.csv')
  await expect(lost).toContainText('attach it again')
  await expect.poll(() => namesOf(stack)).toEqual(['letters.csv'])
  expect((await draftOf(stack)).words).toBe('See the numbers and the letters')

  // Removed, it is no longer in the way of anything.
  await chip(page, 'numbers.csv').click()
  await expect(lost).toHaveCount(0)
  await expect(chip(page, 'letters.csv')).toBeVisible()

  expectPassingResult(await stack.finish())
})
