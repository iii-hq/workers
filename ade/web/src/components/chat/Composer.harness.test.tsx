// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  type HarnessCapabilities,
} from '@/lib/harnesses'
import { Composer } from './Composer'
import type { HarnessChoice } from './model-picker/types'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const roots: Root[] = []
afterEach(async () => {
  for (const root of roots.splice(0)) await act(async () => root.unmount())
  document.body.replaceChildren()
})

const capable = (capabilities: HarnessCapabilities): HarnessChoice => ({
  entries: [{ ...BUILT_IN_HARNESS, capabilities }],
  reasonFor: () => null,
  note: null,
  onPick: () => ({ asks: false }),
  onOpen: () => {},
})

async function mount(
  harnessControls?: HarnessCapabilities,
  isStreaming = false,
) {
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  roots.push(root)
  await act(async () =>
    root.render(
      <Composer
        model="anthropic::claude-opus-5-5"
        modelOptions={[
          { id: 'anthropic::claude-opus-5-5', label: 'claude opus 5.5' },
        ]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        externalInput={false}
        isStreaming={isStreaming}
        harness="iii"
        harnessChoice={capable(harnessControls ?? ALL_HARNESS_CAPABILITIES)}
        harnessControls={harnessControls}
      />,
    ),
  )
  return container
}

const desktopBar = (container: HTMLElement) =>
  container.querySelector<HTMLElement>('.composer-desktop-toolbar')

/** What the desktop's "+" lists. */
async function listed(bar: HTMLElement | null): Promise<string> {
  await act(async () =>
    bar?.querySelector<HTMLElement>('[data-chat-options-trigger]')?.click(),
  )
  const list = document.querySelector(
    '[role="dialog"][aria-label="Files and chat options"]',
  )
  if (!list) throw new Error('"+" opened nothing')
  return list.textContent ?? ''
}

describe('the composer’s controls follow the harness (chat harnesses D10)', () => {
  it('has one button for the harness and the model', async () => {
    const bar = desktopBar(await mount())
    const buttons = bar?.querySelectorAll('[data-model-picker-trigger="iii"]')
    expect(buttons).toHaveLength(1)
    expect(buttons?.[0].getAttribute('aria-label')).toMatch(/^model: .*, iii$/)
  })

  it('keeps every control for a harness that takes them all (iii)', async () => {
    const container = await mount(ALL_HARNESS_CAPABILITIES)
    const bar = desktopBar(container)
    expect(bar?.querySelector('[aria-label^="model"]')).toBeTruthy()
    expect(await listed(bar)).toContain('Attach files')
  })

  it('names a harness that takes no model, with no attach button', async () => {
    const container = await mount({
      ...ALL_HARNESS_CAPABILITIES,
      model: false,
      attachments: false,
    })
    const bar = desktopBar(container)
    expect(
      bar?.querySelector('[data-model-picker-trigger="iii"]')?.textContent,
    ).toBe('iii')
    expect(await listed(bar)).not.toContain('Attach files')
  })

  it('opens to look during a turn, and says why nothing can be picked', async () => {
    const container = await mount(ALL_HARNESS_CAPABILITIES, true)
    const trigger = desktopBar(container)?.querySelector<HTMLButtonElement>(
      '[data-model-picker-trigger="iii"]',
    )
    expect(trigger?.disabled).toBe(false)
    expect(trigger?.getAttribute('aria-label')).toContain(
      'Wait for the current turn to finish.',
    )
  })
})
