// @vitest-environment jsdom
import type { ComposerControlProps, Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ProfileOption } from './model'
import { createProfileOptionsControl } from './profile-options'

// The real package throws when loaded directly; each menu part is a plain element here.
vi.mock('@iii-dev/console-ui', () => ({
  DropdownMenu: ({ children }: { children?: ReactNode }) => <>{children}</>,
  DropdownMenuTrigger: (props: Record<string, unknown>) => <button type="button" {...props} />,
  DropdownMenuContent: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  DropdownMenuLabel: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  DropdownMenuSeparator: () => <hr />,
  DropdownMenuRadioGroup: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  DropdownMenuRadioItem: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
}))

const OPTIONS: ProfileOption[] = [{ key: 'finish', label: 'When done', choices: [{ value: 'pr', label: 'Open a PR' }] }]

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

function mount(call: ReturnType<typeof vi.fn>) {
  const Control = createProfileOptionsControl({ iii: { call } } as unknown as Host)
  return async (props: Partial<ComposerControlProps>) => {
    await act(async () => {
      root.render(
        <Control
          sessionId="s1"
          isStreaming={false}
          metadata={{}}
          setMetadata={vi.fn()}
          agentProfile={{ id: 'workflow', name: 'Workflow' }}
          {...props}
        />,
      )
    })
  }
}

const gear = () => host.querySelector('button[aria-label^="Run settings"]')

describe('the profile-options control', () => {
  it('reads the options again when the chat changes, so an edited profile shows', async () => {
    const call = vi.fn().mockResolvedValueOnce({ options: OPTIONS }).mockResolvedValueOnce({ options: [] })
    const render = mount(call)
    await render({ sessionId: 's1' })
    expect(gear()).not.toBeNull()
    await render({ sessionId: 's2' })
    expect(call).toHaveBeenCalledTimes(2)
    expect(gear()).toBeNull()
  })

  it('tries a failed read again when a turn starts or ends', async () => {
    const call = vi.fn().mockRejectedValueOnce(new Error('down')).mockResolvedValue({ options: OPTIONS })
    const render = mount(call)
    await render({})
    expect(gear()).toBeNull()
    await render({ isStreaming: true })
    expect(call).toHaveBeenCalledTimes(2)
    expect(gear()).not.toBeNull()
  })

  it('a read that worked is not repeated by a turn', async () => {
    const call = vi.fn().mockResolvedValue({ options: OPTIONS })
    const render = mount(call)
    await render({})
    await render({ isStreaming: true })
    await render({ isStreaming: false })
    expect(call).toHaveBeenCalledTimes(1)
  })
})
