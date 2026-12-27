import type { ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  listOf,
  openPullRequests,
  pullRequest,
  rowOf,
  serve,
} from './items-service'

test.use({ scenario: 'streamed-text' })

test('a filter takes its choices from the service, and the list with it', async ({
  page,
  stack,
}) => {
  const items = [pullRequest('1'), pullRequest('2')]
  const service = await serve(stack, {
    'items::list': (request: ListRequest) =>
      listOf(
        request.filters?.labels?.includes('storm') ? [items[1]] : items,
        request,
      ),
    'items::choices': () => ({
      choices: [{ id: 'storm', name: 'storm' }],
      problems: [],
    }),
  })
  try {
    await openPullRequests(page, stack)
    await expect(rowOf(page, items[0])).toBeVisible()
    await expect(rowOf(page, items[1])).toBeVisible()

    await page.getByRole('button', { name: 'Filters' }).click()
    await page.getByRole('menuitem', { name: 'Labels' }).click()
    await page.getByRole('menuitemcheckbox', { name: 'storm' }).click()
    await expect(rowOf(page, items[0])).toHaveCount(0)
    await expect(rowOf(page, items[1])).toBeVisible()
    expect(service.asked('items::choices')[0]).toMatchObject({
      field: 'label',
    })
    expect(service.asked('items::list').at(-1)).toMatchObject({
      kind: 'pull_request',
      filters: { labels: ['storm'] },
    })
  } finally {
    await service.stop()
  }
})
