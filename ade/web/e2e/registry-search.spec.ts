import { WORKERS_REGISTRY_URL } from '../src/lib/workers-registry'
import { expect, expectPassingResult, openSession, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

test('the palette reads registry_search from the running Directory’s renamed entry', async ({
  page,
  stack,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  const id = 'playground-directory'
  expect(await stack.invoke('directory::configuration-id', {})).toEqual({ id })
  const { value } = (await stack.invoke('configuration::get', {
    id,
    raw: true,
  })) as { value: Record<string, unknown> }
  await stack.invoke('configuration::set', {
    id,
    value: { ...value, registry_search: false },
  })
  expect(await stack.invoke('configuration::get', { id })).toMatchObject({
    value: { registry_search: false },
  })

  // Looking up the default ID would enable search. Matching by form would
  // report ambiguity instead of showing that this project turned search off.
  await stack.invoke('configuration::ensure', {
    id: 'iii-directory',
    name: 'Other Directory',
    description: 'Another project on this engine',
    metadata: { ui_form: 'iii-directory' },
    schema: { type: 'object' },
    initial_value: { registry_search: true },
  })

  expect(
    await stack.invoke('configuration::get', { id: 'iii-directory' }),
  ).toMatchObject({
    value: { registry_search: true },
  })

  const requests: string[] = []
  await page.route(
    (url) => url.origin === WORKERS_REGISTRY_URL,
    async (route) => {
      requests.push(route.request().url())
      await route.fulfill({
        headers: { 'access-control-allow-origin': '*' },
        json: { workers: [] },
      })
    },
  )
  await openSession(page, stack)
  await page.keyboard.press('ControlOrMeta+k')
  const palette = page.getByRole('dialog')
  await expect(
    palette.getByText('Registry search is off.', { exact: true }),
  ).toBeVisible()
  expect(requests).toEqual([])

  const search = palette.getByRole('button', { name: 'Search registry once' })
  await search.click()
  await expect(search).toBeHidden()
  expect(requests).toHaveLength(1)
  expect(new URL(requests[0]).searchParams.get('tag')).toBe('provider')
  expectPassingResult(await stack.finish())
})
