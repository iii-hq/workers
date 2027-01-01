// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  appPictureState,
  resetAppPictures,
  useKeptAppPictures,
} from '@/lib/app-pictures'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { FunctionCallMessage } from '@/types/chat'
import { AppPicture } from './AppPicture'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const client = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))
vi.mock('@/hooks/use-lazy-attachment', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/hooks/use-lazy-attachment')>()),
  observeFirstIntersection: (_: Element, seen: () => void) => {
    seen()
    return () => {}
  },
}))

const beds = {
  id: 'm1',
  role: 'function-call',
  functionId: 'mcp::garden::beds',
  sessionId: 's1',
  resultEntryId: 'e1',
  input: {},
  output: 'Three beds',
} as unknown as FunctionCallMessage
const slow = { server: 'garden', reason: 'too_slow' }
const asked = (id: string) =>
  client.call.mock.calls.filter(([called]) => called === id)

let unmount = () => {}
async function show(node: ReactNode) {
  const root = createRoot(document.createElement('div'))
  unmount = () => act(() => root.unmount())
  await act(async () => root.render(node))
}
const connected = (...appTools: string[]) =>
  act(async () => setChatCapabilitiesForTests({ appPictures: true, appTools }))

beforeEach(() => {
  resetAppPictures()
  client.call.mockReset()
})
afterEach(() => {
  unmount()
  setChatCapabilitiesForTests(null)
})

it('draws the app of a call in sight once its server is connected', async () => {
  client.call.mockImplementation(async (id: string) =>
    id === 'harness::app::pictures' ? { pictures: {} } : slow,
  )
  await connected()
  await show(<AppPicture message={beds} text />)
  expect(asked('harness::app::picture')).toHaveLength(0)
  await connected('mcp::garden::beds')
  await vi.waitFor(() => expect(asked('harness::app::picture')).toHaveLength(1))
})

it('knows the kept pictures of a chat before a call of it is shown', async () => {
  client.call.mockResolvedValue({ pictures: { e1: slow } })
  await connected()
  function Transcript({ calls }: { calls: FunctionCallMessage[] }) {
    useKeptAppPictures(calls)
    return null
  }
  const other = { ...beds, functionId: 'shell::exec' }
  await show(<Transcript calls={[other]} />)
  expect(client.call).not.toHaveBeenCalled()
  unmount()
  await show(<Transcript calls={[other, beds]} />)
  await vi.waitFor(() => expect(appPictureState('s1', 'e1').phase).toBe('done'))
})
