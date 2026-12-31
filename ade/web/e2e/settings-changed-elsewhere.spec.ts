import type { Page } from '@playwright/test'
import { type ISdk, registerWorker } from 'iii-browser-sdk'
import { expect, type HarnessStack, test } from './harness-stack'

/*
 * Somebody else saves settings while a form with edits in it is open: a
 * worker's own form, and the provider settings beside the model picker. The
 * hardest moment is after Save read the entry and before it writes, which
 * only the engine can see: the test holds the form's write back until the
 * other save is through. The engine, the console and the State worker are the
 * real ones. This stack answers models by script, without the router, so the
 * test registers the router's entry and its list of providers. It has to pass
 * on an engine that compares a write with what was read, and on one that
 * doesn't know that yet.
 */
type Value = Record<string, unknown>

test.use({ scenario: 'streamed-text' })

/** What an agent or a terminal does with the entry `id`. */
function entryOf(stack: HarnessStack, id: string) {
  const read = async () => {
    const entry = await stack.invoke('configuration::get', { id, raw: true })
    return (entry as { value: Value }).value
  }
  const saveElsewhere = async (change: Value) => {
    const value = { ...(await read()), ...change }
    await stack.invoke('configuration::set', { id, value })
  }
  /** Whether this engine refuses a write built on another value. */
  const compares = async () =>
    stack
      .invoke('configuration::set', {
        id,
        value: await read(),
        expected: { never: 'stored' },
      })
      .then(
        () => false,
        (error: { code?: string }) => {
          if (error.code === 'VALUE_CHANGED') return true
          throw error
        },
      )
  return { read, saveElsewhere, compares }
}

/** Holds the page's first write of `id` back until `before` is done. */
async function beforeFirstSave(
  page: Page,
  id: string,
  before: () => Promise<void>,
) {
  let saves = 0
  await page.routeWebSocket('**/ws', (socket) => {
    const engine = socket.connectToServer()
    let sent = Promise.resolve()
    socket.onMessage((message) => {
      sent = sent.then(async () => {
        const frame = message.toString()
        const isSave =
          frame.includes('"configuration::set"') && frame.includes(`"${id}"`)
        if (isSave && saves++ === 0) await before()
        engine.send(message)
      })
    })
  })
  return () => saves
}

const saveButton = (page: Page) =>
  page.getByRole('button', { name: 'Save changes' })

const told = (page: Page) =>
  page
    .getByRole('alert')
    .filter({ hasText: 'over a change from somewhere else' })

/** The State worker's settings, saved with `patch` saved in that moment. */
async function saveStateSettings(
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
  const entry = entryOf(stack, id)
  await entry.saveElsewhere({ max_value_bytes: 1000, save_interval_ms: 2000 })
  const compares = await entry.compares()

  const saves = await beforeFirstSave(page, id, () =>
    entry.saveElsewhere(patch),
  )
  await page.goto(`${stack.consoleUrl}/#/configuration/workers/${id}`)
  const field = (name: string) => page.locator(`[data-field="${name}"] input`)
  await expect(field('max_value_bytes')).toHaveValue('1000')
  await field('max_value_bytes').fill('5000')
  await saveButton(page).click()
  await expect.poll(saves).toBeGreaterThan(0)
  return { compares, read: entry.read, field }
}

