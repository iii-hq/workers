// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetHarnessModelsForTests } from '@/hooks/use-harness-models'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { resetHiddenModelsForTests, setModelsHidden } from '@/lib/hidden-models'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { onModelLibraryRequest } from '@/lib/model-library/open'
import { PickerLookContext, type PickerLookId } from '@/lib/model-picker-look'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { loadPinnedModels, savePinnedModels } from '@/lib/pinned-models'
import { loadLastModel } from '@/lib/storage'
import type { ModelOption } from '@/types/chat'
import {
  ModelPicker,
  ModelPickerPanel,
  type ModelPickerProps,
} from './ModelPicker'
import { EVERY, handOf } from './model-picker/looks/hands'
import { loadOpenedParts } from './model-picker/opened-parts'
import type { HarnessChoice } from './model-picker/types'

const mocks = vi.hoisted(() => ({ fetch: vi.fn() }))
vi.mock('@/lib/models-catalog', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/models-catalog')>()),
  fetchHarnessModels: mocks.fetch,
  subscribeHarnessModelChanges: async () => () => {},
}))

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

const provider = (id: string, over = {}): ProviderListEntry => ({
  id,
  display_name: id === 'openai' ? 'OpenAI' : 'Anthropic',
  supports_model_listing: true,
  credential_env_var: 'SOME_KEY',
  configured: true,
  available: true,
  ...over,
})
const PROVIDERS = [provider('openai'), provider('anthropic')]
const EFFORTS = [{ effort: 'low' }, { effort: 'high' }]
const LUNA: ModelOption = {
  id: 'openai::luna',
  label: 'Luna',
  supportsThinking: true,
  reasoningEfforts: EFFORTS,
  speeds: [{ speed: 'fast', description: 'Faster' }],
}
const SOL: ModelOption = { ...LUNA, id: 'openai::sol', label: 'Sol' }
const OPUS: ModelOption = { id: 'anthropic::opus', label: 'Opus' }
const OPTIONS = [LUNA, SOL, OPUS]

const ONLY_III: HarnessChoice = {
  entries: [BUILT_IN_HARNESS],
  reasonFor: () => null,
  note: null,
  onPick: () => ({ asks: false }),
  onOpen: () => {},
}

const WITH_ONE: HarnessChoice = {
  ...ONLY_III,
  entries: [
    BUILT_IN_HARNESS,
    { ...BUILT_IN_HARNESS, id: 'acp-one', name: 'One' },
  ],
  note: 'What it does.',
}

