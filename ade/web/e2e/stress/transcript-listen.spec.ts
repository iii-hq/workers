import { expect, test } from '@playwright/test'

/** What a screen reader finds in a long chat that is drawn only in part. */

test('who speaks is a heading, from the first message to the last', async ({
  page,
}) => {
  await page.goto('/transcript-stress.html?turns=200')
  await expect(page.locator('[data-transcript-opening]')).toHaveCount(0)
  const list = page.locator('[data-message-list]')
  const rows = list.locator('.chat-message-stack > [data-message-row]')
  await expect(rows.first()).toHaveAttribute('data-message-row', 'user-0')
  await expect(rows.last()).toHaveAttribute('data-message-row', 'reply-199')
  // One for each message that is drawn, in their order.
  const speakers = await list
    .locator('article[data-message-role]')
    .evaluateAll((articles) =>
      articles.map((article) => [
        (article as HTMLElement).dataset.messageRole,
        Array.from(article.querySelectorAll('h3'), (one) => one.textContent),
      ]),
    )
  expect(speakers.length).toBeGreaterThan(5)
  for (const [role, names] of speakers) {
    expect(names).toEqual([role === 'user' ? 'You' : 'Agent'])
  }
  // A heading that isn't seen takes no room on the page.
  const room = await page.evaluate(() => {
    const page = document.documentElement
    return page.scrollHeight - page.clientHeight
  })
  expect(room).toBeLessThanOrEqual(0)
  // The way to the top by the first heading draws what is there.
  await list.getByRole('heading', { level: 3 }).first().scrollIntoViewIfNeeded()
  await expect(
    list.locator('[data-message-row="intro-0"]').first(),
  ).toBeInViewport()
})
