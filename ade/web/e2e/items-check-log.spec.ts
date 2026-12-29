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

test('a failed check’s log opens at its end, and the check runs again', async ({
  page,
  stack,
}) => {
  const item = pullRequest('1')
  let state = 'failed'
  const input = { number: 1, job_id: 71 }
  const lines = [
    ...Array.from({ length: 200 }, (_, line) => `tide ${line} is right`),
    'Expected 3 events, got <img src=x>',
  ]
  const service = await serve(stack, {
    'items::list': (request: ListRequest) => listOf([item], request),
    'items::read': () =>
      readingOf(item, {
        checks: [
          {
            id: '71',
            name: 'tests',
            group: 'CI',
            state,
            url: 'https://harbor.example/runs/71',
            can:
              state === 'failed'
                ? [
                    {
                      action: 'log',
                      function_id: 'harbor::log',
                      input,
                      asks: false,
                    },
                    {
                      action: 'rerun_check',
                      function_id: 'harbor::rerun',
                      input,
                      asks: true,
                    },
                  ]
                : null,
          },
        ],
      }),
    log: () => ({
      steps: [
        {
          job: 'tests',
          step: 'Run the tests',
          errors: [lines.at(-1)],
          lines,
          left_out: 1000,
        },
      ],
    }),
    rerun: () => {
      state = 'running'
      return {}
    },
  })
  try {
    await openPullRequests(page, stack)
    await rowOf(page, item).click()
    const pane = page.locator('[data-item-pane]')
    await pane
      .getByRole('button', { name: 'Log of CI / tests' })
      .first()
      .click()
    const log = page.getByRole('dialog', { name: 'CI / tests' })
    await expect(log.getByText('Expected 3 events')).toBeInViewport()
    await expect(log.getByText('tide 0 is right')).not.toBeInViewport()
    await expect(log.locator('img')).toHaveCount(0)
    expect(service.asked('log')).toEqual([input])

    await log.getByRole('button', { name: 'Run CI / tests again' }).click()
    expect(service.asked('rerun')).toEqual([])
    await page
      .getByRole('dialog')
      .getByRole('button', { name: 'Run this check again' })
      .click()
    await expect(pane).toContainText('The check runs again.')
    expect(service.asked('rerun')).toEqual([input])
    await expect(
      pane.getByRole('button', { name: /^Checks: 1 running/ }),
    ).toBeVisible()
    await expect(
      pane.getByRole('button', { name: 'Log of CI / tests' }),
    ).toHaveCount(0)
  } finally {
    await service.stop()
  }
})
