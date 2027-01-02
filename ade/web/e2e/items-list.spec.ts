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

test('the list goes by the worker’s event, and outlives its restart', async ({
  page,
  stack,
}) => {
  let title = 'Read the tide'
  const item = () => pullRequest('1', { title })
  const start = () =>
    serve(stack, {
      'items::list': (request: ListRequest) => listOf([item()], request),
    })
  let service = await start()
  try {
    await openPullRequests(page, stack)
    await expect(rowOf(page, item())).toContainText('Read the tide')

    // Somebody renames it at the service.
    title = 'Read the tide twice'
    await service.ring(item())
    await expect(rowOf(page, item())).toContainText('Read the tide twice')

    // Its worker goes: whoever looks again is told, and the row stays.
    await service.stop()
    const again = page.getByRole('button', { name: 'Look again' }).first()
    await again.click()
    await expect(
      page.getByText('isn’t running at the moment').first(),
    ).toBeVisible()
    // Not before all has been read, the list too.
    await expect(again).toBeEnabled()
    await expect(rowOf(page, item())).toBeVisible()

    // It comes back with other news, and nobody presses anything. The engine
    // tells the page, or the page finds it: it looks every ten seconds.
    title = 'Read it once more'
    service = await start()
    await expect(rowOf(page, item())).toContainText('Read it once more', {
      timeout: 30_000,
    })
    await expect(page.getByText('isn’t running at the moment')).toHaveCount(0)
    title = 'Read it to the end'
    await service.ring(item())
    await expect(rowOf(page, item())).toContainText('Read it to the end')
  } finally {
    await service.stop()
  }
})
