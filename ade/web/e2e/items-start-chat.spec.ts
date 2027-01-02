import type { ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  listOf,
  openPullRequests,
  pullRequest,
  readingOf,
  rowOf,
  serve,
} from './items-service'

test.use({ scenario: 'streamed-text' })

test('a chat begins with the address of a pull request, and nothing is sent', async ({
  page,
  stack,
}) => {
  const item = pullRequest('1')
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([item], request),
    'items::read': () => readingOf(item),
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item).click()
    const pane = page.locator('[data-item-pane]')
    await pane.getByRole('button', { name: 'Start a chat' }).click()
    await page
      .getByRole('menuitem', { name: /Start a chat about this/ })
      .click()
    const box = page.locator('textarea, [contenteditable=true]').filter({
      hasText: item.url,
    })
    await expect(box).toBeFocused()
    // The pull request stays open beside it.
    await expect(pane).toContainText('What #1 is for.')
  } finally {
    await service.stop()
  }
})
