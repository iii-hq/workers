import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['test/**/*.test.ts'],
    // The bundle is built once (esbuild + babel), then the page tests run it in QuickJS.
    globalSetup: ['test/global-setup.ts'],
    // How long a step takes goes by its work, not by how busy the machine is: test/clock.ts.
    setupFiles: ['test/setup.ts'],
    testTimeout: 30_000,
    hookTimeout: 120_000,
  },
})
