import { spawn } from 'node:child_process'
import type { Page } from '@playwright/test'
import {
  expect,
  expectPassingResult,
  type HarnessStack,
  openSession,
  test,
} from './harness-stack'

const OBSERVE = 'harness::observe'
const UNOBSERVE = 'harness::unobserve'
const STATE_SET = 'state::set'

test.use({ scenario: 'console-schedule-calls' })

/** The calls a chat holds for the person, in the order they came. */
async function heldCalls(
  stack: HarnessStack,
  session = stack.ready.session.id,
): Promise<string[]> {
  const { pending } = (await stack.invoke('approval::list-pending', {
    session_id: session,
  })) as { pending: { function_call_id: string }[] }
  return pending.map((call) => call.function_call_id)
}

/** A chat's schedules, by label. */
async function schedules(
  stack: HarnessStack,
  session = stack.ready.session.id,
): Promise<string[]> {
  const { observers } = (await stack.invoke('harness::observers::list', {
    session_id: session,
  })) as { observers: { label: string }[] }
  return observers.map((observer) => observer.label)
}

/** The calls of a chat that ended on the person's no. */
async function deniedByPerson(
  stack: HarnessStack,
  session: string,
): Promise<(string | undefined)[]> {
  const { messages } = (await stack.invoke('session::messages', {
    session_id: session,
  })) as {
    messages: {
      message: { function_call_id?: string; details?: { denied_by?: string } }
    }[]
  }
  return messages
    .filter(({ message }) => message.details?.denied_by === 'user')
    .map(({ message }) => message.function_call_id)
}

/** Answer a held call the way the person does, on its card in the chat. */
async function answer(
  page: Page,
  functionId: string,
  action: 'approve' | 'deny',
): Promise<void> {
  await page
    .locator(`[data-chat-session-id] [data-function-id="${functionId}"]`)
    .locator(`[data-message-action="${action}"]`)
    .first()
    .click()
}

