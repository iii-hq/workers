// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { HostFacts, machineOf } from './host-facts'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const link = { url: 'https://cloud.example.com' } as never
const others = (o: object) => ({ machines: 1, needing_you: 0, at: 0, ...o }) as never

it('says the name of this machine, and the others as a number that leads to iii cloud', () => {
  expect(machineOf({ machine_name: 'Machine A', link: {} as never }, null)).toEqual({ name: 'Machine A', others: null })
  expect(machineOf({ machine_name: 'Machine A', link }, others({ waiting: 3 }))?.others).toEqual({
    label: '1 other machine',
    detail: 'Open in iii cloud',
    needs: 3,
    href: 'https://cloud.example.com/account/machines',
  })
  expect(machineOf({ machine_name: 'Machine A', link }, others({ machines: 2, offline: 1 }))?.others).toMatchObject({
    label: '2 other machines',
    detail: '1 offline. Open in iii cloud',
  })
})

it('gives the Console the number and the machine, and the number again when it changes', async () => {
  let waiting = 2
  const handlers = new Map<string, () => void>()
  const needs = vi.fn()
  const describeIt = vi.fn()
  const host = {
    iii: {
      browserId: 'tab',
      call: async (id: string) => {
        if (id === 'control-plane::attention::list') return { items: [], open_count: waiting }
        if (id === 'control-plane::federation::get') return { machine_name: 'Machine A', link: null }
        throw new Error('no summary on this control plane')
      },
      on: (id: string, handler: () => void) => {
        handlers.set(id, handler)
        return () => {}
      },
      observe: () => () => {},
      addConnectionStateListener: (l: (s: string) => void) => (l('connected'), () => {}),
    },
    pages: { needs },
    machine: { describe: describeIt },
  } as unknown as Host
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<HostFacts host={host} pageId="page-a" />))
  await vi.waitFor(() => expect(needs).toHaveBeenLastCalledWith('page-a', 2))
  expect(describeIt).toHaveBeenLastCalledWith({ name: 'Machine A', others: null })

  waiting = 0
  await act(async () => [...handlers].find(([id]) => id.includes('tab-needs'))?.[1]())
  await vi.waitFor(() => expect(needs).toHaveBeenLastCalledWith('page-a', 0), { timeout: 3000 })
  await act(async () => root.unmount())
})
