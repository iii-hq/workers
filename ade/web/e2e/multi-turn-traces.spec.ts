import type { Page } from '@playwright/test'
import { expect, expectPassingResult, openSession, test } from './harness-stack'

const SECOND_MESSAGE = 'Return the second trace phrase.'

test.use({ scenario: 'multi-turn-traces' })

test('shows two traces and exposes function arguments in trace events', async ({
  page,
  stack,
}) => {
  const firstCompleted = stack.waitForTurnCompleted()
  await stack.send()
  expect(await firstCompleted).toMatchObject({ status: 'completed' })

  await openSession(page, stack)
  await expect(
    page.locator('[data-message-role="assistant"]', {
      hasText: 'recorded once',
    }),
  ).toHaveCount(1)

  // A fresh workspace is the chat alone. Open before the second turn, so that
  // the page sees that one arrive.
  await stack.invoke('ade::workspace::open', { screen: 'traces' })
  await expect(page.getByRole('region', { name: 'traces' })).toBeVisible()

  const composer = page.getByLabel('message composer')
  const secondCompleted = stack.waitForTurnCompleted()
  await composer.pressSequentially(SECOND_MESSAGE)
  await expect(composer).toHaveText(SECOND_MESSAGE)
  await page.getByRole('button', { name: 'send message' }).click()
  expect(await secondCompleted).toMatchObject({ status: 'completed' })
  await expect(
    page.locator('[data-message-role="user"]', { hasText: SECOND_MESSAGE }),
  ).toHaveCount(1)
  await expect(
    page.locator('[data-message-role="assistant"]', {
      hasText: 'second trace complete',
    }),
  ).toHaveCount(1)

  const traces = page.getByRole('region', { name: 'traces' })
  // The list follows the active chat (MOT-4479): scoped to this session,
  // flat (grouping is suspended while scoped), with a dismissable chip.
  // Assert the scoped arrival, then clear the scope to exercise the
  // classic grouped flow below.
  const clearScope = traces.getByRole('button', { name: 'show all sessions' })
  await expect(clearScope).toBeVisible()
  await expect(traces.locator('[data-trace-row-id]')).toHaveCount(2)
  await clearScope.click()

  await traces.getByRole('button', { name: 'group traces by' }).click()
  await page
    .getByRole('listbox', { name: 'group traces by' })
    // The preset reads "Session", its attribute key beside it.
    .getByRole('option', { name: /^Session\b/ })
    .click()

  const group = traces.locator(
    `[data-trace-group-value="${stack.ready.session.id}"]`,
  )
  await expect(group).toHaveAttribute('data-trace-group-count', '2')
  await expect(group).toHaveAttribute('data-trace-group-errors', '0')
  const groupHeader = group.locator(':scope > button')
  // Following the second turn automatically expands its session group.
  // A conditional click can race that effect and collapse the group again.
  await expect(groupHeader).toHaveAttribute('aria-expanded', 'true')

  const traceRows = group.locator('[data-trace-row-id]')
  await expect(traceRows).toHaveCount(2)
  await expect(traceRows).toContainText([
    'Return the second trace phrase',
    'Call the recorder once',
  ])
  const traceIds = await traceRows.evaluateAll((rows) =>
    rows.map((row) => row.getAttribute('data-trace-row-id')),
  )
  expect(new Set(traceIds).size).toBe(2)
  for (const row of await traceRows.all()) {
    await expect(row.locator(':scope > button')).toHaveAttribute(
      'data-trace-status',
      'ok',
    )
  }

  const functionTrace = traceRows
    .filter({ hasText: stack.ready.message })
    .locator(':scope > button')
  await expect(functionTrace).toHaveCount(1)
  if ((await functionTrace.getAttribute('aria-expanded')) !== 'true') {
    await functionTrace.click()
  }
  await expect(functionTrace).toHaveAttribute('aria-expanded', 'true')
  await expect(
    traces.getByRole('button', { name: 'close trace detail' }),
  ).toBeVisible()
  await expect(traces.getByText(/\d+ spans/).first()).toBeVisible()
  // The trace header reads "Workers 9" (label, then the count).
  await expect(
    traces.getByText(/\d+ workers?|workers?\s*\d+/i).first(),
  ).toBeVisible()

  const functionId = stack.ready.functions.record
  expect(functionId).toBeTruthy()
  const spanSelector = `[data-trace-span-name="execute ${functionId}"]`
  const functionSpan = traces.locator(spanSelector)
  // The timeline keeps only the bars near its viewport in the DOM (a
  // 5000-span trace stays cheap), so pan to the span the way a reader would.
  await expect(traces.locator('[data-trace-span-id]').first()).toBeVisible()
  await revealTimelineSpan(page, spanSelector)
  await expect(functionSpan).toBeVisible()
  await functionSpan.click()

  const spanPanel = traces.locator('[data-span-panel]')
  await expect(spanPanel).toHaveAttribute(
    'data-span-name',
    `execute ${functionId}`,
  )
  await spanPanel.getByRole('tab', { name: /^events(?:\s*\d+)?$/i }).click()

  const inputEvent = spanPanel.locator(
    '[data-span-event-name="iii.invocation.input"]',
  )
  await expect(inputEvent).toBeVisible()
  const payload = inputEvent.locator(
    '[data-span-event-attribute="iii.payload.json"] pre',
  )
  await expect(payload).toContainText('"value": "expected"')
  const capturedPayload = JSON.parse(
    (await payload.textContent()) ?? 'null',
  ) as Record<string, unknown>
  const functionArguments = Object.fromEntries(
    Object.entries(capturedPayload).filter(([key]) => !key.startsWith('_')),
  )
  expect(functionArguments).toEqual({ value: 'expected' })
  await expect(
    inputEvent.locator('[data-span-event-attribute="iii.payload.truncated"]'),
  ).toContainText('false')

  const result = await stack.finish()
  expectPassingResult(result)
})

/** Pan the trace timeline (down, then across) until `selector` renders. */
async function revealTimelineSpan(page: Page, selector: string) {
  for (let step = 0; step < 60; step++) {
    const found = await page.evaluate((sel) => {
      if (document.querySelector(sel)) return true
      let scroller = document.querySelector('[data-trace-span-id]')
        ?.parentElement as HTMLElement | null
      while (
        scroller &&
        !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)
      )
        scroller = scroller.parentElement
      if (!scroller) return true
      const atBottom =
        scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1
      if (!atBottom) scroller.scrollTop += scroller.clientHeight * 0.6
      else {
        scroller.scrollTop = 0
        scroller.scrollLeft += scroller.clientWidth * 0.6
      }
      return false
    }, selector)
    if (found) return
    await page.waitForTimeout(60)
  }
}