let host: HTMLDivElement
let look: PickerLookId = 'iii'
let root: Root
const onChange = vi.fn()
const onEffort = vi.fn()
const onSpeed = vi.fn()
// Its own test is `opened-parts.test.tsx`.
beforeAll(loadOpenedParts)
beforeEach(() => {
  localStorage.clear()
  savePinnedModels([])
  resetHiddenModelsForTests()
  vi.clearAllMocks()
  onChange.mockReset()
  mocks.fetch.mockReset().mockResolvedValue({ rows: [], providers: [] })
  resetHarnessModelsForTests()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

const props = {
  value: LUNA.id,
  options: OPTIONS,
  providers: PROVIDERS,
  thinkingLevel: 'default',
  onChange,
  onThinkingLevelChange: onEffort,
}
const render = (over: Partial<ModelPickerProps> = {}) =>
  act(async () =>
    root.render(
      <PickerLookContext value={look}>
        <TooltipProvider>
          <ModelPicker {...props} showRefresh={false} {...over} />
        </TooltipProvider>
      </PickerLookContext>,
    ),
  )
const panel = async (
  over: Partial<ModelPickerProps> = {},
  onClose = vi.fn(),
) => {
  await act(async () =>
    root.render(
      <PickerLookContext value={look}>
        <TooltipProvider>
          <ModelPickerPanel {...props} onClose={onClose} {...over} />
        </TooltipProvider>
      </PickerLookContext>,
    ),
  )
  return onClose
}
const get = (selector: string) => {
  const found = document.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`${selector} is missing`)
  return found
}
const click = (selector: string) => act(async () => get(selector).click())
const hand = () => handOf(look, (one) => document.querySelector(one))
const turnOn = async (name: string, on = true) => {
  await act(async () => hand().reveal())
  await act(async () => hand().toggle(name, on).click())
}
const trigger = () => get('[data-model-picker-trigger]')
const row = (id: string) => `[data-model-option="${id}"]`
const rows = () =>
  [...document.querySelectorAll<HTMLElement>('[data-model-option]')].map(
    (one) => one.dataset.modelOption,
  )
const picked = (id: string) => get(row(id)).getAttribute('aria-selected')

describe.each(EVERY)('in the look %s', (drawn) => {
  beforeEach(() => {
    look = drawn
  })

  describe('the button', () => {
    it('names the model, its effort and its harness', async () => {
      await render({ thinkingLevel: 'high' })
      expect(trigger().textContent).toContain('Luna')
      expect(trigger().getAttribute('aria-label')).toMatch(
        /^model: Luna, .*High.*, iii$/,
      )
    })

    it('says what there is to choose while nothing is chosen', async () => {
      await render({ value: null, options: [] })
      expect(trigger().textContent).toBe('No models')
      await render({ value: null, options: [], loading: true })
      expect(trigger().textContent).toBe('Loading…')
      await render({ value: null, placeholder: 'Chat default' })
      expect(trigger().textContent).toBe('Chat default')
    })

    it('names the automatic choice until a model is stored', async () => {
      const automatic = { label: 'Automatic · Luna', onSelect: () => {} }
      await render({ value: null, options: [], loading: true, automatic })
      expect(trigger().textContent).toBe('Automatic · Luna')
      await render({ automatic })
      expect(trigger().textContent).not.toContain('Automatic')
    })

    it('keeps naming a model that is no longer listed', async () => {
      await render({ value: 'openai::gpt-5.5' })
      expect(trigger().textContent).toContain('GPT-5.5')
      expect(trigger().textContent).toContain('Unavailable')
    })
  })

  describe('a pick', () => {
    it('goes to the host with the effort the model starts at', async () => {
      savePinnedModels([{ id: SOL.id, effort: 'low', harness: 'iii' }])
      await panel()
      await click(row(SOL.id))
      expect(onChange).toHaveBeenCalledWith(SOL.id, 'low')
      expect(onEffort).toHaveBeenCalledWith('low')
    })

    it.each([true, false])(
      'waits for a host that asks first (accepted: %s)',
      async (accepted) => {
        let settle: (accepted: boolean) => void = () => {}
        onChange.mockReturnValue(
          new Promise<boolean>((resolve) => {
            settle = resolve
          }),
        )
        const onClose = await panel({ thinkingLevel: 'high' })
        await click(row(OPUS.id))
        expect(onEffort).not.toHaveBeenCalled()
        await act(async () => settle(accepted))
        expect(onEffort).toHaveBeenCalledTimes(accepted ? 1 : 0)
        expect(onClose).toHaveBeenCalledTimes(accepted ? 0 : 1)
      },
    )

    it('of the chat’s own model leaves its effort alone', async () => {
      savePinnedModels([{ id: LUNA.id, effort: 'low', harness: 'iii' }])
      await panel({ thinkingLevel: 'high' })
      await click(row(LUNA.id))
      expect(onChange).not.toHaveBeenCalled()
      expect(onEffort).not.toHaveBeenCalled()
    })

    it('is refused with the reason while the chat is locked', async () => {
      await panel({ lockedReason: 'Wait for the current turn to finish.' })
      await click(row(SOL.id))
      expect(onChange).not.toHaveBeenCalled()
      expect(get('[role="note"]').textContent).toBe(
        'Wait for the current turn to finish.',
      )
      const levels = get('[data-model-picker-effort] fieldset')
      expect((levels as HTMLFieldSetElement).disabled).toBe(true)
    })

    it('leaves every option as it is while the chat is locked', async () => {
      const onOptions = vi.fn()
      const own: ModelOption = {
        id: 'claude::opus',
        label: 'Opus',
        optionDescriptors: [
          {
            id: 'effort',
            label: 'Reasoning',
            type: 'select',
            options: [{ id: 'high', label: 'High', isDefault: true }],
          },
          { id: 'thinking', label: 'Show thinking', type: 'boolean' },
        ],
      }
      const show = (lockedReason: string | null) =>
        panel({
          value: own.id,
          options: [own],
          onModelOptionsChange: onOptions,
          lockedReason,
        })
      await show('No')
      // A fieldset does not turn off T3 Code's switch: it is no button.
      await turnOn('Show thinking')
      expect(onOptions).not.toHaveBeenCalled()
      await show(null)
      await turnOn('Show thinking')
      expect(onOptions).toHaveBeenCalledWith([{ id: 'thinking', value: true }])
    })

    it('says why an agent did not take an option', async () => {
      await panel({ optionsError: 'fast mode needs a paid plan' })
      expect(get('[role="note"] [role="alert"]').textContent).toBe(
        'fast mode needs a paid plan',
      )
    })

    it('is refused for a provider that is not set up, and only for that', async () => {
      await panel({
        providers: [PROVIDERS[0], provider('anthropic', { configured: false })],
      })
      await click(row(OPUS.id))
      expect(onChange).not.toHaveBeenCalled()
      await click(row(SOL.id))
      expect(onChange).toHaveBeenCalledTimes(1)
    })

    it('is refused for a provider that refuses its key', async () => {
      const discovery = {
        outcome: 'billing' as const,
        stale: false,
        checked_at_ms: 1,
      }
      const grok = { id: 'xai::grok-4', label: 'Grok 4' }
      await panel({
        options: [LUNA, grok],
        providers: [PROVIDERS[0], provider('xai', { discovery })],
      })
      await click(row(grok.id))
      expect(onChange).not.toHaveBeenCalled()
    })

    it('in another harness is the host’s to make, with its reason to refuse', async () => {
      const onPick = vi.fn(() => ({ asks: true }))
      const own = { ...BUILT_IN_HARNESS.capabilities, model: false }
      const choice: HarnessChoice = {
        entries: [
          BUILT_IN_HARNESS,
          {
            ...BUILT_IN_HARNESS,
            id: 'acp-one',
            name: 'One',
            capabilities: own,
          },
        ],
        reasonFor: () => null,
        note: null,
        onPick,
        onOpen: () => {},
      }
      const onClose = await panel({ choice })
      await click('[data-model-picker-sidebar] button[aria-label^="One"]')
      await click(row(':own'))
      expect(onPick).toHaveBeenCalledWith(choice.entries[1], null, 'default')
      expect(onChange).not.toHaveBeenCalled()
      expect(onClose).toHaveBeenCalled()
    })

    it('stays open after a pick that asks nothing, and closes once a question comes after all', async () => {
      mocks.fetch.mockResolvedValue({
        rows: [{ id: 'opus', provider: 'one', display_name: 'Opus' }],
        providers: [],
      })
      const choice = { ...WITH_ONE, interruptions: 0 }
      const onClose = await panel({ choice })
      await click('[data-model-picker-sidebar] button[aria-label^="One"]')
      await click(row('one::opus'))
      expect(onClose).not.toHaveBeenCalled()
      const after = await panel({ choice: { ...choice, interruptions: 1 } })
      expect(after).toHaveBeenCalledOnce()
    })

    describe('while a profile fixes the chat’s model', () => {
      const lockedReason = 'The profile sets the model.'
      const pick = async (over: Partial<ModelPickerProps>) => {
        mocks.fetch.mockResolvedValue({
          rows: [{ id: 'opus', provider: 'one', display_name: 'Opus' }],
          providers: [],
        })
        await panel({ lockedReason, ...over })
        await click(row(SOL.id))
        expect(onChange).not.toHaveBeenCalled()
        await click('[data-model-picker-sidebar] button[aria-label^="One"]')
        await click(row('one::opus'))
      }

      it('still goes to another harness that takes the chat over', async () => {
        const onPick = vi.fn(() => ({ asks: false }))
        await pick({
          choice: { ...WITH_ONE, lockEndsWithHarness: true, onPick },
        })
        expect(onPick).toHaveBeenCalledOnce()
        // It says both: why the own models are fixed, and what a pick does.
        const note = get('[role="note"]').textContent
        expect(note).toContain(lockedReason)
        expect(note).toContain('What it does.')
      })

      it.each([
        ['while a turn runs', { lockEndsWithHarness: true }, 'Wait.'],
        ['where the lock holds for all', {}, null],
      ])('goes nowhere %s', async (_when, more, pausedReason) => {
        const onPick = vi.fn(() => ({ asks: false }))
        await pick({ choice: { ...WITH_ONE, ...more, onPick }, pausedReason })
        expect(onPick).not.toHaveBeenCalled()
      })
    })
  })

  describe('the last line', () => {
    const settings = () =>
      [...document.querySelectorAll('button')].find((one) =>
        one.textContent?.includes('Provider settings'),
      )

    it('says who serves the model, and its settings close the picker', async () => {
      const asked = vi.fn()
      const stop = onModelLibraryRequest(asked)
      await render({ triggerAppearance: 'subtle' })
      expect(document.querySelector('[data-model-details-trigger]')).toBeNull()
      await act(async () => trigger().click())
      expect(get('[data-model-details-trigger]').textContent).toContain(
        'OpenAI',
      )
      await click('[data-model-details-trigger]')
      await act(async () => settings()?.click())
      expect(asked).toHaveBeenCalledOnce()
      expect(trigger().getAttribute('aria-expanded')).toBe('false')
      stop()
    })

    it('is in a phone’s sheet too, and closes that', async () => {
      const onClose = await panel()
      await click('[data-model-details-trigger]')
      await act(async () => settings()?.click())
      expect(onClose).toHaveBeenCalledOnce()
    })

    it('is not in a form that stores a model', async () => {
      await render()
      await act(async () => trigger().click())
      expect(document.querySelector('[data-model-details-trigger]')).toBeNull()
    })
  })

  describe('the automatic choice', () => {
    const automatic = { label: 'Automatic · Luna', onSelect: vi.fn() }

    it('leads the list, and is chosen only while no model is stored', async () => {
      await panel({ value: null, automatic })
      expect(rows()[0]).toBe(':automatic')
      expect(picked(':automatic')).toBe('true')
      await click(row(':automatic'))
      expect(automatic.onSelect).toHaveBeenCalledTimes(1)
      await panel({ value: 'openai::gone', automatic })
      expect(picked(':automatic')).toBe('false')
    })

    it('has no star', async () => {
      await panel({ value: null, automatic })
      expect(
        get(row(':automatic')).querySelector('[data-model-star]'),
      ).toBeNull()
    })
  })

  describe('opened by a request', () => {
    beforeEach(() => {
      // jsdom lays nothing out, and a picker the CSS hides doesn't open.
      vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([
        {},
      ] as unknown as DOMRectList)
    })
    afterEach(() => vi.restoreAllMocks())
    const search = () => get('[role="dialog"] input') as HTMLInputElement
    const enter = () =>
      act(async () => {
        search().dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
        )
      })

    it('searches for its words, and takes the first match on Enter', async () => {
      await render({ openRequest: 0 })
      await render({ openRequest: 1, openQuery: 'opus' })
      expect(search().value).toBe('opus')
      expect(rows()).toEqual([OPUS.id])
      expect(get(row(OPUS.id)).hasAttribute('data-highlighted')).toBe(true)
      // Another one while it is open starts over, with the focus in its search.
      await render({ openRequest: 2, openQuery: 'sol' })
      expect(search().value).toBe('sol')
      expect(document.activeElement).toBe(search())
      await enter()
      expect(onChange).toHaveBeenCalledWith(SOL.id, 'default')
    })

    it('marks the first match, not the chat’s model further down', async () => {
      await render({ value: SOL.id, openRequest: 0 })
      await render({ value: SOL.id, openRequest: 1, openQuery: 'openai' })
      const [first] = rows()
      expect(first).not.toBe(SOL.id)
      expect(rows()).toContain(SOL.id)
      expect(get(row(first ?? '')).hasAttribute('data-highlighted')).toBe(true)
      await enter()
      expect(onChange).toHaveBeenCalledWith(first, 'default')
    })

    it('opens on the list without words, and says when nothing matches', async () => {
      await render({ openRequest: 0 })
      await render({ openRequest: 1, openQuery: 'no such model' })
      expect(document.body.textContent).toContain('No models found')
      await render({ openRequest: 2 })
      expect(search().value).toBe('')
      expect(rows()).toHaveLength(OPTIONS.length)
    })

    it('forgets the words for the next opening by hand', async () => {
      await render({ openRequest: 0 })
      await render({ openRequest: 1, openQuery: 'opus' })
      await act(async () => trigger().click())
      await act(async () => trigger().click())
      expect(search().value).toBe('')
    })

    it('starts afresh, whatever was typed before it was closed', async () => {
      await render({ openRequest: 0 })
      await act(async () => trigger().click())
      await act(async () => {
        Object.getOwnPropertyDescriptor(
          HTMLInputElement.prototype,
          'value',
        )?.set?.call(search(), 'opus')
        search().dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(rows()).toEqual([OPUS.id])
      await act(async () => trigger().click())
      await render({ openRequest: 1 })
      expect(search().value).toBe('')
      expect(rows()).toHaveLength(OPTIONS.length)
    })

    it('opens only the one of two pickers that is seen', async () => {
      vi.mocked(Element.prototype.getClientRects).mockImplementation(function (
        this: Element,
      ) {
        return (this.closest('[hidden]') ? [] : [{}]) as unknown as DOMRectList
      })
      const both = (openRequest: number) =>
        act(async () =>
          root.render(
            <TooltipProvider>
              <div hidden>
                <ModelPicker {...props} openRequest={openRequest} />
              </div>
              <ModelPicker {...props} openRequest={openRequest} />
            </TooltipProvider>,
          ),
        )
      await both(0)
      await both(1)
      expect(document.querySelectorAll('[role="dialog"]')).toHaveLength(1)
      expect(
        [
          ...document.querySelectorAll<HTMLElement>(
            '[data-model-picker-trigger]',
          ),
        ].map((one) => one.getAttribute('aria-expanded')),
      ).toEqual(['false', 'true'])
    })

    it('opens to look while a turn runs', async () => {
      const pausedReason = 'Wait for the current turn to finish.'
      await render({ openRequest: 0, pausedReason })
      await render({ openRequest: 1, openQuery: 'sol', pausedReason })
      await enter()
      expect(onChange).not.toHaveBeenCalled()
      expect(get('[role="note"]').textContent).toContain(pausedReason)
    })
  })

  describe('iii without models', () => {
    const asked = vi.fn()
    let off = () => {}
    beforeEach(() => {
      asked.mockReset()
      off = onModelLibraryRequest(asked)
    })
    afterEach(() => off())
    const open = async (providers: ProviderListEntry[]) => {
      await render({ value: null, options: [], providers, choice: ONLY_III })
      await act(async () => trigger().click())
      await click('[data-provider-setup] button')
    }

    it('leads to the providers that are there, else to adding one', async () => {
      await open([provider('openai', { configured: false })])
      expect(asked).toHaveBeenLastCalledWith({ view: 'library' })
      await open([])
      expect(asked).toHaveBeenLastCalledWith({ view: 'add-provider' })
    })
  })

  describe('hidden models', () => {
    it('are not listed, but the chat’s own stays', async () => {
      setModelsHidden('iii', [LUNA.id, SOL.id], true)
      await panel()
      expect(rows()).toEqual([LUNA.id, OPUS.id])
      await act(async () => setModelsHidden('iii', [SOL.id], false))
      expect(rows()).toEqual([LUNA.id, SOL.id, OPUS.id])
    })

    it('belong to one harness', async () => {
      setModelsHidden('claude-code', [SOL.id], true)
      await panel()
      expect(rows()).toContain(SOL.id)
    })
  })

  describe('a star', () => {
    it('picks nothing and leaves the last model alone', async () => {
      await panel()
      await click(`${row(SOL.id)} [data-model-star]`)
      expect(loadPinnedModels().map(({ id }) => id)).toEqual([SOL.id])
      expect(onChange).not.toHaveBeenCalled()
      expect(localStorage.getItem('iii-chat-last-model')).toBeNull()
      // Nothing was started yet: the first favorite is where a new chat begins.
      expect(loadLastModel()).toBe(SOL.id)
      await click(`${row(SOL.id)} [data-model-star="on"]`)
      expect(loadPinnedModels()).toEqual([])
    })

    it('belongs to the harness the picker is in', async () => {
      await panel({ harness: 'claude-code' })
      await click(`${row(SOL.id)} [data-model-star]`)
      expect(loadPinnedModels()).toEqual([
        { id: SOL.id, effort: 'default', harness: 'claude-code' },
      ])
    })
  })

  describe('effort and speed', () => {
    it('shows neither for a field that stores only a model', async () => {
      await panel({ showReasoningEffort: false, onSpeedChange: onSpeed })
      expect(document.querySelector('[data-model-picker-effort]')).toBeNull()
    })

    it('shows every option of the model, and keeps the ones without a field', async () => {
      const onOptions = vi.fn()
      const opus: ModelOption = {
        id: 'claude::opus',
        label: 'Opus',
        optionDescriptors: [
          {
            id: 'effort',
            label: 'Reasoning',
            type: 'select',
            role: 'reasoning',
            options: [
              { id: 'high', label: 'High', isDefault: true },
              { id: 'max', label: 'Max' },
            ],
          },
          { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
          { id: 'brandNew', label: 'Brand new', type: 'boolean' },
          {
            id: 'permission',
            label: 'Mode',
            type: 'select',
            role: 'mode',
            options: [{ id: 'plan', label: 'Plan' }],
          },
        ],
      }
      const show = (modelOptions?: ModelPickerProps['modelOptions']) =>
        panel({
          value: opus.id,
          options: [opus],
          thinkingLevel: 'max',
          modelOptions,
          onModelOptionsChange: onOptions,
        })
      await show()
      await act(async () => hand().reveal())
      expect(document.body.textContent).toContain('Brand new')
      // The agent's own mode has a pill of its own.
      expect(document.querySelector('[aria-label^="Mode:"]')).toBeNull()
      await turnOn('Ultracode')
      expect(onOptions).toHaveBeenCalledTimes(1)
      const chosen = onOptions.mock.calls[0][0]
      expect(chosen).toEqual([{ id: 'ultracode', value: true }])
      expect(onEffort).not.toHaveBeenCalled()
      await show(chosen)
      // It says so now: another press turns it off.
      onOptions.mockClear()
      await turnOn('Ultracode', false)
      expect(onOptions).toHaveBeenCalledWith([
        { id: 'ultracode', value: false },
      ])
    })

    it('changes nothing but what was clicked', async () => {
      const plain: ModelOption = { id: 'openai::plain', label: 'Plain' }
      // The chat is on Fast; this model has no speeds, the next one no effort.
      await panel({
        value: SOL.id,
        options: [{ ...SOL, speeds: undefined }, plain],
        speed: 'fast',
        onSpeedChange: onSpeed,
      })
      await act(async () => hand().level('High').click())
      expect(onEffort).toHaveBeenCalledWith('high')
      expect(onSpeed).not.toHaveBeenCalled()
      onEffort.mockClear()
      await panel({
        value: plain.id,
        options: [{ ...plain, speeds: [{ speed: 'fast' }] }],
        thinkingLevel: 'high',
        speed: 'standard',
        onSpeedChange: onSpeed,
      })
      const fast = [
        ...document.querySelectorAll<HTMLElement>('button, [role="switch"]'),
      ].find(
        (one) => one.textContent === 'Fast' || one.ariaLabel?.includes('Fast'),
      )
      await act(async () => fast?.click())
      expect(onSpeed).toHaveBeenCalledWith('fast')
      expect(onEffort).not.toHaveBeenCalled()
    })

    it('takes the effort of a favorite along from a harness without any', async () => {
      const onPick = vi.fn(() => ({ asks: false }))
      savePinnedModels([{ id: SOL.id, effort: 'high', harness: 'x' }])
      const bare = { ...BUILT_IN_HARNESS.capabilities, effort: false }
      const other = { ...BUILT_IN_HARNESS, id: 'x', name: 'X' }
      mocks.fetch.mockResolvedValue({
        providers: [],
        rows: [
          {
            id: 'sol',
            provider: 'openai',
            display_name: 'Sol',
            reasoning_efforts: EFFORTS,
          },
        ],
      })
      await panel({
        value: null,
        options: [],
        harness: 'bare',
        takesEffort: false,
        choice: {
          entries: [
            {
              ...BUILT_IN_HARNESS,
              id: 'bare',
              name: 'Bare',
              capabilities: bare,
            },
            other,
          ],
          reasonFor: () => null,
          note: null,
          onPick,
          onOpen: () => {},
        },
      })
      await click('[data-model-picker-sidebar] button[aria-label^="X"]')
      await click(row(SOL.id))
      expect(onPick).toHaveBeenCalledWith(other, SOL.id, 'high')
    })

    it('writes the option that was clicked, and no other one', async () => {
      const onOptions = vi.fn()
      await panel({
        value: 'a::one',
        options: [
          {
            id: 'a::one',
            label: 'One',
            optionDescriptors: [
              {
                id: 'effort',
                label: 'Reasoning',
                type: 'select',
                options: [{ id: 'high', label: 'High', isDefault: true }],
              },
              // Shows nothing until it is chosen.
              {
                id: 'variant',
                label: 'Variant',
                type: 'select',
                options: [{ id: 'mid', label: 'Mid', isDefault: true }],
                currentValue: 'mid',
              },
              { id: 'thinking', label: 'Show thinking', type: 'boolean' },
            ],
          },
        ],
        onModelOptionsChange: onOptions,
      })
      await turnOn('Show thinking')
      expect(onOptions).toHaveBeenCalledWith([{ id: 'thinking', value: true }])
      expect(onEffort).not.toHaveBeenCalled()
    })

    it('opens a page of the phone’s sheet without closing the sheet', async () => {
      const onAddProvider = vi.fn()
      const onClose = await panel({
        value: null,
        options: [],
        onAddProvider,
        choice: {
          entries: [BUILT_IN_HARNESS],
          reasonFor: () => null,
          note: null,
          onPick: () => ({ asks: false }),
          onOpen: () => {},
        },
      })
      await click('[data-provider-setup="iii"] button')
      expect(onAddProvider).toHaveBeenCalledTimes(1)
      expect(onClose).not.toHaveBeenCalled()
    })

    it('says what a pick elsewhere does only when the chat can move', async () => {
      const choice = (reason: string | null): HarnessChoice => ({
        entries: [
          BUILT_IN_HARNESS,
          { ...BUILT_IN_HARNESS, id: 'x', name: 'X' },
        ],
        reasonFor: () => reason,
        note: 'You are asked first.',
        onPick: () => ({ asks: true }),
        onOpen: () => {},
      })
      await panel({ choice: choice(null) })
      expect(get('[role="note"]').textContent).toBe('You are asked first.')
      // One that names no models of its own takes a chat over as well.
      const own = choice(null)
      own.entries[1] = {
        ...own.entries[1],
        capabilities: { ...BUILT_IN_HARNESS.capabilities, model: false },
      }
      await panel({ choice: own })
      expect(get('[role="note"]').textContent).toBe('You are asked first.')
      await panel({ choice: choice('This chat can’t switch yet') })
      expect(document.querySelector('[role="note"]')).toBeNull()
    })

    it('hears ⌘⇧E in the open popup, which is outside the composer’s pane', async () => {
      await render({ speed: 'standard', onSpeedChange: onSpeed })
      await act(async () => trigger().click())
      const mac = shortcutPlatform() === 'mac'
      const chord = { key: 'E', code: 'KeyE', shiftKey: true, bubbles: true }
      const press = () =>
        act(async () => {
          get('[role="dialog"] input').dispatchEvent(
            new KeyboardEvent('keydown', {
              ...chord,
              metaKey: mac,
              ctrlKey: !mac,
            }),
          )
        })
      await press()
      expect(onSpeed).toHaveBeenCalledWith('fast')
      await render({
        speed: 'standard',
        onSpeedChange: onSpeed,
        lockedReason: 'No',
      })
      await press()
      expect(onSpeed).toHaveBeenCalledTimes(1)
    })
  })
})
