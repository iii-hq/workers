import { registerWorker } from 'iii-browser-sdk'
import { expect, openSession, test } from './harness-stack'

/*
 * Limits in a chat's side panel, against the isolated stack: the engine, the
 * harness, which says what account the chat runs on, and the console are real.
 * Only tmux is fake (the stack runs no tmux worker): it offers two Claude Code
 * accounts with a reading each, Work (`default`) and Personal, the global one.
 * The chat is UI-008's, whose model is `claude-code`'s; its one turn fails on
 * Personal's limit, which is no matter here. What the panel does with odd
 * answers is in ChatContextPanel.usage.test.tsx.
 */
test.use({ scenario: 'console-account-usage-limit' })

const HOUR = 3_600_000
/** What each account has left of its week, as the panel says it. */
const WORK = 'This week · 36% left'
const PERSONAL = 'This week · 78% left'

function accounts() {
  const now = Date.now()
  const account = (id: string, name: string, color: string, week: number) => ({
    id,
    name,
    color,
    is_default: id === 'default',
    plan: 'max',
    signed_in: true,
    token_expired: false,
    dir_display: `~/${id}`,
    panes: 0,
    usage: {
      five_hour: { used_percent: 10, resets_at_ms: now + HOUR },
      week: { used_percent: week, resets_at_ms: now + 50 * HOUR },
      as_of_ms: now,
    },
  })
  return {
    available: true,
    managed: true,
    global: 'personal',
    switch_delay_s: 0,
    accounts: [
      account('default', 'Work', 'blue', 64),
      account('personal', 'Personal', 'violet', 22),
    ],
    rules: {
      mode: 'suggest',
      at: 'week_90',
      five_hour: true,
      back_after_reset: false,
      order: [],
    },
    suggestion: null,
    pending_global: null,
    logins: [],
  }
}

function fakeTmux(engineUrl: string) {
  const sdk = registerWorker(engineUrl)
  const refs = [
    sdk.registerFunction('tmux::accounts::list', async () => accounts()),
    sdk.registerFunction('tmux::accounts::credential', async () => ({
      error: 'fake',
    })),
    sdk.registerFunction('tmux::usage::read', async () => ({
      generated_at_ms: Date.now(),
      claude: accounts(),
    })),
  ]
  return async () => {
    for (const ref of refs) ref.unregister()
    await sdk.shutdown().catch(() => undefined)
  }
}

test("the panel shows the limits of the chat's account, and follows its pin", async ({
  page,
  stack,
}) => {
  const dispose = fakeTmux(stack.ready.engine_url)
  const session_id = stack.ready.session.id
  /** The account the harness says the chat runs on. */
  const runsOn = async () => {
    const { chat } = (await stack.invoke('harness::accounts::list', {
      session_id,
    })) as { chat: { family: string; account_id: string } | null }
    return chat && `${chat.family} ${chat.account_id}`
  }
  const pin = (account: string) =>
    stack.invoke('harness::accounts::pin', {
      harness: 'claude-code',
      target: { conversation: session_id },
      account,
    })
  try {
    // The turn resolves its account with the fakes: they have to be there.
    await expect
      .poll(() =>
        stack.invoke('tmux::accounts::list', {}).then(
          () => 'there',
          () => 'not yet',
        ),
      )
      .toBe('there')
    const ended = stack.waitForTurnCompleted()
    await stack.send()
    expect(await ended).toMatchObject({ status: 'failed' })
    await expect.poll(runsOn).toBe('claude-code personal')

    // Limits are off until somebody ticks them.
    await page.addInitScript(() =>
      localStorage.setItem('iii-context-shown', '["limits"]'),
    )
    await openSession(page, stack)
    // The panel is a drawer here, whatever else the workspace shows.
    await page.setViewportSize({ width: 390, height: 844 })
    await page.locator('[data-context-pane-button]').click()
    const limits = page.locator('section[aria-label="Limits"]')
    await expect(limits).toContainText(PERSONAL)
    await expect(limits).not.toContainText(WORK)

    await pin('default')
    expect(await runsOn()).toBe('claude-code default')
    // No reload and no click: the harness says that a pin changed.
    await expect(limits).toContainText(WORK)
    await expect(limits).not.toContainText(PERSONAL)

    await pin('personal')
    await expect(limits).toContainText(PERSONAL)
    await expect(limits).not.toContainText(WORK)
  } finally {
    await dispose()
  }
})
