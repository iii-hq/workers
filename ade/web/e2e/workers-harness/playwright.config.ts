import { fileURLToPath, URL } from 'node:url'
import { defineConfig } from '@playwright/test'
import { parallelWorkers } from '../parallel-workers'

export default defineConfig({
  testDir: '..',
  testMatch: ['workers-settings.spec.ts', 'workspace-header.spec.ts'],
  // One file holds the suite: each test owns its page and its in-memory
  // backend, so they run side by side and split across shards.
  fullyParallel: true,
  workers: parallelWorkers(1),
  // Bounds a hang. A test per core takes about twice as long as one alone:
  // the slowest under this limit reached 25 s on a four-core runner.
  timeout: 60_000,
  expect: { timeout: 8_000 },
  reporter: [['list']],
  outputDir: '../../../../target/workers-settings-e2e',
  use: {
    baseURL: 'http://127.0.0.1:4180',
    browserName: 'chromium',
    viewport: { width: 1656, height: 1314 },
    launchOptions: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }
      : undefined,
    trace: 'retain-on-failure',
  },
  webServer: {
    command:
      'pnpm exec vite build --config e2e/workers-harness/vite.config.ts && pnpm exec vite preview --config e2e/workers-harness/vite.config.ts',
    cwd: fileURLToPath(new URL('../..', import.meta.url)),
    url: 'http://127.0.0.1:4180/e2e/workers-harness/index.html',
    reuseExistingServer: true,
  },
})
