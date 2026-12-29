import { expect, test } from '@playwright/test'
import { registerWorker } from 'iii-sdk'
import { withRegistryPage } from './registry-page'

test('registry notes follow a namespaced provider through the engine', async ({
  page,
}, info) => {
  await withRegistryPage(
    page,
    info,
    'workers-harness/index.html',
    async (url, pageUrl, clients) => {
      const namespace = 'deployment'
      // The engine lists process workers, so use the Node SDK for the provider.
      const options = { otel: { enabled: false }, enableMetricsReporting: false }
      const provider = registerWorker(url, {
        ...options,
        workerName: 'package-updates',
        namespace,
      })
      clients.push(provider)
      const changed = 'package-updates::on-changed'
      let reason: string | null = 'Waiting for review'
      provider.registerFunction('package-updates::status', () =>
        reason === null
          ? null
          : {
              checkedAt: '2026-06-05T08:00:00Z',
              packages: [
                { name: 'sample', current: '1.0.0', latest: '1.1.0', reason },
              ],
            },
      )
      provider.registerFunction(changed, () => ({}), { localDispatch: false })

      const fixture = registerWorker(url, {
        ...options,
        workerName: 'fixture',
        namespace: 'default',
      })
      clients.push(fixture)
      const project = { file: 'compose.yaml', namespace }
      fixture.registerFunction('compose::status', () => ({
        ...project,
        containers: [],
      }))
      fixture.registerFunction('compose::list', () => ({ projects: [project] }))
      fixture.registerFunction('ade::compose::project', () => ({
        ...project,
        containers: [
          {
            name: 'sample',
            source: 'package',
            ref: 'sample',
            version: '1.0.0',
            start_after: [],
            environment: [],
          },
        ],
      }))
      fixture.registerFunction('ade::compose::versions', () => ({
        container: 'sample',
        versions: [{ version: '1.1.0', tags: ['latest'] }],
      }))
      fixture.registerFunction('ade::compose::on-changed', () => ({}))
      await page.route('**/runtime', (route) =>
        route.fulfill({ json: { namespace: 'default' } }),
      )
      // Both SDK connections register asynchronously. Wait for a cross-namespace
      // read before opening the page, which discovers providers on its first snapshot.
      await expect
        .poll(async () => {
          try {
            return await fixture.call({
              function_id: 'package-updates::status',
              namespace,
              payload: {},
              timeoutMs: 1000,
            })
          } catch {
            return null
          }
        })
        .toMatchObject({ packages: [{ reason }] })
      await page.goto(pageUrl.href)
      const table = page.getByRole('table')
      await expect(table).toContainText('Waiting for review')
      await expect.poll(() => provider.isObserved(changed)).toBe(true)
      reason = 'Approved for rollout'
      await provider.call({ function_id: changed, payload: {} })
      await expect(table).toContainText(reason)
      await expect(table.locator('time')).toHaveCount(1)
      reason = null
      await provider.call({ function_id: changed, payload: {} })
      await expect(table).not.toContainText('Approved for rollout')
      await expect(table.locator('time')).toHaveCount(0)
      await expect(
        table.getByRole('button', { name: 'Update', exact: true }),
      ).toBeVisible()
    },
  )
})
