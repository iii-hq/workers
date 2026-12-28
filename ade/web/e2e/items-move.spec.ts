import type { Item, ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  listOf,
  openPullRequests,
  pullRequest,
  readingOf,
  rowOf,
  serve,
} from './items-service'

// Wide enough for the list beside the item.
test.use({
  scenario: 'streamed-text',
  viewport: { width: 1920, height: 1080 },
})

const said = (text: string) => ({
  markup: 'adf',
  value: JSON.stringify({
    type: 'doc',
    version: 1,
    content: [
      {
        type: 'bulletList',
        content: [
          {
            type: 'listItem',
            content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
          },
        ],
      },
    ],
  }),
})

test('an item that is moved goes on under its new name, with what is being typed', async ({
  page,
  stack,
}) => {
  const before = pullRequest('1', { ref: '10' })
  const after = pullRequest('7', {
    ref: '10',
    title: before.title,
    updated_at: '2026-12-02T11:00:00Z',
  })
  let now: Item = before
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([now], request),
    'items::read': () =>
      readingOf(now, {
        body: said('Count # and *twice*'),
        can: [
          {
            action: 'comment',
            function_id: 'harbor::comment',
            input: { number: 1 },
            asks: false,
            needs: [{ field: 'body', name: 'Comment', required: true }],
          },
        ],
      }),
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, before).click()
    const pane = page.locator('[data-item-pane]')
    await expect(pane.locator('li')).toHaveText('Count # and *twice*')
    await pane.getByRole('button', { name: 'Comment or review' }).click()
    const box = page.getByRole('dialog').getByRole('textbox')
    await box.fill('Half a tho')

    now = after
    await service.ring(before)
    await expect(rowOf(page, after)).toHaveAttribute('aria-current', 'true')
    await expect(rowOf(page, before)).toHaveCount(0)
    await expect(pane).toContainText('#7')
    await expect(box).toHaveValue('Half a tho')
    await expect(box).toBeFocused()
  } finally {
    await service.stop()
  }
})
