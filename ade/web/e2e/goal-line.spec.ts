import type { Page, TestInfo } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'

/*
 * The line of a chat's goal in a real console, on the scripted stack of
 * harness integration UI-007. The goal is written where the harness keeps it.
 */
test.use({ scenario: 'console-side-chat' })

const pictures = (page: Page, info: TestInfo) => (name: string) =>
  page.screenshot({ path: info.outputPath(`${name}.png`) })

/** A goal, in the copy the harness keeps of it on the chat. */
const goalSetter =
  (stack: { ready: { session: { id: string } }; invoke: Invoke }) =>
  (over: object) => {
    const session_id = stack.ready.session.id
    const goal = {
      id: 'goal_1a',
      session_id,
      objective: 'The export keeps every receipt, and all of its tests pass',
      status: 'active',
      turn: 4,
      max_turns: 25,
      started_at: Date.now() - 12 * 60_000,
      checks: 3,
      cost_usd: 0.012,
      last_check: { met: false, reason: 'Two tests still fail.', at: 1 },
    }
    return stack.invoke('session::patch-meta', {
      session_id,
      set: { goal: { ...goal, ...over } },
    })
  }
type Invoke = (
  functionId: string,
  data: Record<string, unknown>,
) => Promise<unknown>

test('a goal stands above the composer until it is met', async ({
  page,
  stack,
}, info) => {
  const picture = pictures(page, info)
  const setGoal = goalSetter(stack)
  await page.setViewportSize({ width: 1440, height: 900 })
  await openSession(page, stack)
  const line = page.locator('[data-goal]')
  await setGoal({})
  await expect(line).toContainText('turn 4 of 25')
  await line.getByRole('button', { name: /turn 4/ }).click()
  await expect(page.getByText('Last check: Two tests')).toBeVisible()
  await picture('1-goal')
  await page.keyboard.press('Escape')
  await setGoal({
    status: 'met',
    message: 'The model says the goal is met: 41 passed, 0 failed.',
    last_check: { met: true, reason: '41 passed, 0 failed.', at: 2 },
  })
  await expect(line).toContainText('The model says the goal is met')
  await picture('2-goal-met')
})

test('on a phone it stays inside the screen', async ({ page, stack }, info) => {
  const picture = pictures(page, info)
  // A phone hides the list of chats, so the chat is opened before.
  await page.setViewportSize({ width: 1440, height: 900 })
  await openSession(page, stack)
  await page.setViewportSize({ width: 390, height: 844 })
  const line = page.locator('[data-goal]')
  await goalSetter(stack)({
    status: 'paused',
    why: 'budget',
    message: 'It is used up.',
  })
  await expect(
    line.getByRole('button', { name: 'Resume the goal' }),
  ).toBeVisible()
  // The buttons, not the line: it can be narrower than what is in it.
  for (const name of ['Resume the goal', 'Clear the goal']) {
    const box = await line.getByRole('button', { name }).boundingBox()
    expect(box?.x).toBeGreaterThanOrEqual(0)
    expect((box?.x ?? 0) + (box?.width ?? 999)).toBeLessThanOrEqual(390)
  }
  await picture('3-phone')
})
