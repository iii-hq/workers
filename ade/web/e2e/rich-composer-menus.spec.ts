import type { Page } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'

/*
 * The menus of the rich text composer in a real console, on the scripted stack
 * of harness integration UI-007. What `/` lists and in which order is the same
 * list as the classic composer's (`slash-menu.spec.ts`); here it is about the
 * editor around it: the keys, the caret, and what a pick leaves behind.
 */
const REPLY = "Five attempts cover the provider's usual outage window."
const SIDE_REPLY = "Eight would outlast the delivery receipt's expiry."

test.use({ scenario: 'console-side-chat' })
test.beforeEach(({ page }) =>
  page.addInitScript(() => localStorage.setItem('iii-composer', 'rich')),
)

const menu = (page: Page) => page.locator('[data-composer-menu]')
const row = (page: Page, name: string) =>
  menu(page).getByRole('option').filter({ hasText: name }).first()
const editor = (page: Page) =>
  page.locator('[data-composer="rich"] .composer-rich').first()

async function empty(page: Page) {
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('Backspace')
}

test('lists, finds, and carries out what the page does itself', async ({
  page,
  stack,
}, info) => {
  const picture = (name: string) =>
    page.screenshot({ path: info.outputPath(`${name}.png`) })
  await page.setViewportSize({ width: 1440, height: 900 })
  await openSession(page, stack)
  const input = editor(page)

  // Before a reply there is nothing a side chat could start from.
  await input.click()
  await page.keyboard.type('/side')
  await expect(row(page, 'side')).toHaveAttribute('aria-disabled', 'true')
  await expect(row(page, 'side')).toContainText('has none yet')
  await page.keyboard.press('Escape')
  await expect(menu(page)).toHaveCount(0)
  await empty(page)

  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  await expect(page.getByText(REPLY)).toBeVisible()

  await input.click()
  await page.keyboard.type('/')
  for (const name of ['model', 'side', 'btw', 'compact']) {
    await expect(row(page, name)).toBeVisible()
  }
  await picture('1-menu')

  // Nothing found: the menu says so and Enter belongs to the message again.
  await page.keyboard.type('zzz')
  await expect(menu(page)).toContainText('No matching command')
  await picture('2-nothing')
  await empty(page)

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
  await page.keyboard.press('Escape')
  await input.click()
  await empty(page)

  // The question goes to a new side chat and is answered there.
  await page.keyboard.type('/side Why five attempts and not eight?')
  await page.keyboard.press('Enter')
  const side = page.locator('[data-side-chat-view]')
  await expect(side).toContainText(SIDE_REPLY)
  await expect(input).toHaveText('')
  await picture('3-side')
})

test('names a skill of the real Directory, and puts in its text', async ({
  page,
  stack,
}, info) => {
  await stack.invoke('directory::skills::create', {
    id: 'careful-review',
    content:
      '---\ntitle: Careful review\ndescription: Reads a change.\n---\n# Careful review\n\n- Read the diff\n- Say what breaks\n',
  })
  await page.setViewportSize({ width: 1440, height: 900 })
  await openSession(page, stack)
  const input = editor(page)

  await input.click()
  await page.keyboard.type('Use $careful')
  await expect(row(page, 'careful-review')).toContainText('Reads a change.')
  await page.keyboard.press('Enter')
  await expect(menu(page)).toHaveCount(0)
  await expect(input).toContainText('careful-review')
  await expect(input).not.toContainText('$')
  await empty(page)

  // The text alone, without the file's own heading of keys.
  await page.keyboard.type(':careful')
  await expect(row(page, 'careful-review')).toHaveAttribute(
    'aria-selected',
    'true',
  )
  await page.keyboard.press('Enter')
  await expect(input.locator('h1')).toHaveText('Careful review')
  await expect(input.locator('li')).toHaveCount(2)
  await expect(input).not.toContainText('description:')
  await page.screenshot({ path: info.outputPath('4-real-skill.png') })
})
