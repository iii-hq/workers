import type { ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  HEAD,
  listOf,
  openPullRequests,
  pullRequest,
  readingOf,
  rowOf,
  serve,
} from './items-service'

test.use({
  scenario: 'streamed-text',
  viewport: { width: 1920, height: 1080 },
})

const COMMIT = 'c'.repeat(40)
const added = (word: string) =>
  `@@ -0,0 +1,300 @@\n${Array.from({ length: 300 }, (_, line) => `+${word} ${line + 1};`).join('\n')}`

test('the code of all commits and of one each come back at their own line', async ({
  page,
  stack,
}) => {
  const item = pullRequest('1')
  const other = pullRequest('2')
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([item, other], request),
    'items::read': ({ id }: { id: string }) =>
      readingOf(id === other.id ? other : item, {
        talk: [
          {
            id: 'c1',
            at: '2026-12-02T09:00:00Z',
            kind: 'commit',
            name: 'Read the tide',
            sha: COMMIT,
          },
        ],
      }),
    'items::files': ({ commit }: { commit?: string }) => ({
      head_sha: HEAD,
      files: [
        {
          path: 'tide.ts',
          status: 'added',
          additions: 300,
          deletions: 0,
          patch: added(commit ? 'one' : 'all'),
        },
      ],
      total: 1,
      threads: [],
      problems: [],
      read_at: new Date().toISOString(),
      refresh_after_ms: 60 * 60_000,
    }),
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item).click()
    const pane = page.locator('[data-item-pane]')
    await pane.getByRole('tab', { name: /^Code/ }).click()
    const code = pane.getByRole('tabpanel').locator('[data-item-scroll]')
    const line = (text: string) => code.getByText(`${text};`, { exact: true })
    const choose = async (from: RegExp, to: RegExp) => {
      await pane.getByRole('button', { name: from }).click()
      await page.getByRole('menuitemradio', { name: to }).click()
    }
    const scrollTo = async (text: string) => {
      await code.hover()
      await expect(async () => {
        await page.mouse.wheel(0, 400)
        await expect(line(text)).toBeInViewport({ timeout: 200 })
      }).toPass()
    }
    await expect(line('all 1')).toBeInViewport()
    await scrollTo('all 150')
    await choose(/All commits/, /Read the tide/)
    await expect(line('one 1')).toBeInViewport()
    await scrollTo('one 80')
    await choose(/Read the tide/, /All commits/)
    await expect(line('all 150')).toBeInViewport()
    await expect(line('all 1')).not.toBeInViewport()
    await choose(/All commits/, /Read the tide/)
    await expect(line('one 80')).toBeInViewport()

    // Also when another one was looked at meanwhile, from another tab.
    await choose(/Read the tide/, /All commits/)
    await expect(line('all 150')).toBeInViewport()
    await pane.getByRole('tab', { name: 'Summary' }).click()
    await rowOf(page, other).click()
    await expect(pane).toContainText('What #2 is for.')
    await rowOf(page, item).click()
    await pane.getByRole('tab', { name: /^Code/ }).click()
    await expect(line('all 150')).toBeInViewport()
  } finally {
    await service.stop()
  }
})
