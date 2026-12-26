import { fileURLToPath, URL } from 'node:url'
import { defineConfig, devices } from '@playwright/test'

/**
 * The message list and the chat list in a real layout: `pnpm test:lists`.
 * Serves a production build of /transcript-stress.html, with no engine.
 *
 * No retries: a test that fails now and then is a finding.
 */
const port = Number(process.env.LISTS_PORT) || 4191
const origin = `http://127.0.0.1:${port}`
const vite = 'pnpm exec vite'
const config = '--config e2e/stress/lists.vite.config.ts'
const viewport = { width: 1440, height: 900 }

export default defineConfig({
  testDir: '.',
  testMatch: ['transcript-*.spec.ts', 'chat-list-*.spec.ts'],
  // Each test has a page of its own and waits for states, so two at a time
  // change nothing but how long it takes.
  fullyParallel: true,
  workers: 2,
  retries: 0,
  forbidOnly: !!process.env.CI,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  reporter: [['list']],
  outputDir: '../../../../target/console-lists/results',
  use: { baseURL: origin, trace: 'retain-on-failure' },
  projects: [
    {
      name: 'chromium',
      use: {
        ...devices['Desktop Chrome'],
        viewport,
        launchOptions: {
          executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
          channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
        },
      },
    },
    {
      // Safari's engine scrolls on a thread of its own, so a written offset
      // can be put back or clamped there.
      name: 'webkit',
      testMatch: /transcript-(reading|place|map)\.spec\.ts/,
      use: { ...devices['Desktop Safari'], viewport, deviceScaleFactor: 1 },
    },
  ],
  webServer: {
    command: `${vite} build ${config} && ${vite} preview ${config} --host 127.0.0.1 --port ${port} --strictPort`,
    cwd: fileURLToPath(new URL('../..', import.meta.url)),
    url: `${origin}/transcript-stress.html`,
    // Never another checkout's server, or yesterday's build.
    reuseExistingServer: false,
    timeout: 180_000,
  },
})
