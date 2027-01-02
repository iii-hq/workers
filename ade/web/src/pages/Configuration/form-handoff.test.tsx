// @vitest-environment jsdom
import { act, startTransition } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  getPanelContext,
  requestPanelOpen,
  resetPanelContextForTests,
} from '@/lib/panel-context'
import type { ConfigFormProps } from '@/types/injectable-ui'
import { Configuration } from '.'
import { useUnsavedGuard } from './tabs/WorkersTab/useUnsavedGuard'

const entry = {
  id: 'browser',
  name: 'Browser',
  description: 'Browser settings',
  schema: { type: 'string' },
}

let form: ConfigFormProps
function Form(props: ConfigFormProps) {
  form = props
  return <output>{String(props.value)}</output>
}

vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => undefined, true],
}))
vi.mock('@/lib/chat-capabilities', () => ({
  useChatCapabilities: () => ({}),
}))
vi.mock('@/hooks/use-skip-permissions', () => ({
  useSkipPermissions: () => ({ visible: false }),
}))
vi.mock('@/lib/terminal-sessions', () => ({
  useTerminalSessions: () => ({ ask: null }),
}))
vi.mock('./tabs/ConsoleSettingsTab', () => ({ ConsoleSettingsTab: () => null }))
vi.mock('./tabs/WorkersTab/hooks', () => ({
  useConfigurationsList: () => ({ data: [entry] }),
  useWorkerRegistryReactivity: () => undefined,
  useConfigurationValue: () => ({ data: 'saved' }),
  useReadForSave: () => async () => 'saved',
  useSetConfiguration: () => ({}),
}))
vi.mock('@/lib/ui-slots', () => ({
  useExtConfigForms: () => [{ configurationId: entry.id }],
  useExtConfigForm: () => ({ component: Form }),
  useUiAssetsStatus: () => 'ready',
  useWorkerPagesOff: () => false,
  isExtConfigFormPending: () => false,
}))

const close = vi.fn()

function Settings({ hasWorkspace }: { hasWorkspace?: boolean }) {
  const { setDirty, tryNavigate } = useUnsavedGuard({
    guardHashNavigation: true,
  })
  return (
    <Configuration
      hasWorkspace={hasWorkspace}
      theme="system"
      onThemeChange={() => {}}
      onDirtyChange={setDirty}
      tryNavigate={tryNavigate}
      onClose={() => tryNavigate(close)}
    />
  )
}

function handOff() {
  requestPanelOpen({ pageId: 'browser', context: { tab: 'history' } })
  form.requestCloseSettings?.()
}

describe('configuration form handoff', () => {
  let root: Root
  let container: HTMLDivElement

  beforeEach(async () => {
    close.mockClear()
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    window.history.replaceState(null, '', '#/configuration/workers/browser')
    container = document.createElement('div')
    root = createRoot(container)
    await act(async () => root.render(<Settings hasWorkspace />))
    expect(container.querySelector('output')?.textContent).toBe('saved')
  })

  afterEach(() => {
    act(() => root.unmount())
    window.history.replaceState(null, '', '/')
    resetPanelContextForTests()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('omits the handoff in standalone Settings despite having onClose', () => {
    act(() => root.render(<Settings />))
    expect(container.querySelector('output')?.textContent).toBe('saved')
    expect(form.requestCloseSettings).toBeUndefined()
  })

  it('leaves Settings open when a form only opens a pane', () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    act(() => form.onChange('draft'))
    act(() => {
      requestPanelOpen({ pageId: 'browser' })
    })
    expect(confirm).not.toHaveBeenCalled()
    expect(close).not.toHaveBeenCalled()
    expect(container.querySelector('output')?.textContent).toBe('draft')
  })

  it('closes clean Settings without prompting and keeps the pane context', () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    act(handOff)
    expect(confirm).not.toHaveBeenCalled()
    expect(close).toHaveBeenCalledTimes(1)
    expect(getPanelContext('browser')?.context).toEqual({ tab: 'history' })
  })

  it('keeps the draft and guard on cancel, then closes on discard', () => {
    const confirm = vi
      .spyOn(window, 'confirm')
      .mockReturnValueOnce(false)
      .mockReturnValue(true)
    act(() => form.onChange('draft'))
    act(handOff)
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(close).not.toHaveBeenCalled()
    expect(container.querySelector('output')?.textContent).toBe('draft')
    expect(getPanelContext('browser')?.context).toEqual({ tab: 'history' })
    act(handOff)
    expect(confirm).toHaveBeenCalledTimes(2)
    expect(close).toHaveBeenCalledTimes(1)
  })

  it('guards an edit made in the same event as the close request', () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    act(() => {
      form.onChange('draft')
      handOff()
    })
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(close).not.toHaveBeenCalled()
    expect(container.querySelector('output')?.textContent).toBe('draft')
  })

  it('guards an edit submitted in a transition before an urgent close', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await act(async () => {
      startTransition(() => form.onChange('deferred'))
      handOff()
    })
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(close).not.toHaveBeenCalled()
    expect(container.querySelector('output')?.textContent).toBe('deferred')
  })

  it('waits for a transition that restores the saved value', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    act(() => form.onChange('draft'))
    await act(async () => {
      startTransition(() => form.onChange('saved'))
      handOff()
    })
    expect(confirm).not.toHaveBeenCalled()
    expect(close).toHaveBeenCalledTimes(1)
  })

  it('does not prompt again when a confirmed same-event close changes the hash', () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)
    act(() => {
      form.onChange('draft')
      handOff()
    })
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(close).toHaveBeenCalledTimes(1)
    act(() => {
      window.dispatchEvent(new HashChangeEvent('hashchange'))
    })
    expect(confirm).toHaveBeenCalledTimes(1)
  })
})
