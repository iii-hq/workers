import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { rm, writeFile } from 'node:fs/promises'
import net from 'node:net'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { type IIIClient, registerWorker } from 'iii-sdk'
import { build, preview } from 'vite'

async function freePort() {
  const server = net.createServer().listen(0, '127.0.0.1')
  await once(server, 'listening')
  const port = (server.address() as net.AddressInfo).port
  server.close()
  await once(server, 'close')
  return port
}

test('registry notes follow a namespaced provider through the engine', async ({
  page,
}, info) => {
  const binary = process.env.III_BIN
  if (!binary) throw new Error('III_BIN is required for Console E2E')
  const port = await freePort()
  const url = `ws://127.0.0.1:${port}`
  const root = path.resolve(import.meta.dirname, '..')
  const outDir = info.outputPath('web')
  const config = info.outputPath('engine.yaml')

  // Keep the Workers UI fixture, but route every call through the real client.
  await build({
    root,
    configFile: path.join(root, 'e2e/workers-harness/vite.config.ts'),
    resolve: {
      alias: [
        {
          find: '@/lib/iii-client',
          replacement: path.join(root, 'src/lib/iii-client.ts'),
        },
      ],
    },
    define: { 'import.meta.env.VITE_ENGINE_WS_URL': JSON.stringify(url) },
    build: { outDir },
    logLevel: 'error',
  })
  const web = await preview({
    root,
    configFile: false,
    build: { outDir },
    preview: { host: '127.0.0.1', port: 0 },
  })
  const clients: IIIClient[] = []
  let stopEngine: (() => Promise<void>) | undefined
  try {
    // The listener needs the browser's exact origin, including Vite's assigned port.
    const pageUrl = new URL(
      '/e2e/workers-harness/index.html',
      web.resolvedUrls?.local[0],
    )
    await writeFile(
      config,
      `workers:
  - name: iii-worker-manager
    config:
      host: 127.0.0.1
      port: ${port}
      allowed_origins: ["${pageUrl.origin}"]
`,
    )
    const engine = spawn(binary, ['--config', config, '--no-update-check'], {
      cwd: info.outputDir,
      env: { HOME: info.outputDir, PATH: process.env.PATH, NO_COLOR: '1' },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    const closed = new Promise<void>((resolve) =>
      engine.once('close', () => resolve()),
    )
    stopEngine = async () => {
      engine.kill('SIGTERM')
      const force = setTimeout(() => engine.kill('SIGKILL'), 3000)
      await closed
      clearTimeout(force)
    }
    let logs = ''
    engine.stdout.on('data', (chunk) => {
      logs += chunk
    })
    engine.stderr.on('data', (chunk) => {
      logs += chunk
    })
    await once(engine, 'spawn')
    await expect
      .poll(() => {
        if (engine.exitCode !== null) throw new Error(logs)
        return logs
      })
      .toContain(`127.0.0.1:${port}`)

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
  } finally {
    await Promise.allSettled([
      page.close(),
      ...clients.map((client) => client.shutdown()),
    ])
    await stopEngine?.()
    await web.close()
    await rm(outDir, { recursive: true, force: true })
  }
})
