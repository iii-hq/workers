import type { Page } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'

/**
 * What goes wrong around the model is one row per spell: quiet once an answer
 * got through, and the card while the person has to act. The records are those
 * the harness writes, in a real session-manager.
 */
test.use({ scenario: 'streamed-text' })

const CHAT = 's_model_trouble'
const DOWN = 'router/provider_unavailable'
const SIGNED_OUT = 'router/provider_auth_expired'

type Entry = [id: string, minute: number, what: Record<string, unknown>]

const START = Date.now() - 3 * 60 * 60_000
const at = (minute: number) => START + minute * 60_000
const said = (id: string, minute: number, text: string): Entry => [
  id,
  minute,
  {
    message: {
      role: 'user',
      content: [{ type: 'text', text }],
      timestamp: at(minute),
    },
  },
]
const answered = (turn: string, minute: number, text: string): Entry => [
  `e_${turn}_0_assistant`,
  minute,
  {
    message: {
      role: 'assistant',
      content: [{ type: 'text', text }],
      stop_reason: 'end',
      provider: 'openai',
      model: 'gpt-6-sol',
      timestamp: at(minute),
    },
  },
]
const record = (
  id: string,
  minute: number,
  custom_type: 'error' | 'recovery',
  code: string,
  detail: string,
  status = 'error',
): Entry => [
  id,
  minute,
  {
    custom: {
      custom_type,
      data: {
        status,
        code,
        detail,
        summary: detail,
        provider: 'openai',
        timestamp: at(minute),
      },
    },
  },
]

const CHAT_SO_FAR: Entry[] = [
  said('e_idem_msg-1', 0, 'Is the deploy through?'),
  record('e_t1_r1', 1, 'recovery', DOWN, '503 first try', 'recovering'),
  record('e_t1_r2', 2, 'recovery', DOWN, '503 second try', 'recovering'),
  record('e_t1_r3', 3, 'recovery', DOWN, 'recovered', 'recovered'),
  answered('t1', 4, 'The deploy is through.'),
  said('e_idem_msg-2', 10, 'And the tests?'),
  record('e_t2_error', 11, 'error', DOWN, '503 at noon'),
  record('e_t3_error', 41, 'error', DOWN, '503 half an hour later'),
  record('e_t4_error', 71, 'error', DOWN, '503 an hour later'),
  answered('t5', 90, 'All tests pass.'),
  said('e_idem_msg-3', 100, 'Publish it.'),
  record('e_t6_error', 101, 'error', SIGNED_OUT, '401 the first time'),
  record('e_t7_error', 131, 'error', SIGNED_OUT, '401 the second time'),
]

const fits = (page: Page) =>
  page.evaluate(() => {
    const line = document.querySelector('[data-trouble] button span')
    return line !== null && line.scrollWidth <= line.clientWidth
  })

test('a spell of trouble is one row, and the card only while it needs you', async ({
  page,
  stack,
}, testInfo) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  await stack.invoke('session::ensure', {
    session_id: CHAT,
    title: 'Night run',
  })
  for (const [entry_id, , what] of CHAT_SO_FAR) {
    await stack.invoke('session::append', {
      session_id: CHAT,
      entry_id,
      ...what,
    })
  }
  await page.setViewportSize({ width: 1280, height: 900 })
  await openSession(page, stack)
  await page
    .getByRole('button', { name: 'open Night run', exact: true })
    .getByText('Night run', { exact: true })
    .click()
  const chat = page.locator(`[data-chat-session-id="${CHAT}"]`)
  await expect(chat.getByText('Publish it.')).toBeVisible()

  // iii got over the first one by itself: it is behind the line of its turn.
  await expect(chat.getByText('Is the deploy through?')).toBeVisible()
  await expect(chat.locator('[data-message-id="e_t1_r1"]')).toHaveCount(0)

  // Three turns failed on the same thing until one got through.
  const over = chat.locator('[data-trouble="over"]')
  await expect(over).toHaveCount(1)
  await expect(over.getByRole('button')).toContainText('didn’t answer')
  await expect(over.getByRole('button')).toContainText('3 times')
  expect(await fits(page)).toBe(true)

  // The sign-in is the person's: its card, and the time before it on a line.
  const card = chat.locator('[data-message-role="turn-failure"]')
  await expect(card).toHaveCount(1)
  await expect(card).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath('rows.png') })

  await over.getByRole('button').click()
  await expect(over.locator('[data-trouble-event]')).toHaveText([
    /503 at noon/,
    /503 half an hour later/,
    /503 an hour later/,
  ])
  const needsYou = chat.locator('[data-trouble="needs-you"]')
  await needsYou.getByRole('button', { name: /^2 times since/ }).click()
  await expect(needsYou.locator('[data-trouble-event]')).toHaveText([
    /401 the first time/,
    /401 the second time/,
  ])
  await page.screenshot({ path: testInfo.outputPath('open.png') })

  await page.setViewportSize({ width: 390, height: 844 })
  await expect(over).toBeVisible()
  expect(await fits(page)).toBe(true)
  await page.screenshot({ path: testInfo.outputPath('phone.png') })
})
