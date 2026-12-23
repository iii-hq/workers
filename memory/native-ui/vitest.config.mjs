import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['test/**/*.test.ts'],
    // The bundle is built once (esbuild + babel), then the page tests run it in QuickJS.
    globalSetup: ['test/global-setup.ts'],
    // The app never reads the machine's zone: a wrong one here shows where it would.
    env: { TZ: 'Pacific/Apia' },
    testTimeout: 30_000,
    hookTimeout: 120_000,
  },
})
