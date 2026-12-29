import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { rm, writeFile } from 'node:fs/promises'
import net from 'node:net'
import path from 'node:path'
import { expect, type Page, type TestInfo } from '@playwright/test'
import type { IIIClient } from 'iii-sdk'
import { build, preview } from 'vite'

async function freePort() {
  const server = net.createServer().listen(0, '127.0.0.1')
  await once(server, 'listening')
  const port = (server.address() as net.AddressInfo).port
  server.close()
  await once(server, 'close')
  return port
}

/** Both registry pages talk to an isolated engine through the browser SDK. */
export async function withRegistryPage(
  page: Page,
  info: TestInfo,
  entry: 'workers-harness/index.html' | 'registry-agents.html',
  visit: (url: string, pageUrl: URL, clients: IIIClient[]) => Promise<void>,
) {
  const binary = process.env.III_BIN
  if (!binary) throw new Error('III_BIN is required for Console E2E')
  const port = await freePort()
  const url = `ws://127.0.0.1:${port}`
  const root = path.resolve(import.meta.dirname, '..')
  const outDir = info.outputPath('web')
  const config = info.outputPath('engine.yaml')

  // Use the real browser client for both fixtures.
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
    build: {
      outDir,
      rollupOptions: { input: path.join(root, 'e2e', entry) },
    },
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
    const pageUrl = new URL(`/e2e/${entry}`, web.resolvedUrls?.local[0])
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

    await visit(url, pageUrl, clients)
  } finally {
    await Promise.allSettled([
      page.close(),
      ...clients.map((client) => client.shutdown()),
    ])
    await stopEngine?.()
    await web.close()
    await rm(outDir, { recursive: true, force: true })
  }
}
