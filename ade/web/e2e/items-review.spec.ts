import type { ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  HEAD,
  listOf,
  NEWER,
  openPullRequests,
  pullRequest,
  readingOf,
  rowOf,
  serve,
} from './items-service'

// Wide enough for the code beside the list.
test.use({
  scenario: 'streamed-text',
  viewport: { width: 1920, height: 1080 },
})

test('a comment on a line outlives a push and goes out once, with the review', async ({
  page,
  stack,
}) => {
  let head = HEAD
  const viewed = new Set<string>()
  const item = () =>
    pullRequest('1', {
      branch: { head: 'change-1', base: 'main', head_sha: head },
    })
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([item()], request),
    'items::read': () =>
      readingOf(item(), {
        can: [
          {
            action: 'review',
            function_id: 'harbor::review',
            input: { number: 1 },
            asks: false,
            needs: [
              { field: 'body', name: 'Summary', required: false },
              {
                field: 'comments',
                name: 'Comments',
                required: false,
                of: 'line_comments',
              },
            ],
          },
        ],
      }),
    'items::files': ({ head_sha }: { head_sha?: string }) => {
      if (head_sha && head_sha !== head)
        throw new Error('head_moved: There are new commits.')
      return {
        head_sha: head,
        files: [
          {
            path: 'tide.ts',
            status: 'modified',
            additions: 1,
            deletions: 0,
            patch: '@@ -1,2 +1,3 @@\n const low = 1\n+const high = 4\n run()',
            viewed: viewed.has('tide.ts'),
            can: [
              {
                action: 'view_file',
                function_id: 'harbor::view-file',
                input: { path: 'tide.ts' },
                asks: false,
                needs: [
                  {
                    field: 'viewed',
                    name: 'Viewed',
                    required: true,
                    of: 'boolean',
                  },
                ],
              },
            ],
          },
        ],
        total: 1,
        threads: [],
        problems: [],
        read_at: new Date().toISOString(),
        refresh_after_ms: 60 * 60_000,
      }
    },
    review: () => ({}),
    'view-file': (tick: { path: string; viewed: boolean }) => {
      if (tick.viewed) viewed.add(tick.path)
      else viewed.delete(tick.path)
      return {}
    },
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item()).click()
    const pane = page.locator('[data-item-pane]')
    await pane.getByRole('tab', { name: /^Code/ }).click()
    await expect(pane).toContainText('const high = 4')

    // By the keyboard: the first line that was changed, then Enter.
    await pane.getByRole('button', { name: 'Comment on a line' }).click()
    await page.keyboard.press('Enter')
    const box = pane.getByPlaceholder('Write a comment…')
    await box.fill('Say it shorter.')
    await box.press('ControlOrMeta+Enter')
    await expect(pane).toContainText('1 comment not sent')
    expect(service.asked('review')).toEqual([])

    head = NEWER
    await service.ring(item())
    await pane.getByRole('button', { name: 'Load new commits' }).click()
    await expect(pane).toContainText('Written on an earlier commit')
    // The one beside the code; the header has one too.
    const review = pane.getByRole('region', { name: 'Your review' })
    await review.getByRole('button', { name: 'Finish review' }).click()
    await expect(pane).toContainText('left out')
    // Its line still says the same, so it can go there again.
    await pane
      .getByRole('button', { name: 'Place it on the same line' })
      .first()
      .click()
    await pane.getByRole('button', { name: 'Send 1 comment' }).click()
    await expect(pane).not.toContainText('not sent')

    const tick = pane.getByRole('checkbox', { name: 'Viewed tide.ts' })
    await tick.click()
    await expect.poll(() => [...viewed]).toEqual(['tide.ts'])
    // Kept at the service: it is there for somebody who comes anew.
    await page.reload()
    await openPullRequests(page, stack)
    if (!(await pane.isVisible())) await rowOf(page, item()).click()
    await pane.getByRole('tab', { name: /^Code/ }).click()
    await expect(tick).toBeChecked()
    expect(service.asked('view-file')).toEqual([
      { path: 'tide.ts', viewed: true },
    ])

    // Looked at last: a second one would have come by now.
    expect(service.asked('review')).toEqual([
      {
        number: 1,
        comments: [
          {
            on: { path: 'tide.ts', head_sha: NEWER, new_line: 2 },
            body: 'Say it shorter.',
          },
        ],
      },
    ])
  } finally {
    await service.stop()
  }
})
