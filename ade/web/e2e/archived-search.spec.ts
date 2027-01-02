import { expect, openSession, test } from './harness-stack'

/**
 * A chat in the archive stays out of the palette's results, which say how many
 * match there. They show on request and open without leaving the archive.
 */
test.use({ scenario: 'streamed-text' })

const CHATS = [
  { id: 's_harbour', title: 'Harbour plan', text: 'The lighthouse is red.' },
  { id: 's_storm', title: 'Storm notes', text: 'The lighthouse was dark.' },
]

test('the palette finds a chat in the archive', async ({
  page,
  stack,
}, testInfo) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  for (const { id, title, text } of CHATS) {
    await stack.invoke('session::ensure', { session_id: id, title })
    await stack.invoke('session::append', {
      session_id: id,
      message: {
        role: 'user',
        content: [{ type: 'text', text }],
        timestamp: 1_760_000_000_000,
      },
    })
  }
  await stack.invoke('session::archive', { session_id: 's_storm' })

  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)
  await page.keyboard.press('ControlOrMeta+k')
  const palette = page.getByRole('dialog')
  await palette.getByRole('textbox').fill('lighthouse')
  const rows = palette.getByRole('button').filter({ hasText: 'lighthouse' })
  const archive = palette.getByRole('button', {
    name: '1 more in archived chats',
  })
  await expect(archive).toBeVisible()
  await expect(rows).toHaveCount(1)
  await expect(rows.nth(0)).toContainText('Harbour plan')
  await expect(rows.nth(0)).not.toContainText('Archived')
  await page.screenshot({ path: testInfo.outputPath('left-out.png') })

  await archive.click()
  await expect(archive).toBeHidden()
  await expect(rows).toHaveCount(2)
  await expect(rows.nth(1)).toContainText('Storm notes')
  await expect(rows.nth(1)).toContainText('Archived')
  await page.screenshot({ path: testInfo.outputPath('found.png') })

  await rows.nth(1).click()
  const chat = page.locator('[data-chat-session-id="s_storm"]')
  await expect(chat.getByText('The lighthouse was dark.')).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath('opened.png') })
  const { meta } = (await stack.invoke('session::get', {
    session_id: 's_storm',
  })) as { meta: { metadata?: Record<string, unknown> } }
  expect(typeof meta.metadata?.archived_at).toBe('number')
})
