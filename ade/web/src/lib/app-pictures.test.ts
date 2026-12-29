import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  appPictureState,
  requestAppPicture,
  resetAppPictures,
} from './app-pictures'
import {
  capabilitiesFromCatalog,
  setChatCapabilitiesForTests,
} from './chat-capabilities'

const call = vi.fn()
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

const beds = {
  sessionId: 's1',
  entryId: 'e1',
  functionId: 'mcp::garden::beds',
  dark: true,
}
const picture = { server: 'garden', reason: 'too_slow' }
let kept: Record<string, unknown>
const asked = (id: string) => call.mock.calls.filter(([f]) => f === id)

beforeEach(() => {
  resetAppPictures()
  kept = {}
  call.mockReset()
  call.mockImplementation(async (id: string) =>
    id === 'harness::app::pictures' ? { pictures: kept } : picture,
  )
  setChatCapabilitiesForTests({
    appPictures: true,
    appTools: ['mcp::garden::beds'],
  })
})

describe('asking for a picture', () => {
  it('draws a call once, whoever shows it', async () => {
    await Promise.all([requestAppPicture(beds), requestAppPicture(beds)])
    await requestAppPicture(beds)
    expect(asked('harness::app::pictures')).toHaveLength(1)
    expect(asked('harness::app::picture')).toHaveLength(1)
    expect(asked('harness::app::picture')[0][1]).toEqual({
      session_id: 's1',
      entry_id: 'e1',
      dark: true,
      again: false,
    })
  })

  it('takes a kept one, also when its server is gone', async () => {
    kept = { e1: picture }
    setChatCapabilitiesForTests({ appPictures: true, appTools: [] })
    await requestAppPicture(beds)
    expect(asked('harness::app::picture')).toHaveLength(0)
    await requestAppPicture({ ...beds, again: true })
    expect(asked('harness::app::picture')).toHaveLength(1)
  })

  it('can be asked for again after nobody answered', async () => {
    const phase = () => appPictureState('s1', 'e1').phase
    call.mockImplementation(async (id: string) => {
      if (id === 'harness::app::pictures') return { pictures: {} }
      throw new Error('the harness is away')
    })
    await requestAppPicture(beds)
    expect(phase()).toBe('failed')
    call.mockResolvedValue(picture)
    await requestAppPicture({ ...beds, again: true })
    expect(phase()).toBe('done')
  })

  it('asks for no tool that brings no app', async () => {
    await requestAppPicture({ ...beds, functionId: 'mcp::garden::rain' })
    expect(asked('harness::app::picture')).toHaveLength(0)
  })
})

describe('the tools that bring an app', () => {
  it('are the ones of MCP servers whose metadata names a page', () => {
    const tool = (function_id: string, resourceUri: unknown) => ({
      function_id,
      metadata: { ui: { resourceUri } },
    })
    const caps = capabilitiesFromCatalog({
      functions: [
        { function_id: 'harness::app::picture' },
        tool('mcp::garden::beds', 'ui://garden/beds.html'),
        tool('mcp::garden::rain', 'https://acme.test/'),
        tool('shell::exec', 'ui://garden/beds.html'),
        { function_id: 'mcp::garden::plain' },
        null,
      ],
    })
    expect(caps.appPictures).toBe(true)
    expect(caps.appTools).toEqual(['mcp::garden::beds'])
  })
})
