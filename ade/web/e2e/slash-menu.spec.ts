import type { Page } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'
import { addSkillThatIsOff, pickTheSkillThatIsOff } from './skill-that-is-off'

/*
 * The composer's `/` menu in a real console, on the scripted stack of harness
 * integration UI-007: what it lists, that a command does what its row says,
 * and that nothing typed gets lost.
 */
const REPLY = "Five attempts cover the provider's usual outage window."
const SIDE_REPLY = "Eight would outlast the delivery receipt's expiry."

test.use({ scenario: 'console-side-chat' })

// By its heading: Lexical puts a list of its own around every menu.
const menu = (page: Page) =>
  page.getByRole('listbox', { name: 'Commands and skills' })
const row = (page: Page, name: string) =>
  menu(page).getByRole('option').filter({ hasText: name }).first()

test('lists, finds, and carries out what the page does itself', async ({
  page,
  stack,
}, info) => {
  const picture = (name: string) =>
    page.screenshot({ path: info.outputPath(`${name}.png`) })
  const conversation = stack.ready.session.id
  await page.setViewportSize({ width: 1440, height: 900 })
  await addSkillThatIsOff(stack)
  await openSession(page, stack)
  const transcript = page.locator(`[data-chat-session-id="${conversation}"]`)
  const input = page.getByRole('textbox', { name: 'message composer' })

  // Before a reply there is nothing a side chat could start from.
  await input.click()
  await page.keyboard.type('/side')
  await expect(row(page, 'side')).toHaveAttribute('aria-disabled', 'true')
  await expect(row(page, 'side')).toContainText('has none yet')
  await picture('1-not-yet')
  await page.keyboard.press('Escape')
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('Backspace')

  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  await expect(transcript).toContainText(REPLY)

  await input.click()
  await page.keyboard.type('/')
  for (const name of ['model', 'side', 'btw', 'compact']) {
    await expect(row(page, name)).toBeVisible()
  }
  await picture('2-menu')

  // Nothing found: the menu says so and Enter belongs to the message again.
  await page.keyboard.type('zzz')
  await expect(page.getByText('No matching command')).toBeVisible()
  await picture('3-nothing')
  for (let i = 0; i < 4; i += 1) await page.keyboard.press('Backspace')
  await pickTheSkillThatIsOff(menu(page), stack, picture)
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('Backspace')

  // Behind other words only what works there, and the words stay.
  await page.keyboard.type('Fix it /')
  await expect(row(page, 'model')).toBeVisible()
  await expect(row(page, 'compact')).toHaveCount(0)
  await page.keyboard.type('mod')
  await page.keyboard.press('Enter')
  await expect(
    page.locator('button[aria-label^="model"][aria-expanded="true"]'),
  ).toBeVisible()
  await expect(input).toHaveText('Fix it')
  await picture('4-model')
  await page.keyboard.press('Escape')
  await input.click()
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('Backspace')

  // The question goes to a new side chat and is answered there.
  await page.keyboard.type('/side Why five attempts and not eight?', {
    delay: 40,
  })
  await page.keyboard.press('Enter')
  const side = page.locator('[data-side-chat-view]')
  await expect(side).toContainText(SIDE_REPLY)
  await expect(
    side.locator('[data-message-role="user"]').filter({ hasText: 'not eight' }),
  ).toHaveCount(1)
  // The chat it left names it under the reply, and got no message.
  await expect(transcript).toContainText('Sidechat from here')
  await expect(
    transcript
      .locator('[data-message-role="user"]')
      .filter({ hasText: 'not eight' }),
  ).toHaveCount(0)
  await expect(input).toHaveText('')
  await picture('5-side')

  // On a phone the menu hangs above the composer, inside the screen.
  await page.getByRole('button', { name: 'Back to context' }).click()
  await openSession(page, stack)
  await page.setViewportSize({ width: 390, height: 844 })
  await input.click()
  await page.keyboard.type('/')
  await expect(row(page, 'model')).toBeVisible()
  const box = await menu(page).boundingBox()
  expect(box?.x).toBeGreaterThanOrEqual(0)
  expect((box?.x ?? 0) + (box?.width ?? 999)).toBeLessThanOrEqual(390)
  await picture('6-phone')
})
