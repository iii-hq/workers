// Vitest setupFiles: every suite runs against the console's runtime stand-ins (vi.mock here applies to all files).
import { vi } from 'vitest'

vi.mock('@iii-dev/console-ui', async () => await import('./console-ui-mock'))
vi.mock('@iii-dev/console-ui/hooks', async (original) => ({
  ...(await original<typeof import('@iii-dev/console-ui/hooks')>()),
  ...(await import('./hooks-mock')),
}))
