import { defineConfig } from 'vitest/config'

// The tests read times as a person in Brazil (UTC-3) does; CI runs in UTC.
process.env.TZ = 'America/Sao_Paulo'

export default defineConfig({
  test: { environment: 'jsdom', setupFiles: ['./src/__tests__/mocks.setup.ts'] },
})
