import net from 'node:net'
import type { Page } from '@playwright/test'
import { expect, expectPassingResult, openSession, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

/**
 * The browser's way to the ADE, which a test can cut. A break is a real one:
 * both ends are gone and nobody gets through until `restore`.
 */
async function startWire(consoleUrl: string) {
  let port = Number(new URL(consoleUrl).port)
  let broken = false
  const sockets = new Set<net.Socket>()
  const server = net.createServer((browser) => {
    if (broken) {
      browser.destroy()
      return
    }
    const ade = net.connect(port, '127.0.0.1')
    const end = () => {
      for (const socket of [browser, ade]) {
        socket.destroy()
        sockets.delete(socket)
      }
    }
    for (const socket of [browser, ade]) {
      sockets.add(socket)
      socket.on('error', end)
      socket.on('close', end)
    }
    browser.pipe(ade)
    ade.pipe(browser)
  })
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done))
  const cut = () => {
    broken = true
    for (const socket of sockets) socket.destroy()
  }
  return {
    url: `http://127.0.0.1:${(server.address() as net.AddressInfo).port}`,
    cut,
    /** Back again, at `consoleUrl` if another ADE answers there now. */
    restore(consoleUrl?: string) {
      if (consoleUrl) port = Number(new URL(consoleUrl).port)
      broken = false
    },
    close() {
      cut()
      server.close()
    },
  }
}

type Marked = Window & { sameDocument?: boolean }
const mark = (page: Page) =>
  page.evaluate(() => {
    ;(window as Marked).sameDocument = true
  })
const isSameDocument = (page: Page) =>
  page.evaluate(() => (window as Marked).sameDocument === true)

const overlay = (page: Page) => page.locator('[data-engine-overlay]')
const composer = (page: Page) =>
  page.getByRole('textbox', { name: 'message composer' })

test('a break in the connection keeps the page and brings what was missed', async ({
  page,
  stack,
}) => {
  const wire = await startWire(stack.consoleUrl)
  try {
    await openSession(page, { ...stack, consoleUrl: wire.url })
    await composer(page).click()
    await page.keyboard.type('Half a thought')
    await mark(page)

    wire.cut()
    await expect(overlay(page)).toHaveAttribute('data-engine-overlay', 'lost')
    // The chat can be read and written in, but nothing goes out.
    await composer(page).click()
    await page.keyboard.type(', and the rest')
    await page.keyboard.press('Enter')
    await expect(composer(page)).toContainText('Half a thought, and the rest')
    // Answered and ended while nobody could tell the page.
    const completed = stack.waitForTurnCompleted()
    await stack.send()
    expect(await completed).toMatchObject({ status: 'completed' })
    wire.restore()

    await expect(overlay(page)).toHaveCount(0)
    await expect(
      page.locator('[data-message-role="assistant"]', {
        hasText: 'fixture complete',
      }),
    ).toHaveCount(1)
    await expect(composer(page)).toContainText('Half a thought, and the rest')
    await expect(
      page.locator('[data-message-role="user"]', { hasText: 'Half a thought' }),
    ).toHaveCount(0)
    expect(await isSameDocument(page)).toBe(true)
  } finally {
    wire.close()
  }
  expectPassingResult(await stack.finish())
})

test('a draft follows what another device did in a break', async ({
  page,
  stack,
}) => {
  const session_id = stack.ready.session.id
  const wire = await startWire(stack.consoleUrl)
  const saved = async () => {
    const { meta } = (await stack.invoke('session::get', { session_id })) as {
      meta: { draft?: string }
    }
    return meta.draft ?? ''
  }
  /** Another device sends its draft of the chat. */
  const sendElsewhere = async (text: string) => {
    await stack.invoke('session::append', {
      session_id,
      message: {
        role: 'user',
        content: [{ type: 'text', text }],
        timestamp: Date.now(),
      },
    })
    await stack.invoke('session::set-draft', { session_id })
  }
  const awayWhile = async (act: () => Promise<unknown>) => {
    wire.cut()
    await expect(overlay(page)).toHaveAttribute('data-engine-overlay', 'lost')
    await act()
    wire.restore()
    await expect(overlay(page)).toHaveCount(0)
  }
  const write = async (text: string) => {
    await composer(page).click()
    await page.keyboard.type(text)
  }
  try {
    await openSession(page, { ...stack, consoleUrl: wire.url })
    await mark(page)

    await write('Water the beds')
    await expect.poll(saved).toBe('Water the beds')
    await awayWhile(() => sendElsewhere('Water the beds'))
    await expect(composer(page)).not.toContainText('Water')

    // Not saved yet when the connection goes: no other device can know it.
    await write('Cut the hedge')
    await awayWhile(async () => {})
    await expect(composer(page)).toContainText('Cut the hedge')
    await expect.poll(saved).toBe('Cut the hedge')
    await awayWhile(() => sendElsewhere('Cut the hedge'))
    await expect(composer(page)).not.toContainText('hedge')
    expect(await saved()).toBe('')

    await write('Plant tomatoes')
    await awayWhile(() =>
      stack.invoke('session::set-draft', { session_id, draft: 'Buy seeds' }),
    )
    for (const words of ['Buy seeds', 'Plant tomatoes'])
      await expect(composer(page)).toContainText(words)
    await expect.poll(saved).toContain('Plant tomatoes')
    expect(await saved()).toContain('Buy seeds')
    expect(await isSameDocument(page)).toBe(true)
  } finally {
    wire.close()
  }
})

test.describe('an engine started anew', () => {
  // The first stack waits while the second one starts, so it needs the longer
  // of the scenarios' limits.
  test.use({ scenario: 'console-account-usage-limit' })
  test.describe.configure({ timeout: 240_000 })

  test('an engine and an ADE started anew load the page again', async ({
    page,
    stack,
    secondStack,
  }) => {
    const wire = await startWire(stack.consoleUrl)
    try {
      await openSession(page, { ...stack, consoleUrl: wire.url })
      await mark(page)

      wire.cut()
      await expect(overlay(page)).toHaveAttribute('data-engine-overlay', 'lost')
      wire.restore(secondStack.consoleUrl)

      await expect
        .poll(() => isSameDocument(page).catch(() => true))
        .toBe(false)
      await expect(
        page.getByRole('button', {
          name: `open ${secondStack.ready.session.title}`,
          exact: true,
        }),
      ).toBeVisible()
    } finally {
      wire.close()
    }
  })
})
