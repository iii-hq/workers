import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  fetchTraceHiddenFunctionIds,
  rememberedHiddenIds,
  sameHiddenIdSet,
} from './hidden-functions'

describe('sameHiddenIdSet', () => {
  it('treats equal contents as the same set, whatever the instances', () => {
    expect(sameHiddenIdSet(new Set(['a', 'b']), new Set(['b', 'a']))).toBe(true)
  })

  it('sees any difference in membership', () => {
    expect(sameHiddenIdSet(new Set(['a']), new Set(['a', 'b']))).toBe(false)
    expect(sameHiddenIdSet(new Set(['a', 'b']), new Set(['a', 'c']))).toBe(
      false,
    )
  })

  it('never matches a missing previous value', () => {
    expect(sameHiddenIdSet(undefined, new Set())).toBe(false)
  })
})

describe('the ids found last time', () => {
  const kept = new Map<string, string>()
  beforeEach(() => {
    kept.clear()
    vi.stubGlobal('localStorage', {
      getItem: (key: string) => kept.get(key) ?? null,
      setItem: (key: string, value: string) => kept.set(key, value),
    })
  })
  afterEach(() => {
    vi.unstubAllGlobals()
  })
  const read = (listFunctions: () => Promise<unknown>) =>
    fetchTraceHiddenFunctionIds(vi.fn(), listFunctions)

  it('are known before the next answer, and stay when one fails', async () => {
    expect(rememberedHiddenIds()).toBeUndefined()
    await read(async () => ({
      functions: [
        { function_id: 'a::turn', metadata: { trace_hidden: true } },
        { function_id: 'a::shown' },
      ],
    }))
    expect(rememberedHiddenIds()).toEqual(new Set(['a::turn']))
    const failed = await read(async () => {
      throw new Error('down')
    })
    expect(failed).toEqual(new Set(['a::turn']))
    expect(rememberedHiddenIds()).toEqual(new Set(['a::turn']))
    // An answer without any is an answer.
    await read(async () => ({ functions: [{ function_id: 'a::turn' }] }))
    expect(rememberedHiddenIds()).toEqual(new Set())
  })

  it('are nothing where the browser keeps nothing', async () => {
    vi.stubGlobal('localStorage', undefined)
    await read(async () => ({
      functions: [{ function_id: 'a::b', metadata: { trace_hidden: true } }],
    }))
    expect(rememberedHiddenIds()).toBeUndefined()
  })
})
