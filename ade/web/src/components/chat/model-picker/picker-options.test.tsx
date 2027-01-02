// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { PickerLookContext, type PickerLookId } from '@/lib/model-picker-look'
import type { ModelOption } from '@/types/chat'
import { ComposerEffortColumn } from './ComposerEffortColumn'
import { ComposerPickerFooter } from './ComposerPickerFooter'
import { DockedModelPicker } from './DockedModelPicker'
import { describeComposerEffort } from './describeComposerEffort'
import { resolveEffortGlyph } from './EffortGlyph'
import { nextEffort } from './lib/iii-models'
import { providerInstanceEntry } from './lib/instances'
import { getPromptControlledTraits } from './lib/model-traits'
import { adjacentModelPickerProvider } from './lib/picker-rows'
import type { ProviderOptionDescriptor } from './lib/types'
import { lockBackgroundScroll } from './lockBackgroundScroll'
import { EVERY, handOf } from './looks/hands'
import { getTraitsSectionVisibility } from './traits'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
Element.prototype.scrollIntoView = () => {}
Element.prototype.scrollTo = () => {}
vi.stubGlobal(
  'ResizeObserver',
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
)

const EFFORT: ProviderOptionDescriptor = {
  id: 'effort',
  label: 'Reasoning',
  type: 'select',
  role: 'reasoning',
  options: [
    { id: 'low', label: 'Low' },
    { id: 'high', label: 'High', isDefault: true },
  ],
}
const CONTEXT: ProviderOptionDescriptor = {
  id: 'contextWindow',
  label: 'Context window',
  type: 'select',
  options: [
    { id: '200k', label: '200k', isDefault: true },
    { id: '1m', label: '1M' },
  ],
}
const TIERS: ProviderOptionDescriptor = {
  id: 'serviceTier',
  label: 'Speed',
  type: 'select',
  options: [
    { id: 'default', label: 'Standard', isDefault: true },
    { id: 'fast', label: 'Fast' },
    { id: 'ultrafast', label: 'Ultrafast' },
  ],
}
const MODE: ProviderOptionDescriptor = {
  id: 'mode',
  label: 'Style',
  type: 'select',
  options: ['Short', 'Usual', 'Long'].map((label) => ({
    id: label.toLowerCase(),
    label,
    ...(label === 'Usual' ? { isDefault: true } : {}),
  })),
}
const toggle = (id: string, label: string): ProviderOptionDescriptor => ({
  id,
  label,
  type: 'boolean',
})
const FAST = toggle('fastMode', 'Fast Mode')
const ULTRACODE = toggle('ultracode', 'Ultracode')

const traitsOf = (
  optionDescriptors: ProviderOptionDescriptor[],
  over = {},
) => ({
  instanceId: 'iii',
  model: 'a::m',
  models: [{ slug: 'a::m', name: 'M', capabilities: { optionDescriptors } }],
  modelOptions: undefined,
  onModelOptionsChange: onChange,
  ...over,
})
const onChange = vi.fn()

let look: PickerLookId = 'iii'
let root: Root
let host: HTMLDivElement
function Docked(props: {
  options: ProviderOptionDescriptor[]
  disabled: boolean
}) {
  const searchInputRef = useRef<HTMLInputElement>(null)
  const traits = traitsOf(props.options)
  return (
    <PickerLookContext value={look}>
      <TooltipProvider>
        <DockedModelPicker
          activeInstanceId="iii"
          model="a::m"
          modelLabel="M"
          instanceEntries={[
            providerInstanceEntry(
              BUILT_IN_HARNESS,
              { models: traits.models, state: 'ready' },
              'iii',
            ),
          ]}
          modelOptionsByInstance={new Map([['iii', traits.models]])}
          favorites={[]}
          onToggleFavorite={() => {}}
          onInstanceModelChange={() => {}}
          searchInputRef={searchInputRef}
          optionsDisabled={props.disabled}
          effortColumn={<ComposerEffortColumn traits={traits} />}
          footer={<ComposerPickerFooter traits={traits} />}
        />
      </TooltipProvider>
    </PickerLookContext>
  )
}
const show = (options: ProviderOptionDescriptor[], disabled = false) =>
  act(async () => root.render(<Docked options={options} disabled={disabled} />))
const all = (selector: string) => [
  ...document.querySelectorAll<HTMLElement>(selector),
]
const press = (key: string) =>
  act(async () => {
    document.activeElement?.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })

beforeEach(() => {
  onChange.mockReset()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
})

