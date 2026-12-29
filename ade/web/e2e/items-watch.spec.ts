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

// Wide enough for the list beside the item: what is covered isn't observed.
test.use({
  scenario: 'streamed-text',
  viewport: { width: 1920, height: 1080 },
})

test('a worker that watches is observed only while the page is seen, and what was missed is read', async ({
  page,
  stack,
}) => {
  let title = 'Read the tide'
  const item = () => pullRequest('1', { title })
  const service = await serve(
    stack,
    {
      'items::list': (request: ListRequest) => listOf([item()], request),
      'items::read': () => readingOf(item()),
    },
    ['item', 'list'],
  )
  /** As when somebody goes to another tab of the browser and comes back. */
  const see = (state: 'hidden' | 'visible') =>
    page.evaluate((state) => {
      Object.defineProperty(document, 'visibilityState', {
        configurable: true,
        get: () => state,
      })
      window.dispatchEvent(new Event('visibilitychange'))
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }))
    }, state)
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item()).click()
    const pane = page.locator('[data-item-pane]')
    await expect(pane).toContainText('Read the tide')
    // The engine took both: the list's, and the one for what is open.
    const both = [{ kinds: ['pull_request'] }, { ids: [item().id] }]
    await expect
      .poll(() => service.observers())
      .toEqual(expect.arrayContaining(both))
    expect(service.observers()).toHaveLength(2)

    await see('hidden')
    await expect.poll(() => service.observers()).toEqual([])
    // Nobody is told of this.
    title = 'Read the tide twice'
    await see('visible')
    await expect(pane).toContainText('Read the tide twice')
    await expect
      .poll(() => service.observers())
      .toEqual(expect.arrayContaining(both))

    title = 'Read it once more'
    await service.ring(item())
    await expect(pane).toContainText('Read it once more')
  } finally {
    await service.stop()
  }
})
