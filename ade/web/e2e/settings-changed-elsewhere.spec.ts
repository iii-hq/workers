import type { Page } from '@playwright/test'
import { expect, type HarnessStack, test } from './harness-stack'

/*
 * Somebody saves a worker's settings after Save read them and before it
 * writes: the moment only the engine can see. The form, the State worker and
 * the engine are the real ones; the test holds the form's write back until
 * the other save is through. It has to pass on an engine that compares a
 * write with what was read, and on one that doesn't know that yet.
 */
type Value = Record<string, unknown>

test.use({ scenario: 'streamed-text' })

/** The State worker's settings, open, with `patch` saved in that moment. */
async function openWithSaveInBetween(
  page: Page,
  stack: HarnessStack,
  patch: Value,
) {
  const { configurations } = (await stack.invoke(
    'configuration::list',
    {},
  )) as {
    configurations: { id: string; metadata?: { ui_form?: string } }[]
  }
  const id = configurations.find(
    (entry) =>
      entry.metadata?.ui_form === 'state' || /(^|-)state$/.test(entry.id),
  )?.id
  if (!id) throw new Error('the State worker has no settings')
  const read = async () => {
    const entry = await stack.invoke('configuration::get', { id, raw: true })
    return (entry as { value: Value }).value
  }
  const saveElsewhere = async (change: Value) => {
    const value = { ...(await read()), ...change }
    await stack.invoke('configuration::set', { id, value })
  }
  await saveElsewhere({ max_value_bytes: 1000, save_interval_ms: 2000 })
  const start = await read()
  const compares = await stack
    .invoke('configuration::set', { id, value: start, expected: {} })
    .then(
      () => false,
      (error: { code?: string }) => {
        if (error.code === 'VALUE_CHANGED') return true
        throw error
      },
    )

  let held = 0
  await page.routeWebSocket('**/ws', (socket) => {
    const engine = socket.connectToServer()
    let sent = Promise.resolve()
    socket.onMessage((message) => {
      sent = sent.then(async () => {
        const frame = message.toString()
        const isSave =
          frame.includes('"configuration::set"') && frame.includes(`"${id}"`)
        if (isSave && held++ === 0) await saveElsewhere(patch)
        engine.send(message)
      })
    })
  })
  await page.goto(`${stack.consoleUrl}/#/configuration/workers/${id}`)
  const field = (name: string) => page.locator(`[data-field="${name}"] input`)
  await expect(field('max_value_bytes')).toHaveValue('1000')
  await field('max_value_bytes').fill('5000')
  const save = page.getByRole('button', { name: 'Save changes' })
  await save.click()
  await expect.poll(() => held).toBeGreaterThan(0)
  return { compares, read, field, save }
}

const told = (page: Page) =>
  page
    .getByRole('alert')
    .filter({ hasText: 'over a change from somewhere else' })

test('another setting saved in the same moment is kept, or back in the form', async ({
  page,
  stack,
}) => {
  const { compares, read, field, save } = await openWithSaveInBetween(
    page,
    stack,
    { save_interval_ms: 9000 },
  )
  if (!compares) {
    await expect(told(page)).toContainText('back in the form')
    await save.click()
  }
  await expect.poll(read).toMatchObject({
    max_value_bytes: 5000,
    save_interval_ms: 9000,
  })
  await expect(field('max_value_bytes')).toHaveValue('5000')
  await expect(field('save_interval_ms')).toHaveValue('9000')
})

test('the same setting saved in the same moment is asked about, or named', async ({
  page,
  stack,
}) => {
  const { compares, read, save } = await openWithSaveInBetween(page, stack, {
    max_value_bytes: 7000,
  })
  if (!compares) {
    await expect(told(page)).toContainText('max_value_bytes (7000)')
    expect(await read()).toMatchObject({ max_value_bytes: 5000 })
    return
  }
  const notice = page.getByRole('region', {
    name: 'Settings changed elsewhere',
  })
  await expect(notice).toContainText('5000')
  await expect(notice).toContainText('7000')
  await expect(save).toBeDisabled()
  expect(await read()).toMatchObject({ max_value_bytes: 7000 })
})
