import type { ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  listOf,
  mira,
  openPullRequests,
  pullRequest,
  readingOf,
  rowOf,
  serve,
} from './items-service'

test.use({ scenario: 'streamed-text' })

test('an open pull request goes by the worker’s event', async ({
  page,
  stack,
}) => {
  const item = pullRequest('1')
  let talk: object[] = []
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([item], request),
    'items::read': () => readingOf(item, { talk }),
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item).click()
    const pane = page.locator('[data-item-pane]')
    await expect(pane).toContainText('What #1 is for.')
    expect(service.asked('items::read')).toEqual([{ id: item.id }])

    talk = [
      {
        id: 'c1',
        at: '2026-12-02T12:00:00Z',
        kind: 'comment',
        who: mira,
        body: { markup: 'markdown', value: 'The tide table is old.' },
      },
    ]
    // The open one has an observer of its own, beside the list's.
    await expect
      .poll(() => service.places())
      .toEqual([{ host: item.host, scope: item.scope }])
    await service.ring(item)
    await expect(pane).toContainText('The tide table is old.')
  } finally {
    await service.stop()
  }
})
