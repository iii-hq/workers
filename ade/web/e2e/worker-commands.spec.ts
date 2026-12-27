import type { Page } from '@playwright/test'
import { registerWorker } from 'iii-browser-sdk'
import { expect, openSession, test } from './harness-stack'

/*
 * Commands that a worker brings (ade/skills/commands.md), with a worker on the
 * real engine: the console finds them by their metadata, calls them with what
 * was written, and shows what they answer. On the scripted stack of harness
 * integration UI-007.
 */
test.use({ scenario: 'console-side-chat' })

const row = (page: Page, name: string) =>
  page
    .getByRole('listbox')
    .getByRole('option')
    .filter({ hasText: name })
    .first()

test('lists and runs the commands of a worker', async ({ page, stack }) => {
  const calls: unknown[] = []
  const board = registerWorker(stack.ready.engine_url)
  const command = (
    name: string,
    description: string,
    answer: (text: string) => unknown,
  ) =>
    board.registerFunction(
      `garden-board::command::${name}`,
      async (payload: { text: string; session_id: string }) => {
        calls.push({ name, text: payload.text, session: payload.session_id })
        return answer(payload.text)
      },
      {
        description,
        metadata: { internal: true, command: { name, description } },
      },
    )
  command('standup', 'Write a standup', (text) => ({
    insert: `Summarise the tickets of ${text}.`,
    notice: '3 tickets <b>found</b>',
  }))
  command('water', 'Water the pear tree', () => {
    throw new Error('The tap is closed.')
  })
  command('book', 'Copy a whole book', () => ({ insert: 'x'.repeat(20_001) }))

  try {
    // The engine answers for them once they are registered.
    await expect
      .poll(async () =>
        JSON.stringify(
          await stack.invoke('engine::functions::list', {
            include_internal: true,
          }),
        ),
      )
      .toContain('garden-board::command::book')
    await page.setViewportSize({ width: 1440, height: 900 })
    await openSession(page, stack)
    const input = page.getByRole('textbox', { name: 'message composer' })
    const type = async (text: string) => {
      await input.click()
      await page.keyboard.type(text, { delay: 40 })
    }
    const clear = async () => {
      await input.click()
      await page.keyboard.press('ControlOrMeta+a')
      await page.keyboard.press('Backspace')
    }

    // Picked in the menu, it waits for words; sent, it fills the composer.
    await type('/stand')
    await expect(row(page, 'standup')).toContainText('garden-board')
    await page.keyboard.press('Enter')
    await expect(input).toHaveText(/^\/standup\s*$/)
    await page.keyboard.type('Friday', { delay: 40 })
    await page.keyboard.press('Enter')
    await expect(input).toHaveText('Summarise the tickets of Friday.')
    // As text, never as markup.
    await expect(
      page.getByText('garden-board: 3 tickets <b>found</b>'),
    ).toBeVisible()
    expect(calls).toEqual([
      { name: 'standup', text: 'Friday', session: stack.ready.session.id },
    ])
    await clear()

    // One that fails, or answers more than fits, gives the words back.
    for (const [typed, why] of [
      ['/water the pear tree', 'The tap is closed.'],
      ['/book of pears', '20001 characters'],
    ]) {
      await type(typed)
      await page.keyboard.press('Enter')
      await expect(page.getByText(why)).toBeVisible()
      await expect(input).toHaveText(typed)
      await clear()
    }
    // Nothing of all that went to the agent.
    await expect(page.locator('[data-message-role="user"]')).toHaveCount(0)
  } finally {
    await board.shutdown().catch(() => undefined)
  }
})
