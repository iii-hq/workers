import { expect, expectPassingResult, openSession, test } from './harness-stack'

/*
 * `/clear` in a real console, on the scripted stack of harness integration
 * UI-010: the scripted model answers the second message only when its request
 * holds nothing from before.
 */
const FIRST_TEXT = 'I will remember lantern.'
const SECOND_MESSAGE = 'Which word was it?'
const SECOND_TEXT = 'No word was said in this session.'

test.use({ scenario: 'console-fresh-session' })

test('the message after /clear reaches an agent that knows nothing', async ({
  page,
  stack,
}, info) => {
  const picture = (name: string) =>
    page.screenshot({ path: info.outputPath(`${name}.png`) })
  await page.setViewportSize({ width: 1440, height: 900 })
  await openSession(page, stack)
  const input = page.getByRole('textbox', { name: 'message composer' })
  const banner = page.locator('[data-fresh-session]')
  const row = page.getByRole('option').filter({ hasText: 'clear' }).first()

  // With nothing said yet there is nothing to clear.
  await input.click()
  await page.keyboard.type('/clear')
  await expect(row).toHaveAttribute('aria-disabled', 'true')
  await expect(row).toContainText('fresh already')
  await page.keyboard.press('Escape')
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('Backspace')

  const first = stack.waitForTurnCompleted()
  await stack.send()
  expect(await first).toMatchObject({ status: 'completed' })
  const transcript = page.locator(
    `[data-chat-session-id="${stack.ready.session.id}"]`,
  )
  await expect(transcript).toContainText(FIRST_TEXT)

  const arm = async () => {
    await input.click()
    await page.keyboard.type('/clear')
    await expect(row).toBeVisible()
    await expect(row).not.toHaveAttribute('aria-disabled', 'true')
    await page.keyboard.press('Enter')
    await expect(banner).toContainText('starts a fresh session')
    await expect(input).toHaveText('')
  }
  await arm()
  await banner.getByRole('button', { name: 'Keep the current session' }).click()
  await expect(banner).toHaveCount(0)
  await arm()
  await picture('1-armed')

  const second = stack.waitForTurnCompleted()
  await input.click()
  await page.keyboard.type(SECOND_MESSAGE)
  await page.keyboard.press('Enter')
  expect(await second).toMatchObject({ status: 'completed' })
  await expect(transcript).toContainText(SECOND_TEXT)
  await expect(banner).toHaveCount(0)

  // What was said stays, above the line; the command itself is no message.
  const line = transcript.getByRole('separator', { name: 'New session' })
  await expect(line).toHaveCount(1)
  const place = async (text: string) =>
    (await transcript.getByText(text).first().boundingBox())?.y ?? Number.NaN
  const at = (await line.boundingBox())?.y ?? Number.NaN
  expect(await place(FIRST_TEXT)).toBeLessThan(at)
  expect(await place(SECOND_MESSAGE)).toBeGreaterThan(at)
  await expect(
    page.locator('[data-message-role="user"]', { hasText: '/clear' }),
  ).toHaveCount(0)
  await picture('2-new-session')

  await page.setViewportSize({ width: 390, height: 844 })
  await arm()
  const box = await banner.boundingBox()
  expect(box?.x).toBeGreaterThanOrEqual(0)
  expect((box?.x ?? 0) + (box?.width ?? 999)).toBeLessThanOrEqual(390)
  await picture('3-phone')

  expectPassingResult(await stack.finish())
})
