// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { loadPinnedModels, savePinnedModels } from '@/lib/pinned-models'
import { loadLastModel } from '@/lib/storage'
import { ModelPicker, ModelPickerPanel } from './ModelPicker'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true
Element.prototype.scrollIntoView = () => {}

const options = Array.from({ length: 8 }, (_, n) => ({
  id: `openai::m${n + 1}`,
  label: `model ${n + 1}`,
}))
const providers = [
  {
    id: 'openai',
    display_name: 'OpenAI',
    supports_model_listing: true,
    configured: true,
    available: true,
  },
]

let host: HTMLDivElement
let root: Root
beforeEach(() => {
  localStorage.clear()
  savePinnedModels([])
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const star = (label: string) =>
  document.querySelector<HTMLButtonElement>(
    `button[data-model-star][aria-label*="${label} " i]`,
  )
const click = (button: HTMLElement | null) => {
  if (!button) throw new Error('button missing')
  return act(async () => button.click())
}

async function openPicker(harness?: string) {
  const onChange = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ModelPicker
          value="openai::m1"
          options={options}
          providers={providers}
          harness={harness}
          thinkingLevel="default"
          onChange={onChange}
          onThinkingLevelChange={() => {}}
          showRefresh={false}
        />
      </TooltipProvider>,
    ),
  )
  const trigger = host.querySelector<HTMLElement>(
    'button[aria-label^="model:"]',
  )
  await click(trigger)
  return onChange
}

describe('the star on a model row', () => {
  it('has no limit, picks nothing, and leaves the last model alone', async () => {
    const onChange = await openPicker()
    for (const option of options) await click(star(`Add ${option.label}`))
    expect(loadPinnedModels().map((entry) => entry.id)).toEqual(
      options.map((option) => option.id),
    )
    expect(onChange).not.toHaveBeenCalled()
    expect(localStorage.getItem('iii-chat-last-model')).toBeNull()
    // Nothing was started yet: the first favorite is where a new chat begins.
    expect(loadLastModel()).toBe('openai::m1')
    // The stars are lit; the favorites follow when the picker opens again.
    // (The chat's model is listed twice, so count the models, not the rows.)
    const lit = [...document.querySelectorAll('[data-model-star="on"]')].map(
      (button) => button.getAttribute('aria-label'),
    )
    expect(new Set(lit).size).toBe(options.length)
  })

  it('takes the star away again, also from the favorites', async () => {
    savePinnedModels([
      { id: 'openai::m2', effort: 'default', harness: 'iii' },
      { id: 'openai::m3', effort: 'default', harness: 'iii' },
    ])
    await openPicker()
    await click(star('Remove model 2'))
    expect(loadPinnedModels().map((entry) => entry.id)).toEqual(['openai::m3'])
  })

  it('stars for the harness the picker is in', async () => {
    await openPicker('claude-code')
    await click(star('Add model 4'))
    expect(loadPinnedModels()).toEqual([
      { id: 'openai::m4', effort: 'default', harness: 'claude-code' },
    ])
  })
})

describe("the chat's own model among the favorites", () => {
  it('keeps the effort of the chat when it is clicked', async () => {
    savePinnedModels([{ id: 'openai::m1', effort: 'low', harness: 'iii' }])
    const thinking = options.map((option) => ({
      ...option,
      supportsThinking: true,
      reasoningEfforts: [{ effort: 'low' }, { effort: 'high' }],
    }))
    const onChange = vi.fn()
    const onEffort = vi.fn()
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ModelPicker
            value="openai::m1"
            options={thinking}
            providers={providers}
            thinkingLevel="high"
            onChange={onChange}
            onThinkingLevelChange={onEffort}
            showRefresh={false}
          />
        </TooltipProvider>,
      ),
    )
    await click(host.querySelector<HTMLElement>('button[aria-label^="model:"]'))
    await click(
      document.querySelector<HTMLElement>('[data-model-row="fav:openai::m1"]'),
    )
    expect(onChange).toHaveBeenCalledWith('openai::m1', 'high')
    expect(onEffort).not.toHaveBeenCalled()
  })
})

describe('the phone list', () => {
  it('lists a starred model above the catalog the next time it opens', async () => {
    const onChange = vi.fn()
    const open = (visit: number) =>
      act(async () =>
        root.render(
          <TooltipProvider>
            <ModelPickerPanel
              key={visit}
              value="openai::m1"
              options={options}
              providers={providers}
              thinkingLevel="default"
              onChange={onChange}
              onThinkingLevelChange={() => {}}
            />
          </TooltipProvider>,
        ),
      )
    await open(1)
    expect(host.querySelector('[data-model-favorites]')).toBeNull()
    await click(star('Add model 5'))
    expect(host.querySelector('[data-model-favorites]')).toBeNull()
    await open(2)
    const favorite = host.querySelector<HTMLElement>(
      '[data-model-favorites] [data-model-option="openai::m5"]',
    )
    await click(favorite)
    expect(onChange).toHaveBeenCalledWith('openai::m5', 'default')
    // Two rows of one model are two elements with two ids.
    const ids = [...host.querySelectorAll('[data-model-option]')].map(
      (row) => row.id,
    )
    expect(new Set(ids).size).toBe(ids.length)
  })
})
