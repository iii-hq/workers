import { registerWorker } from 'iii-browser-sdk'
import { expect, openSession, test } from './harness-stack'

/*
 * `/usage-limits` on the real engine and harness: a worker holds the accounts
 * of the chat's provider, the harness finds it and passes its figures on, and
 * the panel shows them. On the scripted stack of harness integration UI-007.
 */
test.use({ scenario: 'console-side-chat' })

const HOUR = 3_600_000

test('shows the figures of the accounts a chat runs on', async ({
  page,
  stack,
}) => {
  const now = Date.now()
  const usage = (used: number, age = 0) => ({
    as_of_ms: now - age,
    windows: [
      { kind: 'five_hour', used_percent: used, resets_at_ms: now + 2 * HOUR },
    ],
  })
  const account = (id: string, name: string, figures: object | null) => ({
    id,
    name,
    color: 'blue',
    builtin: id === 'work',
    state: 'ok',
    usage: figures,
    used_by: { conversations: 0, windows: 0 },
  })
  const info = {
    id: 'garden',
    name: 'Garden',
    multi: true,
    sign_in: ['device_code'],
    can: {
      add: true,
      set_default: true,
      update: true,
      remove: true,
      sign_out: false,
      rules: false,
      usage: true,
      pin: [],
    },
    runs: [stack.ready.model.provider],
  }
  // Three hours old in the list; read anew, more is used.
  let fresh: () => object = () => usage(83)
  const holder = registerWorker(stack.ready.engine_url)
  const answers: Record<string, () => object> = {
    describe: () => ({
      contract: 1,
      families: [info],
      owner: true,
      can_own: true,
    }),
    list: () => ({
      contract: 1,
      harnesses: [
        {
          ...info,
          owner: 'provider-garden',
          state: 'ready',
          default: 'work',
          revision: 1,
          sign_ins: [],
          accounts: [
            account('home', 'Home', null),
            account('work', 'Work', usage(40, 3 * HOUR)),
          ],
        },
      ],
    }),
    'usage::read': () => ({
      contract: 1,
      harnesses: [
        {
          id: 'garden',
          accounts: [
            { id: 'work', usage: fresh() },
            { id: 'home', usage: null },
          ],
        },
      ],
    }),
  }
  for (const [name, answer] of Object.entries(answers)) {
    holder.registerFunction(
      `provider::garden::accounts::${name}`,
      async () => answer(),
      { metadata: { internal: true } },
    )
  }

  try {
    await expect
      .poll(async () =>
        JSON.stringify(await stack.invoke('harness::accounts::list', {})),
      )
      .toContain('"garden"')
    // A chat that never ran has no model yet, and so no account.
    const completed = stack.waitForTurnCompleted()
    await stack.send()
    expect(await completed).toMatchObject({ status: 'completed' })
    await page.setViewportSize({ width: 1440, height: 900 })
    await openSession(page, stack)
    const input = page.getByRole('textbox', { name: 'message composer' })
    const panel = page.locator('[data-usage-limits="garden"]')
    const open = async () => {
      await input.click()
      await page.keyboard.type('/usage-limits', { delay: 40 })
      // Until the page knows the accounts, the row only says so.
      await expect(
        page.getByRole('option').filter({ hasText: 'usage-limits' }),
      ).not.toHaveAttribute('aria-disabled')
      await page.keyboard.press('Enter')
      await expect(panel).toBeVisible()
      await expect(panel).toHaveAttribute('aria-busy', 'false')
    }

    await open()
    const accounts = panel.locator('[data-usage-account]')
    await expect(accounts.first()).toContainText('This chat · Work')
    await expect(accounts.first()).toContainText('83%')
    await expect(accounts.nth(1)).toContainText(
      'Unknown: nobody has read its limits yet.',
    )
    await expect(input).toHaveText('')
    await panel.getByRole('button', { name: 'Close usage limits' }).click()
    await expect(panel).toHaveCount(0)

    // The worker can't read them now: the last figures stay, and say so.
    fresh = () => {
      throw new Error('The provider is down.')
    }
    await open()
    await expect(accounts.first()).toContainText('83%')
    await expect(accounts.first()).toContainText('Couldn’t be read just now')
    // Only the first message went to the agent.
    await expect(page.locator('[data-message-role="user"]')).toHaveCount(1)
  } finally {
    await holder.shutdown().catch(() => undefined)
  }
})