test('the Cron page releases the calls its button asked for, and no other', async ({
  page,
  stack,
}) => {
  // The approval gate, with its defaults, beside the stack.
  const bin = process.env.APPROVAL_GATE_BIN
  if (!bin) throw new Error('APPROVAL_GATE_BIN is required for Console E2E')
  const gate = spawn(bin, ['--url', stack.ready.engine_url], {
    cwd: stack.ready.run_root,
    stdio: 'ignore',
  })
  try {
    await expect
      .poll(async () =>
        JSON.stringify(await stack.invoke('harness::hooks::list', {})),
      )
      .toContain('"target":"approval::gate"')
    await page.setViewportSize({ width: 1600, height: 900 })
    await openSession(page, stack)

    // Nobody pressed the page's button: the call waits for the person.
    const first = stack.waitForTurnCompleted()
    await stack.send()
    await expect.poll(() => heldCalls(stack)).toEqual(['call-first'])
    await answer(page, OBSERVE, 'approve')
    expect(await first).toMatchObject({ status: 'completed' })
    expect(await schedules(stack)).toEqual(['Daily report'])

    // Replace. The cron worker refuses the first two new schedules: the page
    // released them, and leaves the old one's end, asked for between them, to the
    // person. The gate drops a released call from the list only after the call ran.
    await page.keyboard.press('ControlOrMeta+k')
    const palette = page.getByRole('dialog', { name: 'Command palette' })
    await palette.getByRole('textbox').fill('>Open schedules')
    await palette.getByRole('button', { name: /^Open schedules/ }).click()
    await page.getByRole('button', { name: /^Daily report/ }).click()
    await page.getByRole('button', { name: 'Replace', exact: true }).click()
    const replaced = stack.waitForTurnCompleted()
    const request = page.getByLabel('Describe a routine to schedule')
    await request.fill('Make it weekly')
    await request.press('Enter')
    await expect.poll(() => heldCalls(stack)).toEqual(['call-early-retire'])
    expect(await schedules(stack)).toEqual(['Daily report'])
    await answer(page, UNOBSERVE, 'deny')

    // The next step asks for the old one's end first and the new schedule last:
    // the page releases both, and `verify` checks that the new schedule ran first.
    await expect.poll(() => schedules(stack)).toEqual(['Weekly report'])

    // The other calls of that step came before the new schedule and still wait.
    // Sorted: two calls held in the same millisecond have no order of their own.
    await expect
      .poll(async () => (await heldCalls(stack)).sort())
      .toEqual(['call-conditioned', 'call-other-function', 'call-other-target'])
    await answer(page, STATE_SET, 'deny')
    await answer(page, OBSERVE, 'deny')
    await expect.poll(() => heldCalls(stack)).toHaveLength(1)
    await answer(page, OBSERVE, 'deny')
    expect(await replaced).toMatchObject({ status: 'completed' })

    // A new schedule, in a chat of its own.
    await request.fill('A monthly report')
    await request.press('Enter')
    await expect(page.getByText(/^Scheduled Monthly report/)).toBeVisible()
    const chat = page.locator('[data-chat-session-id]')
    await expect(chat).toContainText('monthly report scheduled')
    const made = (await chat.getAttribute('data-chat-session-id')) ?? ''
    expect(made).not.toBe(stack.ready.session.id)

    // That turn is over: the same call, in a turn of the person's, waits.
    await chat.getByLabel('message composer').fill('And a second one.')
    await chat.getByRole('button', { name: 'send message' }).click()
    await expect.poll(() => heldCalls(stack, made)).toEqual(['call-later'])
    await answer(page, OBSERVE, 'deny')
    await expect(chat).toContainText('left as it was')
    expect(await schedules(stack, made)).toEqual(['Monthly report'])

    // Nobody is there to ask when a schedule calls a function, so the harness makes
    // none for a function the gate holds: the person lets this one run first.
    const id = 'approval-gate'
    const { value } = (await stack.invoke('configuration::get', {
      id,
      raw: true,
    })) as { value: { rules: unknown[] } }
    await stack.invoke('configuration::set', {
      id,
      value: { ...value, rules: [...value.rules, STATE_SET] },
    })
    await expect
      .poll(() =>
        stack.invoke('approval::evaluate', {
          session_id: made,
          function_id: STATE_SET,
        }),
      )
      .toMatchObject({ verdict: 'allow' })

    // The form: the time and the function the scripted calls are compared with.
    await page
      .getByRole('button', { name: 'New schedule', exact: true })
      .click()
    await page.getByLabel('Task', { exact: true }).fill('Yearly report')
    await page.getByLabel('Cron expression').fill('0 0 9 1 1 * 2099')
    await page.getByLabel('Task delivery').click()
    await page.getByRole('option', { name: 'Call a function' }).click()
    await page.getByLabel('Target function').click()
    await page.getByLabel('Search functions').fill(STATE_SET)
    await page.getByRole('option', { name: /^state::set / }).click()
    await page.getByRole('button', { name: 'Create schedule' }).click()
    await expect(chat).not.toHaveAttribute('data-chat-session-id', made)
    const formed = (await chat.getAttribute('data-chat-session-id')) ?? ''

    // Its own call comes last in the step: once that one ran, the page has seen
    // the one with another time and the one with another function.
    await expect.poll(() => schedules(stack, formed)).toEqual(['Yearly report'])
    const others = ['call-form-other-target', 'call-form-other-time']
    await expect
      .poll(async () => (await heldCalls(stack, formed)).sort())
      .toEqual(others)
    await answer(page, OBSERVE, 'deny')
    await expect.poll(() => heldCalls(stack, formed)).toHaveLength(1)
    await answer(page, OBSERVE, 'deny')
    await expect(chat).toContainText('yearly report scheduled')
    expect(await schedules(stack, formed)).toEqual(['Yearly report'])
    // This chat may not call the other function, so the harness makes no schedule of
    // it even when its call is released: the list alone does not tell.
    expect((await deniedByPerson(stack, formed)).sort()).toEqual(others)

    for (const session of [stack.ready.session.id, made, formed]) {
      expect(
        await stack.invoke('approval::get-settings', { session_id: session }),
      ).toMatchObject({ settings: { approved_always: [] } })
    }
    // What ran in the run's own chat is the scenario's check.
    expectPassingResult(await stack.finish())
  } finally {
    gate.kill('SIGKILL')
  }
})
