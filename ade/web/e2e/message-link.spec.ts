import { expect, openSession, test } from './harness-stack'

/**
 * A link to one message: copied in the chat, opened in a page of its own,
 * where the chat goes back to the message although it opens without it.
 */
test.use({
  scenario: 'streamed-text',
  permissions: ['clipboard-read', 'clipboard-write'],
})

const CHAT = 's_message_link'
const LENGTH = 240
const OLD = 30
const RECENT = LENGTH - 4
const said = (at: number) => `Note ${at} says that the weather was calm.`

test('a copied link opens the chat at its message', async ({
  page,
  stack,
}, testInfo) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  await stack.invoke('session::ensure', {
    session_id: CHAT,
    title: 'Lighthouse notes',
  })
  const { entry_ids: entries } = (await stack.invoke('session::append-many', {
    session_id: CHAT,
    messages: Array.from({ length: LENGTH }, (_, at) => ({
      role: 'user',
      content: [{ type: 'text', text: said(at) }],
      timestamp: 1_760_000_000_000 + at * 60_000,
    })),
  })) as { entry_ids: string[] }
  const address = (at?: number) =>
    new URL(
      `/#/chat/${CHAT}${at === undefined ? '' : `?message=${entries[at]}`}`,
      stack.consoleUrl,
    ).href
  const copied = () => page.evaluate(() => navigator.clipboard.readText())
  const chat = page.locator(`[data-chat-session-id="${CHAT}"]`)
  const note = (at: number) => chat.getByText(said(at), { exact: true })

  // From the chat list, and from the message itself.
  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)
  const row = page.getByRole('button', {
    name: 'open Lighthouse notes',
    exact: true,
  })
  await row.hover()
  await page
    .getByRole('button', { name: 'more actions for Lighthouse notes' })
    .click()
  await page.getByRole('menuitem', { name: 'Copy link' }).click()
  await expect.poll(copied).toBe(address())

  await page.goto(address())
  await expect(note(RECENT)).toBeVisible()
  await note(RECENT).hover()
  const link = chat
    .locator('article', {
      has: page.getByText(said(RECENT), { exact: true }),
    })
    .getByRole('button', { name: 'copy link to message' })
  await expect(link).toBeVisible()
  // The buttons cover no words, of this message or of the next.
  const button = await link.boundingBox()
  // The gap is 24px in a narrow pane.
  expect(button?.height).toBeLessThanOrEqual(24)
  for (const at of [RECENT, RECENT + 1]) {
    const words = await note(at).boundingBox()
    if (!button || !words) throw new Error('not drawn')
    const apart =
      button.y >= words.y + words.height || button.y + button.height <= words.y
    expect(apart).toBe(true)
  }
  await page.screenshot({ path: testInfo.outputPath('copy.png') })
  await link.click()
  await expect.poll(copied).toBe(address(RECENT))

  // The same page, a message it hasn't loaded, twice.
  await expect(note(OLD)).toHaveCount(0)
  for (const again of [false, true]) {
    if (again) {
      await chat.getByRole('button', { name: 'jump to latest message' }).click()
      await expect(note(OLD)).not.toBeInViewport()
    }
    // The mark is there for 1.2 s, so it is waited for before the address changes.
    const marked = page.evaluate(
      (text) =>
        new Promise<boolean>((resolve) => {
          const watch = new MutationObserver(() => {
            const row = document.querySelector('[data-flash="true"]')
            if (!row) return
            watch.disconnect()
            resolve(row.textContent?.includes(text) === true)
          })
          watch.observe(document.body, {
            attributes: true,
            attributeFilter: ['data-flash'],
            subtree: true,
          })
        }),
      said(OLD),
    )
    await page.evaluate(
      (hash) => {
        window.location.hash = hash
      },
      new URL(address(OLD)).hash,
    )
    expect(await marked).toBe(true)
    await expect(note(OLD)).toBeInViewport()
    // And it stays in the middle, whatever is drawn or loaded around it.
    await page.waitForTimeout(1_000)
    const box = await note(OLD).boundingBox()
    expect(box?.y).toBeGreaterThan(200)
    expect(box?.y).toBeLessThan(500)
    if (!again)
      await page.screenshot({ path: testInfo.outputPath('landed.png') })
  }
  await expect(page).toHaveURL(address())

  // A message that isn't there: the chat opens at its end and says so.
  await page.evaluate(
    (hash) => {
      window.location.hash = hash
    },
    `${new URL(address()).hash}?message=e_gone`,
  )
  await expect(chat.getByText("That message isn't in this chat")).toBeVisible()
})

test('an address in a message is the chat, one click away', async ({
  page,
  stack,
}, testInfo) => {
  await stack.invoke('session::ensure', {
    session_id: CHAT,
    title: 'Lighthouse notes',
  })
  const { entry_ids: entries } = (await stack.invoke('session::append-many', {
    session_id: CHAT,
    messages: Array.from({ length: LENGTH }, (_, at) => ({
      role: 'user',
      content: [{ type: 'text', text: said(at) }],
      timestamp: 1_760_000_000_000 + at * 60_000,
    })),
  })) as { entry_ids: string[] }
  const address = new URL(`/#/chat/${CHAT}`, stack.consoleUrl).href
  await stack.invoke('session::append-many', {
    session_id: stack.ready.session.id,
    messages: [
      {
        role: 'user',
        content: [
          {
            type: 'text',
            text: `The notes are in ${address} and the storm is at ${address}?message=${entries[OLD]} there.`,
          },
        ],
        timestamp: 1_760_000_000_000,
      },
    ],
  })
  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)
  const chips = page.locator('[data-worker-mention="session"]')
  await expect(chips).toHaveText([
    'Lighthouse notes',
    'Lighthouse notesmessage',
  ])
  await page.screenshot({ path: testInfo.outputPath('chips.png') })
  await chips.nth(1).click()
  await expect(
    page
      .locator(`[data-chat-session-id="${CHAT}"]`)
      .getByText(said(OLD), { exact: true }),
  ).toBeInViewport()
})

test('and on a phone', async ({ browser, stack }, testInfo) => {
  await stack.invoke('session::ensure', { session_id: CHAT, title: 'Notes' })
  const { entry_ids: entries } = (await stack.invoke('session::append-many', {
    session_id: CHAT,
    messages: Array.from({ length: LENGTH }, (_, at) => ({
      role: 'user',
      content: [{ type: 'text', text: said(at) }],
      timestamp: 1_760_000_000_000 + at * 60_000,
    })),
  })) as { entry_ids: string[] }
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  })
  const page = await context.newPage()
  await page.goto(
    new URL(`/#/chat/${CHAT}?message=${entries[OLD]}`, stack.consoleUrl).href,
  )
  await expect(page.getByText(said(OLD), { exact: true })).toBeInViewport()
  await page.screenshot({ path: testInfo.outputPath('phone.png') })
  await context.close()
})
