import { fileURLToPath, URL } from 'node:url'
import { defineConfig } from '@playwright/test'

/* The skills-and-servers harness's own run (`pnpm test:e2e:tool-switches`): a
   production build served by `vite preview` on 4182, no engine. */
export default defineConfig({
  testDir: '..',
  testMatch: 'tool-switches.spec.ts',
  fullyParallel: false,
  workers: 1,
  timeout: 30_000,
  expect: { timeout: 8_000 },
  reporter: [['list']],
  outputDir: '../../../../target/tool-switches-e2e',
  use: {
    baseURL: 'http://127.0.0.1:4182',
    browserName: 'chromium',
    viewport: { width: 1280, height: 900 },
    launchOptions: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }
      : undefined,
    trace: 'retain-on-failure',
  },
  webServer: {
    command:
      'pnpm exec vite build --config e2e/tool-switches-harness/vite.config.ts && pnpm exec vite preview --config e2e/tool-switches-harness/vite.config.ts',
    cwd: fileURLToPath(new URL('../..', import.meta.url)),
    url: 'http://127.0.0.1:4182/e2e/tool-switches-harness/index.html',
    reuseExistingServer: false,
  },
})