describe.each(EVERY)('in the look %s', (drawn) => {
  beforeEach(() => {
    look = drawn
  })

  describe('options that can only be looked at', () => {
    it('take no click', async () => {
      await show([EFFORT, CONTEXT, TIERS, ULTRACODE], true)
      const hand = handOf(look, (one) => document.querySelector(one))
      await act(async () => hand.reveal())
      const controls = [
        ...all('[data-model-picker-effort] button'),
        ...all('[role="radio"]:not(input)'),
        hand.toggle('Ultracode', true),
      ]
      expect(controls.length).toBeGreaterThan(6)
      for (const control of controls) {
        expect(
          control.matches(':disabled, [aria-disabled="true"]'),
          control.textContent ?? '',
        ).toBe(true)
        await act(async () => control.click())
      }
      expect(onChange).not.toHaveBeenCalled()
    })

    it('close a menu that was open', async () => {
      await show([EFFORT, MODE])
      const row = all('[aria-label="Style: Usual"]')[0]
      if (handOf(look, () => null).hasNoMenus)
        return expect(row).toBeUndefined()
      await act(async () => row?.click())
      expect(all('[role="menuitemradio"]').length).toBe(3)
      await show([EFFORT, MODE], true)
      expect(row?.getAttribute('aria-expanded')).toBe('false')
      // Not again by itself once a turn has ended.
      await show([EFFORT, MODE])
      expect(row?.getAttribute('aria-expanded')).toBe('false')
    })
  })

  it('leave Fast Mode a place when a model lists both', async () => {
    await show([TIERS, FAST])
    const hand = handOf(look, (one) => document.querySelector(one))
    await act(async () =>
      (hand.columnHasSpeed
        ? hand.fast('Fast Mode')
        : hand.toggle('Fast Mode', true)
      ).click(),
    )
    expect(onChange).toHaveBeenLastCalledWith(
      expect.arrayContaining([{ id: 'fastMode', value: true }]),
      'fastMode',
    )
    // And the speeds are there too.
    expect(document.body.textContent).toContain('Standard')
  })
})

describe('the speeds of T3 Code’s look', () => {
  it('are one tab stop, and the arrows go round them', async () => {
    look = 't3'
    await show([TIERS])
    const speeds = all('[aria-label="Speed"] [role="radio"]')
    expect(speeds.map((one) => one.tabIndex)).toEqual([0, -1, -1])
    speeds[0]?.focus()
    await press('ArrowRight')
    expect(document.activeElement).toBe(speeds[1])
    await press('ArrowLeft')
    await press('ArrowLeft')
    expect(document.activeElement).toBe(speeds[2])
    expect(onChange).not.toHaveBeenCalled()
  })
})

describe('values side by side', () => {
  it('are one stop on the way down, and Left and Right go over them', async () => {
    look = 'iii'
    await show([EFFORT, CONTEXT, FAST])
    const [, high] = all('[data-effort-level]')
    const [small, large] = all('[aria-label="Context window"] [role="radio"]')
    const [standard] = all('[aria-label="Fast Mode"] [role="radio"]')
    high?.focus()
    await press('ArrowDown')
    expect(document.activeElement).toBe(small)
    await press('ArrowRight')
    expect(document.activeElement).toBe(large)
    await press('ArrowDown')
    expect(document.activeElement).toBe(standard)
    // Left of the first is the way back to the models.
    await press('ArrowLeft')
    expect(document.activeElement?.getAttribute('placeholder')).toBe(
      'Search models...',
    )
    expect(onChange).not.toHaveBeenCalled()
  })
})

