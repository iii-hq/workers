import type { Page } from '@playwright/test'
import { expect, expectPassingResult, openSession, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

const workspaceModifier = process.platform === 'darwin' ? 'Control' : 'Alt'

const strip = (page: Page) =>
  page.getByRole('tablist', { name: 'Workspace tabs' })
const tabs = (page: Page) => strip(page).getByRole('tab')
const activeTab = (page: Page) => strip(page).locator('[aria-selected="true"]')

async function settle(page: Page): Promise<void> {
  await page.locator('body').click({ position: { x: 4, y: 4 } })
}

test('workspace tabs stay deterministic across keys, reloads, deep links and other windows', async ({
  page,
  stack,
  browser,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)
  await expect(tabs(page)).toHaveCount(1)
  const homeId = await activeTab(page).getAttribute('data-tab-id')

  // Create two workspaces from the keyboard; each becomes active. A new
  // empty workspace focuses its search field, so leave it before the next key.
  await settle(page)
  await page.keyboard.press(`${workspaceModifier}+t`)
  await expect(tabs(page)).toHaveCount(2)
  await settle(page)
  await page.keyboard.press(`${workspaceModifier}+t`)
  await expect(tabs(page)).toHaveCount(3)
  await settle(page)
  const thirdId = await activeTab(page).getAttribute('data-tab-id')
  expect(thirdId).not.toBe(homeId)

  // Step with alt-shift-arrows, jump with alt-digits.
  await page.keyboard.press(`${workspaceModifier}+Shift+ArrowLeft`)
  await expect(activeTab(page)).not.toHaveAttribute(
    'data-tab-id',
    thirdId ?? '',
  )
  await settle(page)
  await page.keyboard.press(`${workspaceModifier}+Shift+ArrowRight`)
  await expect(activeTab(page)).toHaveAttribute('data-tab-id', thirdId ?? '')
  await settle(page)
  await page.keyboard.press(`${workspaceModifier}+1`)
  await expect(activeTab(page)).toHaveAttribute('data-tab-id', homeId ?? '')

  // Shortcuts stand down while typing.
  const composer = page.getByLabel('message composer')
  await composer.click()
  await page.keyboard.press('t')
  await expect(tabs(page)).toHaveCount(3)
  await expect(composer).toHaveText('t')
  await page.keyboard.press('Backspace')
  await settle(page)

  // Middle tab closes onto its right-hand neighbour.
  await page.keyboard.press(`${workspaceModifier}+2`)
  const secondId = await activeTab(page).getAttribute('data-tab-id')
  await settle(page)
  await page.keyboard.press(`${workspaceModifier}+w`)
  await expect(tabs(page)).toHaveCount(2)
  await expect(activeTab(page)).toHaveAttribute('data-tab-id', thirdId ?? '')
  expect(secondId).not.toBe(thirdId)

  // Order, the active tab and the server copy survive a reload. The
  // serialized write has landed once a fresh browser sees the close.
  const fresh = await browser.newPage()
  try {
    await fresh.goto(stack.consoleUrl)
    await expect(tabs(fresh)).toHaveCount(2)
  } finally {
    await fresh.close()
  }
  await page.reload()
  await expect(tabs(page)).toHaveCount(2)
  await expect(activeTab(page)).toHaveAttribute('data-tab-id', thirdId ?? '')
  const orderAfterReload = await tabs(page).evaluateAll((nodes) =>
    nodes.map((node) => node.getAttribute('data-tab-id')),
  )
  expect(orderAfterReload[0]).toBe(homeId)

  // The go-to key and a deep link open the screen once and never a second
  // tab for it (Go to workers: ⌃⌘W on a Mac, Alt+Shift+W elsewhere).
  await settle(page)
  await page.keyboard.press(
    process.platform === 'darwin' ? 'Control+Meta+w' : 'Alt+Shift+w',
  )
  await expect(tabs(page).filter({ hasText: 'workers' })).toHaveCount(1)
  await page.goto(`${stack.consoleUrl}#/`)
  await page.goto(`${stack.consoleUrl}#/workers`)
  await expect(tabs(page).filter({ hasText: 'workers' })).toHaveCount(1)
  await expect(tabs(page)).toHaveCount(2)

  // Another window starts as a copy and is on its own from then on: what is
  // opened or closed there never shows up here, and the other way round.
  const other = await browser.newPage()
  try {
    await other.goto(stack.consoleUrl)
    await expect(tabs(other)).toHaveCount(2)
    const mineBefore = await activeTab(page).getAttribute('data-tab-id')
    await settle(other)
    await other.keyboard.press(`${workspaceModifier}+t`)
    await expect(tabs(other)).toHaveCount(3)
    // Well past the time a ring takes to arrive.
    await page.waitForTimeout(2_000)
    await expect(tabs(page)).toHaveCount(2)
    await expect(activeTab(page)).toHaveAttribute(
      'data-tab-id',
      mineBefore ?? '',
    )

    // An agent's open lands in the window used last, and only there.
    await stack.invoke('ade::workspace::open', {
      screen: 'ext:nowhere-else',
      placement: 'new-tab',
    })
    await expect(tabs(other)).toHaveCount(4)
    await page.waitForTimeout(1_000)
    await expect(tabs(page)).toHaveCount(2)
  } finally {
    await other.close()
  }

  // On a phone the bottom sheet switches workspaces.
  await page.setViewportSize({ width: 375, height: 812 })
  await page.getByRole('button', { name: 'open workspace menu' }).click()
  const list = page.getByRole('list', { name: 'Workspaces' })
  await expect(list.getByRole('listitem')).toHaveCount(2)
  await list.getByRole('listitem').nth(0).getByRole('button').first().click()
  await expect(page.getByRole('list', { name: 'Workspaces' })).toHaveCount(0)
  await page.setViewportSize({ width: 1280, height: 800 })
  await expect(activeTab(page)).toHaveAttribute('data-tab-id', homeId ?? '')

  expectPassingResult(await stack.finish())
})

test('an engine-side open or close reaches the console without waiting for the poll', async ({
  page,
  stack,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)
  // The home tab starts as chat + traces, and an `open` of a mounted screen
  // writes nothing, so the check starts from a close. The ring binding went
  // up when the console mounted, long before the session opened.
  const traces = page.locator('section[aria-label="traces"]')
  await expect(traces).toBeVisible()
  await stack.invoke('ade::workspace::close', { screen: 'traces' })
  await expect(traces).toHaveCount(0)

  // Nothing polls the layout: without the ring, each check fails every run.
  await stack.invoke('ade::workspace::open', { screen: 'traces' })
  await expect(traces).toBeVisible({ timeout: 2_000 })
  await stack.invoke('ade::workspace::close', { screen: 'traces' })
  await expect(traces).toHaveCount(0, { timeout: 2_000 })

  expectPassingResult(await stack.finish())
})

test('a window on screen follows an engine-side open once the one used last is closed', async ({
  page,
  context,
  stack,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  await openSession(page, stack)
  const other = await context.newPage()
  await other.goto(stack.consoleUrl)
  await expect(tabs(other)).toHaveCount(1)
  await settle(other)
  // The one used last: an open lands there and nowhere else.
  await stack.invoke('ade::workspace::open', {
    screen: 'ext:first',
    placement: 'new-tab',
  })
  await expect(tabs(other)).toHaveCount(2)
  await expect(tabs(page)).toHaveCount(1)

  // Nobody clicks. The one left takes the closed one's place by itself.
  const usedLast = async () => {
    const { value } = (await stack.invoke('ade::workspace::get', {})) as {
      value: { windowId?: string } | null
    }
    return value?.windowId
  }
  const closed = await usedLast()
  expect(closed).toBeTruthy()
  await other.close({ runBeforeUnload: true })
  await expect.poll(usedLast).not.toBe(closed)
  await stack.invoke('ade::workspace::open', {
    screen: 'ext:second',
    placement: 'new-tab',
  })
  await expect(tabs(page)).toHaveCount(2)
  await expect(tabs(page).nth(1)).toHaveAttribute('aria-selected', 'true')

  expectPassingResult(await stack.finish())
})
