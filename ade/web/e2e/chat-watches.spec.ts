import { registerWorker } from 'iii-browser-sdk'
import { expect, openSession, test } from './harness-stack'

/*
 * A chat's watch in the side panel, against the isolated stack: the engine,
 * the harness with its observers and the console are real. Only the worker
 * that watches is a small one of this test's own. It keeps
 * docs/sops/events-and-watches.md for parcels that do not exist, so the
 * console has never heard of it. Lost answers and other failures are in
 * ChatContextPanel.watches.test.tsx, where they can be had on demand.
 *
 * The observer calls a function of the worker, and is there before the chat's
 * one turn: that turn may use no function, and its policy would refuse the
 * observer. The panel needs a chat with a message, so the turn comes next. No
 * event is raised.
 */
test.use({ scenario: 'streamed-text' })

const WATCH_ID = 'e2e-parcel'

interface Watch {
  watch_id: string
  title: string
  status: 'active' | 'stopped'
  stopped_because?: string
  expires_at: string
  snapshot: { state: string }
}

/** `parcels`, with the state it keeps and the calls it got. */
function parcels(engineUrl: string) {
  const sdk = registerWorker(engineUrl)
  const watches = new Map<string, Watch>()
  const calls: string[] = []
  const find = (payload: unknown) => {
    const { watch_id } = payload as { watch_id: string }
    const watch = watches.get(watch_id)
    if (!watch) throw new Error('watch not found')
    return watch
  }
  const refs = [
    sdk.registerFunction(
      'parcels::parcel::on-event',
      async (event) => event ?? null,
      { private: true },
    ),
    sdk.registerFunction('parcels::note', async () => null),
    sdk.registerFunction('parcels::parcel::watch', async (payload) => {
      const { watch_id, parcel, expires_at } = payload as Watch & {
        parcel: string
      }
      const watch: Watch = {
        watch_id,
        title: parcel,
        status: 'active',
        expires_at,
        snapshot: { state: 'out_for_delivery' },
      }
      watches.set(watch_id, watch)
      return watch
    }),
    sdk.registerFunction('parcels::parcel::watch-status', async (payload) => {
      calls.push('watch-status')
      return find(payload)
    }),
    sdk.registerFunction('parcels::parcel::unwatch', async (payload) => {
      calls.push('unwatch')
      return Object.assign(find(payload), {
        status: 'stopped',
        stopped_because: 'unwatched',
      })
    }),
  ]
  return {
    calls,
    watch: () => watches.get(WATCH_ID),
    dispose: async () => {
      for (const ref of refs) ref.unregister()
      await sdk.shutdown().catch(() => undefined)
    },
  }
}

test('a watch is one row, and turning it off ends it and removes its observer', async ({
  page,
  stack,
}) => {
  const worker = parcels(stack.ready.engine_url)
  const session_id = stack.ready.session.id
  const observers = async () => {
    const { observers } = (await stack.invoke('harness::observers::list', {
      session_id,
    })) as { observers: unknown[] }
    return observers.length
  }
  try {
    // As an agent does it: observe first, then watch.
    await expect
      .poll(() =>
        stack
          .invoke('harness::observe', {
            session_id,
            function_id: 'parcels::parcel::on-event',
            filters: { 'input.watch_id': { $eq: WATCH_ID } },
            target: { function_id: 'parcels::note' },
            lifecycle: { expires_in_ms: 3_600_000 },
          })
          .then(
            () => 'observed',
            (error: unknown) =>
              error instanceof Error ? error.message : JSON.stringify(error),
          ),
      )
      .toBe('observed')
    await stack.invoke('parcels::parcel::watch', {
      watch_id: WATCH_ID,
      parcel: 'P-77',
      expires_at: new Date(Date.now() + 3 * 86_400_000).toISOString(),
    })
    expect(await observers()).toBe(1)
    const completed = stack.waitForTurnCompleted()
    await stack.send()
    expect(await completed).toMatchObject({ status: 'completed' })

    await openSession(page, stack)
    // The panel is a drawer here, whatever else the workspace shows.
    await page.setViewportSize({ width: 390, height: 844 })
    await page.locator('[data-context-pane-button]').click()
    const row = page.locator('[data-watch-row]')
    await expect(row).toHaveCount(1)
    await expect(row).toContainText('Watching P-77')
    await expect(row).toContainText('out for delivery · until')
    expect(worker.calls).toContain('watch-status')

    await row.getByRole('switch', { name: 'Watching P-77' }).click()
    const dialog = page.getByRole('alertdialog')
    await expect(dialog).toContainText('Stop watching P-77?')
    expect(worker.calls).not.toContain('unwatch')
    await dialog
      .getByRole('button', { name: 'Stop watching', exact: true })
      .click()

    await expect(row).toContainText('Watched P-77')
    await expect(row).toContainText('Ended: it was turned off')
    await expect(row.getByRole('switch')).toHaveCount(0)
    expect(worker.watch()?.stopped_because).toBe('unwatched')
    await expect.poll(observers).toBe(0)
  } finally {
    await worker.dispose()
  }
})
