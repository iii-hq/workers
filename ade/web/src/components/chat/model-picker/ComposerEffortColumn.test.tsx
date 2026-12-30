// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { PickerLookContext, type PickerLookId } from '@/lib/model-picker-look'
import { ComposerEffortColumn } from './ComposerEffortColumn'
import { ComposerPickerFooter } from './ComposerPickerFooter'
import { describeComposerEffort } from './describeComposerEffort'
import type {
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from './lib/types'
import { EVERY, handOf } from './looks/hands'
import type { TraitsSelectionInput } from './traits'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
Element.prototype.scrollIntoView = () => {}

const CLAUDE: ProviderOptionDescriptor[] = [
  {
    id: 'effort',
    label: 'Reasoning',
    type: 'select',
    options: [
      { id: 'medium', label: 'Medium', isDefault: true },
      { id: 'high', label: 'High' },
      { id: 'xhigh', label: 'Extra High' },
    ],
  },
  {
    id: 'mode',
    label: 'Mode',
    type: 'select',
    role: 'mode',
    options: [
      { id: 'ask', label: 'Ask first', isDefault: true },
      { id: 'plan', label: 'Plan' },
    ],
  },
  { id: 'thinkingNotes', label: 'Show thinking', type: 'boolean' },
  { id: 'fastMode', label: 'Fast Mode', type: 'boolean' },
  { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
]

let look: PickerLookId = 'iii'
let root: Root
let host: HTMLDivElement
let chosen: ReadonlyArray<ProviderOptionSelection> | undefined
let traits: TraitsSelectionInput

function Picker({ options }: { options: ProviderOptionDescriptor[] }) {
  const [modelOptions, setModelOptions] =
    useState<ReadonlyArray<ProviderOptionSelection>>()
  chosen = modelOptions
  traits = {
    instanceId: 'claude-code',
    model: 'a::opus',
    models: [
      {
        slug: 'a::opus',
        name: 'Opus',
        capabilities: { optionDescriptors: options },
      },
    ],
    modelOptions,
    onModelOptionsChange: setModelOptions,
  }
  return (
    <PickerLookContext value={look}>
      <TooltipProvider>
        <ComposerEffortColumn traits={traits} />
        <ComposerPickerFooter traits={traits} />
      </TooltipProvider>
    </PickerLookContext>
  )
}
const open = (options = CLAUDE) =>
  act(async () => root.render(<Picker options={options} />))
const get = (selector: string) => {
  const found = document.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`${selector} is missing`)
  return found
}
const click = (element: HTMLElement) => act(async () => element.click())
const hand = () => handOf(look, (one) => document.querySelector(one))
const reveal = () => act(async () => hand().reveal()?.click())
const chosenFor = (id: string) =>
  chosen?.find((selection) => selection.id === id)?.value

beforeEach(() => {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

describe.each(EVERY)('in the look %s', (drawn) => {
  beforeEach(() => {
    look = drawn
  })

  it('lists the levels, marks the default and takes a pick', async () => {
    await open()
    expect(hand().levels()).toEqual(['Medium', 'High', 'Extra High'])
    expect(hand().chosenLevel()).toBe('Medium')
    await click(hand().level('Extra High'))
    expect(chosenFor('effort')).toBe('xhigh')
  })

  it('prints what must be known of a level under it, and only there', async () => {
    const words = 'Keep working on long-running tasks'
    await open([
      {
        id: 'effort',
        label: 'Reasoning',
        type: 'select',
        options: [
          { id: 'ultra', label: 'Ultra', description: 'The most' },
          { id: 'persistent', label: 'Persistent', description: words },
        ],
      },
    ])
    expect(hand().level('Ultra').textContent).toBe('Ultra')
    const level = hand().level('Persistent')
    const said =
      'Works by itself for hours or days. Can use a lot of your limit.'
    const by = level.getAttribute('aria-describedby')
    // A slider has room for one: it says it of the level it is at.
    if (by) expect(get(`[id="${by}"]`).textContent).toBe(said)
    else expect(host.textContent).not.toContain(said)
    // The model's own words are the tooltip, as for every level.
    expect(host.textContent).not.toContain(words)
    // A narrow composer hides the level by this class, but never this one.
    const onButton = () =>
      renderToStaticMarkup(describeComposerEffort(traits, 'label', 'sm').suffix)
    await click(hand().level('Ultra'))
    expect(onButton()).toContain('composer-model-effort')
    expect(onButton()).not.toContain('level-stays')
    await click(level)
    expect(chosenFor('effort')).toBe('persistent')
    expect(host.textContent).toContain(said)
    expect(onButton()).toContain('Persistent')
    expect(onButton()).toContain('data-model-picker-level-stays')
    expect(onButton()).not.toContain('composer-model-effort')
  })

  it.each([
    ['Default (Medium)', [], 'Medium'],
    ['Default', [], ''],
    ['High', [], 'High'],
    // With several levels it takes the name from their bars.
    ['Default (Medium)', ['low', 'high'], 'Medium'],
    ['Default', ['low', 'high'], ''],
  ])(
    'the button calls the level "%s" beside %j "%s"',
    async (label, more, said) => {
      await open([
        {
          id: 'effort',
          label: 'Reasoning',
          type: 'select',
          options: [
            { id: 'default', label, isDefault: true },
            ...more.map((id) => ({ id, label: id })),
          ],
        },
      ])
      const { suffix } = describeComposerEffort(traits, 'label', 'sm')
      const button = document.createElement('div')
      button.innerHTML = renderToStaticMarkup(suffix)
      expect(button.textContent).toBe(said)
      // No bars either, which would call an unknown default the lowest level.
      expect(button.childElementCount).toBe(said ? 1 : 0)
    },
  )

  it('has Ultracode and Fast a click away', async () => {
    await open()
    await reveal()
    await click(hand().toggle('Ultracode', true))
    await click(hand().fast('Fast Mode'))
    expect(chosenFor('ultracode')).toBe(true)
    expect(chosenFor('fastMode')).toBe(true)
    expect(describeComposerEffort(traits, 'label', 'sm').detail).toContain(
      'Ultracode',
    )
    await click(hand().toggle('Ultracode', false))
    expect(chosenFor('ultracode')).toBe(false)
  })

  it('draws an option it has never heard of', async () => {
    await open()
    await reveal()
    expect(get('[aria-label^="Mode"]').textContent).toContain('Ask first')
    await click(hand().toggle('Show thinking', true))
    expect(chosenFor('thinkingNotes')).toBe(true)
  })

  it('moves by arrows and by a letter', async () => {
    await open()
    // A slider moves by the browser's own arrows.
    if (host.querySelector('input[type="range"]')) return
    const press = (key: string) =>
      act(async () => {
        document.activeElement?.dispatchEvent(
          new KeyboardEvent('keydown', { key, bubbles: true }),
        )
      })
    act(() => get('[data-effort-level="Medium"]').focus())
    await press('ArrowDown')
    expect(document.activeElement?.getAttribute('data-effort-level')).toBe(
      'High',
    )
    await press('e')
    expect(document.activeElement?.getAttribute('data-effort-level')).toBe(
      'Extra High',
    )
  })

  it('says so when there is nothing to choose', async () => {
    await open([])
    expect(host.textContent).toContain(hand().none)
    expect(host.querySelector('[role="radiogroup"]')).toBeNull()
  })
})

it('draws as many bars as there are levels', async () => {
  look = 'iii'
  const bars = () =>
    [...host.querySelectorAll('[data-level-bars]')].map((el) =>
      el.getAttribute('data-level-bars'),
    )
  const list = (...ids: string[]): ProviderOptionDescriptor[] => [
    {
      id: 'effort',
      label: 'Reasoning',
      type: 'select',
      options: ids.map((id) => ({ id, label: id })),
    },
  ]
  await open(list('low', 'medium', 'high'))
  expect(bars()).toEqual(['1/3', '2/3', '3/3'])
  await open(list('low', 'medium', 'high', 'xhigh', 'max'))
  expect(bars()).toEqual(['1/5', '2/5', '3/5', '4/5', '5/5'])
  // None for one that leaves it to the model, nothing filled for "none".
  await open(list('default', 'none', 'low', 'high'))
  expect(bars()).toEqual(['0/2', '1/2', '2/2'])
})
