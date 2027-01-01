import { expect, expectPassingResult, openSession, test } from './harness-stack'

test.use({ scenario: 'exactly-once-function' })

test('renders one completed function call and its durable result', async ({
  page,
  stack,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  await openSession(page, stack)
  const functionId = stack.ready.functions.record
  expect(functionId).toBeTruthy()
  const card = page.locator('[data-message-role="function-call"]', {
    hasText: functionId,
  })
  // The answer is there, so the call is folded away with the way to it.
  await expect(
    page.locator('[data-message-role="assistant"]', {
      hasText: 'recorded once',
    }),
  ).toHaveCount(1)
  await expect(card).toHaveCount(0)
  await page.getByRole('button', { name: /^Worked for/ }).click()
  await expect(card).toHaveCount(1)
  await expect(card).toHaveAttribute('data-function-id', functionId)
  await expect(card).toHaveAttribute('data-function-status', 'done')

  const cardHeader = card.getByRole('button', { name: functionId })
  await expect(cardHeader).toHaveAttribute('aria-expanded', 'false')
  await cardHeader.click()
  await expect(cardHeader).toHaveAttribute('aria-expanded', 'true')

  const requestPane = card.locator('[data-function-pane="request"]')
  await expect(requestPane).toBeVisible()
  // The pane names itself and the argument, then shows its value.
  await expect(requestPane).toContainText('Request')
  await expect(requestPane).toContainText('value')
  await expect(requestPane.locator('code')).toHaveText('expected')

  const responsePane = card.locator('[data-function-pane="response"]')
  await expect(responsePane).toBeVisible()
  await expect(responsePane).toContainText('recorded')
  await expect(responsePane).toContainText(/details/i)
  await expect(responsePane).toContainText(/"text"\s*:\s*"recorded"/)
  await expect(responsePane).toContainText(/"is_error"\s*:\s*false/)

  await expect(
    page.locator('[data-message-role="assistant"]', {
      hasText: 'recorded once',
    }),
  ).toHaveCount(1)

  const result = await stack.finish()
  expectPassingResult(result)
})
