import { expect, test } from '@playwright/test'

for (const theme of ['light', 'dark']) {
  // Prevents the third button from restarting immediately or hiding the controls on a phone.
  test(`wait, cancel and restart now on a phone in ${theme} mode`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 360, height: 780 })
    await page.goto(`/e2e/workers-harness/index.html?theme=${theme}`)
    await page
      .locator('button')
      .filter({ has: page.locator('span', { hasText: /^agent$/ }) })
      .first()
      .click()
    await page.evaluate(() => {
      window.__WORKERS_HARNESS__.interruptions = {
        chats: [
          {
            session_id: 'one',
            title: 'Read logs',
            harness: 'Codex',
            effect: 'ends',
            waiting: 'question',
          },
          {
            session_id: 'two',
            title: 'Fix login',
            harness: 'Codex',
            effect: 'ends',
          },
        ],
        commands: 0,
        terminals: 0,
      }
    })
    const button = (name: string) =>
      page.getByRole('button', { name, exact: true })
    const line = page.getByText(
      'Restarts agent when 2 chats are done. 1 of them waits for your answer.',
    )
    for (const action of ['Cancel', 'Restart now']) {
      await button('Restart').click()
      await page
        .getByRole('alertdialog')
        .getByRole('button', { name: "When they're done" })
        .click()
      await expect(line).toBeVisible()
      await expect(button('Restart now')).toBeInViewport()
      await expect(button('Cancel')).toBeInViewport()
      // Side by side: Cancel alone under the text read like another line's button.
      const [now, cancel] = await Promise.all(
        ['Restart now', 'Cancel'].map((name) => button(name).boundingBox()),
      )
      expect(cancel?.y).toBe(now?.y)
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
      ).toBeLessThanOrEqual(360)
      await button(action).click()
      await expect(line).toHaveCount(0)
    }
    const calls = await page.evaluate(() =>
      window.__WORKERS_HARNESS__.calls
        .filter(
          ({ functionId }) =>
            functionId === 'compose::restart' ||
            /^ade::compose::when-done::(start|now|cancel)$/.test(functionId),
        )
        .map(({ functionId, payload }) => [functionId, payload]),
    )
    const start = [
      'ade::compose::when-done::start',
      { operation: 'restart', workers: ['agent'] },
    ]
    expect(calls).toEqual([
      start,
      ['ade::compose::when-done::cancel', { id: 'pending' }],
      start,
      ['ade::compose::when-done::now', { id: 'pending' }],
    ])
  })
}

// Prevents a release from moving after confirmation or a change elsewhere from leaving a stale line.
test('the project pins the shown version and follows another device', async ({
  page,
}) => {
  await page.goto(
    '/e2e/workers-harness/index.html?package=agent&updateReason=fix',
  )
  await page.evaluate(() => {
    window.__WORKERS_HARNESS__.interruptions = {
      chats: [
        {
          session_id: 'one',
          title: 'Read logs',
          harness: 'Codex',
          effect: 'ends',
        },
      ],
      commands: 0,
      terminals: 0,
    }
  })
  await page.getByRole('button', { name: 'Update', exact: true }).click()
  const dialog = page.getByRole('alertdialog')
  await expect(dialog).toContainText(
    "“When they're done” installs exactly agent 1.3.0 and stays on that until the next update.",
  )
  await dialog.getByRole('button', { name: "When they're done" }).click()
  const now = page.getByRole('button', { name: 'Update now' })
  await expect(now).toBeVisible()
  const change = await page.evaluate(
    () =>
      window.__WORKERS_HARNESS__.calls.find(
        (call) => call.functionId === 'ade::compose::when-done::start',
      )?.payload,
  )
  expect(change).toEqual({
    operation: 'set-versions',
    workers: ['agent'],
    versions: { agent: { package: 'agent', version: '1.3.0' } },
  })
  await page.evaluate(() => window.__WORKERS_HARNESS__.finishWaiting())
  await expect(now).toHaveCount(0)
})
