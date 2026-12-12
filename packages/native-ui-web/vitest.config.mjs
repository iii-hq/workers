import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['test/**/*.test.{ts,tsx}'],
    // Some files build fixture bundles (esbuild + babel) with buildNativeUi before running them.
    testTimeout: 30_000,
    hookTimeout: 120_000,
  },
})
