// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  ALL_HARNESS_CAPABILITIES,
  type HarnessCapabilities,
} from '@/lib/harnesses'
import { Composer } from './Composer'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const roots: Root[] = []
afterEach(async () => {
  for (const root of roots.splice(0)) await act(async () => root.unmount())
  document.body.replaceChildren()
})

async function mount(
  harnessControls?: HarnessCapabilities,
  extra: { harnessNote?: string; showSuggestions?: boolean } = {},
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
        harnessPicker={<button type="button" data-testid="harness-chip" />}
        harnessControls={harnessControls}
        {...extra}
      />,
    ),
  )
  return container
}

const desktopBar = (container: HTMLElement) =>
  container.querySelector<HTMLElement>('.composer-desktop-toolbar')

describe('the composer’s controls follow the harness (chat harnesses D10)', () => {
  it('puts the Harness chip first in the bar, before the model', async () => {
    const container = await mount()
    const bar = desktopBar(container)
    const chip = bar?.querySelector('[data-testid="harness-chip"]')
    const model = bar?.querySelector('[aria-label^="model"]')
    expect(chip).toBeTruthy()
    expect(model).toBeTruthy()
    // The chip comes before the model picker in the document.
    expect(
      chip &&
        model &&
        chip.compareDocumentPosition(model) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()
  })

  it('keeps every control for a harness that takes them all (iii)', async () => {
    const container = await mount(ALL_HARNESS_CAPABILITIES)
    const bar = desktopBar(container)
    expect(bar?.querySelector('[aria-label^="model"]')).toBeTruthy()
    expect(bar?.querySelector('[aria-label="attach files"]')).toBeTruthy()
  })

  it('shows no model picker and no attach button for a harness without them', async () => {
    const container = await mount({
      ...ALL_HARNESS_CAPABILITIES,
      model: false,
      attachments: false,
    })
    const bar = desktopBar(container)
    expect(bar?.querySelector('[data-testid="harness-chip"]')).toBeTruthy()
    expect(bar?.querySelector('[aria-label^="model"]')).toBeNull()
    expect(bar?.querySelector('[aria-label="attach files"]')).toBeNull()
  })

  it('says who runs a new chat under the composer', async () => {
    const container = await mount(undefined, {
      harnessNote: 'iii runs this chat.',
      showSuggestions: true,
    })
    expect(container.querySelector('[data-harness-note]')?.textContent).toBe(
      'iii runs this chat.',
    )
    const later = await mount(undefined, { harnessNote: 'iii runs this chat.' })
    expect(later.querySelector('[data-harness-note]')).toBeNull()
  })
})
