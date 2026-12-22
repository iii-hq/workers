import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { fetchWork } from './api'

describe('fetchWork (A16)', () => {
  it('asks for everything in one round trip', async () => {
    const asked: string[] = []
    const iii = {
      call: (id: string) => {
        asked.push(id)
        return new Promise(() => undefined)
      },
    } as unknown as ExtensionIii
    void fetchWork(iii)
    await Promise.resolve()
    expect(asked.sort()).toEqual([
      'control-plane::activities::list',
      'control-plane::activities::list',
      'control-plane::activities::list',
      'control-plane::attention::list',
      'control-plane::projects::list',
      'control-plane::status',
    ])
  })
})