describe('what a model lists', () => {
  it('counts wherever the reasoning stands in it', () => {
    const ultra = {
      ...EFFORT,
      promptInjectedValues: ['ultrathink'],
    } as ProviderOptionDescriptor
    const list = [CONTEXT, ultra]
    const traits = traitsOf(list, { promptUltrathink: 'prefix' })
    const { primarySelectDescriptor, ultrathinkPromptControlled } =
      getTraitsSectionVisibility(traits as never)
    expect(primarySelectDescriptor?.id).toBe('effort')
    expect(ultrathinkPromptControlled).toBe(true)
    expect(
      getPromptControlledTraits(list, 'Ultrathink: go').primarySelectDescriptor
        ?.id,
    ).toBe('effort')
  })

  it('shows on the button also when it is only a switch', () => {
    const traits = traitsOf([ULTRACODE], {
      modelOptions: [{ id: 'ultracode', value: true }],
    })
    expect(describeComposerEffort(traits, 'label', 'sm').detail).toContain(
      'Ultracode',
    )
    expect(getTraitsSectionVisibility(traitsOf([])).hasAnyControls).toBe(false)
  })

  it('names the faster of two ways to be fast', () => {
    const on = traitsOf([TIERS, FAST], {
      modelOptions: [{ id: 'serviceTier', value: 'fast' }],
    })
    expect(describeComposerEffort(on, 'label', 'sm').detail).toBe('Fast')
    const other = traitsOf([TIERS, FAST], {
      modelOptions: [{ id: 'fastMode', value: true }],
    })
    expect(describeComposerEffort(other, 'label', 'sm').detail).toBe('Fast')
  })

  it('fills the bars from the least, also for a list that starts at the most', () => {
    const list = (...ids: string[]) => ({
      ...EFFORT,
      type: 'select' as const,
      options: ids.map((id) => ({ id, label: id })),
    })
    expect(resolveEffortGlyph(list('max', 'high', 'low'), 'low')?.filled).toBe(
      1,
    )
    expect(resolveEffortGlyph(list('max', 'high', 'low'), 'high')?.filled).toBe(
      2,
    )
    expect(resolveEffortGlyph(list('own-b', 'own-a'), 'own-b')?.filled).toBe(1)
    expect(
      resolveEffortGlyph(list('off', 'high', 'medium', 'low'), 'off')?.filled,
    ).toBe(0)
  })

  it('draws bars for a level the console has never heard of, and a word where bars say nothing', () => {
    const shown = (ids: string[], value: string) => {
      const options = ids.map((id) => ({ id, label: `Level ${id}` }))
      const effort = { ...EFFORT, type: 'select' as const, options }
      const traits = traitsOf([effort], {
        modelOptions: [{ id: 'effort', value }],
      })
      const { suffix, detail } = describeComposerEffort(traits, 'bars', 'sm')
      expect(detail).toBe(`Level ${value}`)
      const button = renderToStaticMarkup(suffix)
      return button.match(/<rect/g)?.length ?? button.replace(/<[^>]*>/g, '')
    }
    expect(shown(['low', 'deep', 'high'], 'deep')).toBe(3)
    expect(shown(['only'], 'only')).toBe('Level only')
    const many = [...'abcdefgh']
    expect(shown(many, 'c')).toBe('Level c')
    expect(shown(many.slice(1), 'c')).toBe(7)
    expect(shown(['low', 'high', 'max'], 'max')).toBe('Level max')
    // Off gets no bar, so High would be a single one.
    const offOrHigh = ['default', 'off', 'high', 'max']
    expect(shown(offOrHigh, 'high')).toBe('Level high')
    expect(shown(offOrHigh, 'off')).toBe('Level off')
    expect(shown(['off', 'low', 'high'], 'off')).toBe(2)
  })

  it('goes on from the level in use when none was chosen', () => {
    const option: ModelOption = {
      id: 'a::m',
      label: 'M',
      optionDescriptors: [
        {
          id: 'effort',
          label: 'Reasoning',
          type: 'select',
          currentValue: 'max',
          options: [
            { id: 'low', label: 'Low', isDefault: true },
            { id: 'high', label: 'High' },
            { id: 'max', label: 'Max' },
          ],
        },
      ],
    }
    expect(nextEffort(option, 'default')).toBe('low')
    expect(nextEffort(option, 'low')).toBe('high')
    const [effort] = option.optionDescriptors ?? []
    if (effort?.type !== 'select') throw new Error('no effort')
    const withDefault = {
      ...effort,
      currentValue: 'high',
      options: [{ id: 'default', label: 'Default' }, ...effort.options],
    }
    expect(
      nextEffort({ ...option, optionDescriptors: [withDefault] }, 'default'),
    ).toBe('max')
  })
})

it('keeps a harness called "favorites" apart from the favorites', () => {
  const entry = providerInstanceEntry(
    { ...BUILT_IN_HARNESS, id: 'favorites' },
    { models: [{ slug: 'a::m', name: 'M' }], state: 'ready' },
    'iii',
  )
  const step = (selected: string) =>
    adjacentModelPickerProvider({
      entries: [entry],
      selected,
      direction: 1,
      disabledInstanceIds: new Set(),
      selectableUnavailableInstanceIds: new Set(),
    })
  expect(step('favorites')).not.toBe('favorites')
  expect(step(step('favorites'))).toBe('favorites')
})

it('scrolls a picker taller than the phone from its footer too, and nothing behind it', () => {
  host.innerHTML =
    '<div id="popup"><div data-model-picker-docked><p id="footer"></p></div></div><p id="behind"></p>'
  const popup = document.getElementById('popup')
  const picker = host.querySelector('[data-model-picker-docked]') as HTMLElement
  const unlock = lockBackgroundScroll(popup)
  const goes = (id: string) =>
    document
      .getElementById(id)
      ?.dispatchEvent(new Event('wheel', { bubbles: true, cancelable: true }))
  expect(goes('footer')).toBe(false)
  Object.defineProperty(picker, 'scrollHeight', { value: 900 })
  Object.defineProperty(picker, 'clientHeight', { value: 500 })
  expect(goes('footer')).toBe(true)
  expect(goes('behind')).toBe(false)
  unlock?.()
  expect(goes('behind')).toBe(true)
})