test('another setting saved in the same moment is kept, or back in the form', async ({
  page,
  stack,
}) => {
  const { compares, read, field } = await saveStateSettings(page, stack, {
    save_interval_ms: 9000,
  })
  if (!compares) {
    await expect(told(page)).toContainText('back in the form')
    await saveButton(page).click()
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
  const { compares, read } = await saveStateSettings(page, stack, {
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
  await expect(saveButton(page)).toBeDisabled()
  expect(await read()).toMatchObject({ max_value_bytes: 7000 })
})

const ROUTER = 'llm-router'
const OTHER = { api_url: 'https://other.example', api_key: 'not-for-the-page' }

let router: ISdk | undefined
test.afterEach(async () => {
  await router?.shutdown()
  router = undefined
})

/** The router's entry with the scripted provider in it, as the router has it. */
async function registerRouterEntry(stack: HarnessStack) {
  const { models } = (await stack.invoke('router::models::list', {})) as {
    models: { provider: string }[]
  }
  const provider = models[0].provider
  // The picker shows a provider that is listed and has a function of its own.
  router = registerWorker(stack.ready.engine_url)
  router.registerFunction('router::provider::list', async () => ({
    providers: [{ id: provider, supports_model_listing: false }],
  }))
  router.registerFunction(
    `provider::${provider}::refresh_models`,
    async () => ({
      count: models.length,
    }),
  )
  await expect
    .poll(() =>
      stack.invoke('router::provider::list', {}).then(
        () => true,
        () => false,
      ),
    )
    .toBe(true)
  const mine = { api_url: 'https://before.example', max_tokens: 100 }
  await stack.invoke('configuration::ensure', {
    id: ROUTER,
    name: 'Model router',
    description: 'Providers and their settings',
    metadata: { ui_form: ROUTER },
    schema: {
      type: 'object',
      properties: {
        providers: {
          type: 'object',
          properties: {
            [provider]: {
              type: 'object',
              additionalProperties: true,
              properties: {
                api_key: {
                  type: 'string',
                  writeOnly: true,
                  format: 'password',
                },
                api_url: { type: 'string' },
                max_tokens: { type: 'number' },
              },
            },
          },
        },
      },
    },
    initial_value: { providers: { [provider]: mine } },
  })
  return { provider, mine, ...entryOf(stack, ROUTER) }
}

/** Opens the provider's settings from the model picker. */
async function openProviderSettings(
  page: Page,
  stack: HarnessStack,
  provider: string,
) {
  await page.goto(stack.consoleUrl)
  // With its model named the catalog is loaded; before, it closes the menu.
  await page.locator('button[aria-label^="model: "]:visible').first().click()
  await page.getByRole('button', { name: 'Manage models' }).click()
  await page
    .locator(`[data-provider-group="${provider}"]`)
    .getByRole('button', { name: 'Configure', exact: true })
    .click()
  const address = page.locator('input[inputmode="url"]')
  await expect(address).toHaveValue('https://before.example')
  return { address, limit: page.locator('input[inputmode="numeric"]') }
}

test('provider settings keep what was saved while they were open', async ({
  page,
  stack,
}) => {
  const { provider, mine, read, saveElsewhere } =
    await registerRouterEntry(stack)
  const { address, limit } = await openProviderSettings(page, stack, provider)
  await address.fill('https://mine.example')
  await saveElsewhere({
    providers: { [provider]: { ...mine, max_tokens: 900 }, other: OTHER },
  })
  await saveButton(page).click()
  await expect.poll(read).toEqual({
    providers: {
      [provider]: { api_url: 'https://mine.example', max_tokens: 900 },
      other: OTHER,
    },
  })
  await expect(limit).toHaveValue('900')
})

test('provider settings keep, or name, another provider saved in the same moment', async ({
  page,
  stack,
}) => {
  const { provider, mine, read, saveElsewhere, compares } =
    await registerRouterEntry(stack)
  const engineCompares = await compares()
  const saves = await beforeFirstSave(page, ROUTER, () =>
    saveElsewhere({ providers: { [provider]: mine, other: OTHER } }),
  )
  const { address } = await openProviderSettings(page, stack, provider)
  await address.fill('https://mine.example')
  await saveButton(page).click()
  await expect.poll(saves).toBeGreaterThan(0)
  const saved = { ...mine, api_url: 'https://mine.example' }
  if (engineCompares) {
    await expect
      .poll(read)
      .toEqual({ providers: { [provider]: saved, other: OTHER } })
    return
  }
  await expect(told(page)).toContainText('providers.other')
  await expect(told(page)).toContainText(OTHER.api_url)
  await expect(told(page)).not.toContainText(OTHER.api_key)
  expect(await read()).toEqual({ providers: { [provider]: saved } })
})
