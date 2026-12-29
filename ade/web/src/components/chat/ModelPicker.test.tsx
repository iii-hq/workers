// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetHarnessModelsForTests } from '@/hooks/use-harness-models'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { resetHiddenModelsForTests, setModelsHidden } from '@/lib/hidden-models'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { onModelLibraryRequest } from '@/lib/model-library/open'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { loadPinnedModels, savePinnedModels } from '@/lib/pinned-models'
import { loadLastModel } from '@/lib/storage'
import type { ModelOption } from '@/types/chat'
import type { SeveralModels } from './composer/host'
import {
  ModelPicker,
  ModelPickerPanel,
  type ModelPickerProps,
} from './ModelPicker'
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

let host: HTMLDivElement
let root: Root
const onChange = vi.fn()
const onEffort = vi.fn()
const onSpeed = vi.fn()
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
      <TooltipProvider>
        <ModelPicker {...props} showRefresh={false} {...over} />
      </TooltipProvider>,
    ),
  )
const panel = async (
  over: Partial<ModelPickerProps> = {},
  onClose = vi.fn(),
) => {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ModelPickerPanel {...props} onClose={onClose} {...over} />
      </TooltipProvider>,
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
const trigger = () => get('[data-model-picker-trigger]')
const row = (id: string) => `[data-model-option="${id}"]`
const rows = () =>
  [...document.querySelectorAll<HTMLElement>('[data-model-option]')].map(
    (one) => one.dataset.modelOption,
  )
const picked = (id: string) => get(row(id)).getAttribute('aria-selected')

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
    // A fieldset does not turn off this switch: it is no button.
    await click('[role="switch"]')
    expect(onOptions).not.toHaveBeenCalled()
    expect(get('[role="switch"]').getAttribute('aria-disabled')).toBe('true')
    await show(null)
    await click('[role="switch"]')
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
        { ...BUILT_IN_HARNESS, id: 'acp-one', name: 'One', capabilities: own },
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
    expect(get(row(':automatic')).querySelector('[data-model-star]')).toBeNull()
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

  it.each([undefined, { choices: null, onChange: () => {} }])(
    'marks the first match, not the chat’s model further down',
    async (several) => {
      const chat = { value: SOL.id, several }
      await render({ ...chat, openRequest: 0 })
      await render({ ...chat, openRequest: 1, openQuery: 'openai' })
      const [first] = rows()
      expect(first).not.toBe(SOL.id)
      expect(rows()).toContain(SOL.id)
      expect(get(row(first ?? '')).hasAttribute('data-highlighted')).toBe(true)
      await enter()
      expect(onChange).toHaveBeenCalledWith(first, 'default')
    },
  )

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
    expect(document.body.textContent).toContain('Brand new')
    // The agent's own mode has a pill of its own.
    expect(document.body.textContent).not.toContain('Mode')
    const ultracode = () =>
      [...document.querySelectorAll('button')].find(
        (button) => button.textContent === 'Ultracode',
      )
    await act(async () => ultracode()?.click())
    expect(onOptions).toHaveBeenCalledTimes(1)
    const chosen = onOptions.mock.calls[0][0]
    expect(chosen).toEqual([{ id: 'ultracode', value: true }])
    expect(onEffort).not.toHaveBeenCalled()
    await show(chosen)
    expect(ultracode()?.getAttribute('aria-pressed')).toBe('true')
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
    await click('[data-effort-level="High"]')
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
    const fast = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'Fast',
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
          { ...BUILT_IN_HARNESS, id: 'bare', name: 'Bare', capabilities: bare },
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
    await click('[role="switch"]')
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
      entries: [BUILT_IN_HARNESS, { ...BUILT_IN_HARNESS, id: 'x', name: 'X' }],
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

describe('several models at once', () => {
  const several = (choices: SeveralModels['choices'] = null) => ({
    choices,
    onChange: vi.fn<SeveralModels['onChange']>(),
  })
  const LUNA_AND_SOL = [LUNA, SOL].map(({ id }) => ({
    harness: 'iii',
    model: id,
    thinkingLevel: 'default',
  }))
  const click = (id: string, shiftKey: boolean) =>
    act(async () => {
      get(`[data-model-option="${id}"]`).dispatchEvent(
        new MouseEvent('click', { bubbles: true, cancelable: true, shiftKey }),
      )
    })

  it('adds a model with Shift, beside the chat’s own with its level', async () => {
    const host = several()
    await render({ several: host, thinkingLevel: 'high', choice: ONLY_III })
    await act(async () => trigger().click())
    await click(SOL.id, true)
    expect(onChange).not.toHaveBeenCalled()
    expect(host.onChange).toHaveBeenCalledWith([
      expect.objectContaining({ model: LUNA.id, thinkingLevel: 'high' }),
      expect.objectContaining({ model: SOL.id, thinkingLevel: 'default' }),
    ])
  })

  it('goes back to one with a plain click', async () => {
    const host = several(LUNA_AND_SOL)
    await render({ several: host, choice: ONLY_III })
    await act(async () => trigger().click())
    await click(OPUS.id, false)
    expect(host.onChange).toHaveBeenCalledWith(null)
    expect(onChange).toHaveBeenCalledWith(OPUS.id, 'default')
  })

  it('leaves the other one to the chat when its own is taken out', async () => {
    const host = several(LUNA_AND_SOL)
    await render({ several: host, choice: ONLY_III })
    await act(async () => trigger().click())
    await click(LUNA.id, true)
    expect(host.onChange).toHaveBeenCalledWith(null)
    expect(onChange).toHaveBeenCalledWith(SOL.id, 'default')
  })

  it('names them on the button and lists them beside the models', async () => {
    const three = [
      ...LUNA_AND_SOL,
      { harness: 'iii', model: OPUS.id, thinkingLevel: 'default' },
    ]
    three[1] = { ...three[1], thinkingLevel: 'high' }
    await render({ several: several(three), choice: ONLY_III })
    expect(get('[data-model-picker-name]').textContent).toBe(
      'Luna, Sol, 1 more',
    )
    expect(trigger().getAttribute('aria-label')).toContain('Luna, Sol, Opus')
    await act(async () => trigger().click())
    const list = get('[aria-label="Models that are asked"]')
    expect([...list.children].map((row) => row.textContent)).toEqual([
      'LunaDefault',
      'SolHigh',
      'Opus',
    ])
  })

  it('keeps the choice when Right is pressed in the search', async () => {
    const host = several(LUNA_AND_SOL)
    await render({ several: host, choice: ONLY_III })
    await act(async () => trigger().click())
    await act(async () => {
      get('[role="dialog"] input').dispatchEvent(
        new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
      )
    })
    expect(host.onChange).not.toHaveBeenCalled()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('takes Shift as nothing special where only one can be asked', async () => {
    await render({ choice: ONLY_III })
    await act(async () => trigger().click())
    await click(SOL.id, true)
    expect(onChange).toHaveBeenCalledWith(SOL.id, 'default')
  })
})
