import { beforeEach, describe, expect, it, vi } from 'vitest'
import { awaitFunctions } from '@/lib/onboarding/functions'
import { cloudDeclaration, installCloudWorker } from './CloudSetupDialog'

vi.mock('@/lib/onboarding/functions', () => ({ awaitFunctions: vi.fn() }))

describe('cloud setup install', () => {
  beforeEach(() =>
    vi.mocked(awaitFunctions).mockReset().mockResolvedValue(undefined),
  )

  it('finds iii-cloud in the compose project that declared it', () => {
    expect(
      cloudDeclaration({
        projects: [
          {
            file: '/one/worker-compose.yaml',
            containers: [{ container: 'harness', state: 'ready' }],
          },
          {
            file: '/two/worker-compose.yaml',
            containers: [{ container: 'iii-cloud', state: 'stopped' }],
          },
        ],
      }),
    ).toEqual({ file: '/two/worker-compose.yaml', state: 'stopped' })
  })

  it('adds the worker only after the person confirms and starts an existing stopped declaration', async () => {
    const call = vi.fn(async (id: string) => {
      if (id === 'compose::list')
        return {
          projects: [
            {
              file: '/project/worker-compose.yaml',
              containers: [{ container: 'iii-cloud', state: 'stopped' }],
            },
          ],
        }
      if (id === 'compose::up') return { status: 'ok' }
      return {}
    })

    await installCloudWorker({ call } as never)

    expect(awaitFunctions).toHaveBeenCalledWith(['compose::add'])
    expect(call).toHaveBeenNthCalledWith(
      1,
      'compose::add',
      { workers: ['iii-cloud'] },
      { timeoutMs: 60_000 },
    )
    expect(call).toHaveBeenNthCalledWith(
      3,
      'compose::up',
      {
        file: '/project/worker-compose.yaml',
        container: 'iii-cloud',
      },
      { timeoutMs: 600_000 },
    )
  })
})
