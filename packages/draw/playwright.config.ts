import { defineConfig } from '@playwright/test'

/** What only a real browser can answer: decoding, painting and touch. */
export default defineConfig({
  testDir: './browser-tests',
  workers: 1,
  timeout: 60_000,
  reporter: [['list']],
  outputDir: 'node_modules/.playwright',
  use: { browserName: 'chromium', launchOptions: { chromiumSandbox: true } },
})
