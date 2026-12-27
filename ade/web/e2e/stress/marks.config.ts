import { fileURLToPath, URL } from 'node:url'
import { defineConfig } from '@playwright/test'

/**
 * Copying marked parts of a chat, in the three browsers: `pnpm test:marks`.
 * Serves a production build of /transcript-stress.html, with no engine. The dev
 * server reloads a page while it is still finding what to bundle, and sends
 * hundreds of files for each.
 */
const port = Number(process.env.MARKS_PORT) || 4192
const origin = `http://127.0.0.1:${port}`
const vite = 'pnpm exec vite'
const config = '--config e2e/stress/marks.vite.config.ts'

export default defineConfig({
  testDir: '.',
  testMatch: 'transcript-marks.spec.ts',
  fullyParallel: true,
  workers: 2,
  retries: 0,
  forbidOnly: !!process.env.CI,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  reporter: [['list']],
  outputDir: '../../../../target/console-marks/results',
  use: {
    baseURL: origin,
    viewport: { width: 1440, height: 900 },
    trace: 'retain-on-failure',
  },
  projects: (['chromium', 'firefox', 'webkit'] as const).map((browserName) => ({
    name: browserName,
    use: { browserName },
  })),
  webServer: {
    command: `${vite} build ${config} && ${vite} preview ${config} --host 127.0.0.1 --port ${port} --strictPort`,
    cwd: fileURLToPath(new URL('../..', import.meta.url)),
    url: `${origin}/transcript-stress.html`,
    // Never another checkout's server, or yesterday's build.
    reuseExistingServer: false,
    timeout: 300_000,
  },
})
