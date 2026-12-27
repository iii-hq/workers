import type { ListRequest } from '../src/pages/Items/types'
import { expect, test } from './harness-stack'
import {
  HEAD,
  listOf,
  mira,
  NEWER,
  openPullRequests,
  pullRequest,
  readingOf,
  rowOf,
  serve,
} from './items-service'

test.use({ scenario: 'streamed-text' })

test('a comment goes out once, and nothing is merged that nobody has seen', async ({
  page,
  stack,
}) => {
  let head = HEAD
  const talk: object[] = []
  const merged: string[] = []
  const item = () =>
    pullRequest('1', {
      branch: { head: 'change-1', base: 'main', head_sha: head },
    })
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([item()], request),
    'items::read': () =>
      readingOf(item(), {
        talk: [...talk],
        can: [
          {
            action: 'comment',
            function_id: 'harbor::comment',
            input: { number: 1 },
            asks: false,
            needs: [{ field: 'body', name: 'Comment', required: true }],
          },
          {
            action: 'merge',
            function_id: 'harbor::merge',
            input: { number: 1, commit_sha: head },
            asks: true,
            choices: [{ id: 'squash', name: 'Squash' }],
            needs: [
              {
                field: 'method',
                name: 'How',
                required: true,
                values: ['squash'],
              },
            ],
          },
        ],
      }),
    comment: ({ body }: { body: string }) => {
      talk.push({
        id: `c${talk.length}`,
        at: new Date().toISOString(),
        kind: 'comment',
        who: mira,
        body: { markup: 'markdown', value: body },
      })
      return {}
    },
    merge: ({ commit_sha }: { commit_sha: string }) => {
      if (commit_sha !== head)
        throw new Error('head_moved: There are new commits.')
      merged.push(commit_sha)
      return {}
    },
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item()).click()
    const pane = page.locator('[data-item-pane]')
    await expect(pane).toContainText('What #1 is for.')

    await pane.getByRole('button', { name: 'Comment or review' }).click()
    const box = page.getByRole('dialog').getByRole('textbox')
    await box.fill('It holds.')
    // Pressed twice before the page can draw anything in between.
    await box.evaluate((field) => {
      for (let press = 0; press < 2; press += 1)
        field.dispatchEvent(
          new KeyboardEvent('keydown', {
            key: 'Enter',
            ctrlKey: true,
            bubbles: true,
            cancelable: true,
          }),
        )
    })
    await expect(pane).toContainText('It holds.')

    // Somebody pushes: the page says so, and stays with what was read.
    head = NEWER
    await service.ring(item())
    await expect(pane).toContainText('New commits were pushed')
    const merge = pane.getByRole('button', { name: /^Squash/ }).first()
    await merge.click()
    // Sooner a second click doesn't count.
    await pane
      .getByRole('button', { name: new RegExp(HEAD.slice(0, 7)) })
      .click({ delay: 600 })
    await expect(pane).toContainText('New commits arrived')
    expect(service.asked('merge')).toEqual([
      { number: 1, commit_sha: HEAD, method: 'squash' },
    ])
    expect(merged).toEqual([])
    // Looked at last: a second one would have come by now.
    expect(service.asked('comment')).toEqual([{ number: 1, body: 'It holds.' }])
  } finally {
    await service.stop()
  }
})
