import { expect, test } from '@playwright/test'
import { registerWorker } from 'iii-sdk'
import { withRegistryPage } from './registry-page'

test('automatic updates belong to one agent and going back turns them off', async ({
  page,
}, info) => {
  await withRegistryPage(
    page,
    info,
    'registry-agents.html',
    async (url, pageUrl, clients) => {
      const options = {
        namespace: 'default',
        otel: { enabled: false },
        enableMetricsReporting: false,
      }
      const worker = registerWorker(url, {
        ...options,
        workerName: 'acp-client',
      })
      const reader = registerWorker(url, { ...options, workerName: 'fixture' })
      clients.push(worker, reader)
      const version = (name: string, version: string) => ({
        name,
        version,
        fingerprint: `${name}-${version}`,
        address: 'https://example.com/agent',
        installed_at_ms: Date.UTC(2026, 0, 1),
      })
      const first = version('One', '1.0.0')
      const next = { ...version('One', '1.1.0'), updated_from: '1.0.0' }
      let enabled = false
      let updated = false
      const calls: unknown[] = []
      const installed = 'acp-client::registry::installed'
      worker.registerFunction(installed, () => ({
        agents: [
          {
            id: 'one',
            agent: 'reg-one',
            now: updated ? next : first,
            before: updated ? first : null,
            update_by_itself: enabled,
          },
          {
            id: 'two',
            agent: 'reg-two',
            now: version('Two', '2.0.0'),
            update_by_itself: false,
          },
        ],
        installs: [],
      }))
      worker.registerFunction('acp-client::registry::list', () => ({}))
      worker.registerFunction('acp-client::registry::updates', (payload) => {
        calls.push(payload)
        enabled = (payload as { enabled: boolean }).enabled
        return {}
      })
      worker.registerFunction('acp-client::registry::back', (payload) => {
        calls.push(payload)
        updated = false
        enabled = false
        return {}
      })
      await page.route('**/runtime', (route) =>
        route.fulfill({ json: { namespace: 'default' } }),
      )
      await expect
        .poll(() =>
          reader
            .call({ function_id: installed, payload: {}, timeoutMs: 1000 })
            .catch(() => null),
        )
        .toMatchObject({ installs: [] })
      await page.goto(pageUrl.href)
      const toggle = (name: string) =>
        page.getByRole('switch', { name: `Update by itself – ${name}` })
      await expect(toggle('One')).not.toBeChecked()
      await expect(toggle('One')).toHaveAccessibleDescription(
        /takes over the publisher's account, or that of a package it uses/,
      )
      await toggle('One').click()
      await expect(toggle('One')).toBeChecked()
      await expect(toggle('Two')).not.toBeChecked()
      // The engine adds who called.
      expect(calls).toMatchObject([
        { id: 'one', fingerprint: first.fingerprint, enabled: true },
      ])

      // The fixture reports the result of the worker's next daily check.
      updated = true
      await page.reload()
      await expect(page.locator('time')).toContainText('Updated from 1.0.0')
      await page.getByRole('button', { name: 'More for One' }).click()
      await page.getByRole('menuitem', { name: 'Go back to 1.0.0' }).click()
      await expect(toggle('One')).not.toBeChecked()
      expect(calls.at(-1)).toMatchObject({
        id: 'one',
        fingerprint: first.fingerprint,
      })
      await expect(page.locator('time')).toHaveCount(0)
    },
  )
})
