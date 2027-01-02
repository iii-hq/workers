// @vitest-environment jsdom
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS, type HarnessEntry } from '@/lib/harnesses'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { PickerLookContext, type PickerLookId } from '@/lib/model-picker-look'
import { providerInstanceEntry } from './lib/instances'
import type { ModelPick, ModelPickerContentProps } from './lib/picker-props'
import { EVERY, handOf } from './looks/hands'
import { ModelPickerContent } from './ModelPickerContent'
import type { ModelEsque } from './providerIconUtils'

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

const model = (slug: string, name: string, over = {}): ModelEsque => ({
  slug,
  name,
  ...over,
})
const III = [
  model('openai::luna', 'GPT-6 Luna'),
  model('openai::astra', 'GPT-6.3 Astra'),
  model('openai::relic', 'GPT-4', { isLegacy: true }),
]
const CODEX = [
  model('codex::astra', 'GPT-6.3 Astra'),
  model('codex::sol', 'GPT-6.2 Sol'),
]
const harness = (
  id: string,
  name: string,
  over: Partial<HarnessEntry> = {},
) => ({
  ...BUILT_IN_HARNESS,
  id,
  name,
  ...over,
})
const entries = [
  providerInstanceEntry(
    harness('iii', 'iii'),
    { models: III, state: 'ready' },
    'iii',
  ),
  providerInstanceEntry(
    harness('acp-codex', 'Codex'),
    { models: CODEX, state: 'ready' },
    'iii',
  ),
  providerInstanceEntry(
    harness('acp-grok', 'Grok', { state: 'sign_in', detail: 'Sign in first' }),
    { models: [], state: 'ready' },
    'iii',
  ),
]
const optionsOf = (list = entries) =>
  new Map(list.map((entry) => [entry.instanceId, entry.models]))

let look: PickerLookId = 'iii'
let root: Root
let host: HTMLDivElement
const onPick = vi.fn()
const onStar = vi.fn()
const onClose = vi.fn()
const onFocusEffort = vi.fn()
const onSetup = vi.fn()
const searchRef = createRef<HTMLInputElement>()

const open = (over: Partial<ModelPickerContentProps> = {}) =>
  act(async () =>
    root.render(
      <PickerLookContext value={look}>
        <TooltipProvider>
          <ModelPickerContent
            activeInstanceId="iii"
            model="openai::luna"
            instanceEntries={entries}
            modelOptionsByInstance={optionsOf()}
            favorites={[]}
            onToggleFavorite={onStar}
            onInstanceModelChange={onPick}
            onRequestClose={onClose}
            onFocusEffort={onFocusEffort}
            onOpenProviderSetup={onSetup}
            searchInputRef={searchRef}
            docked
            {...over}
          />
        </TooltipProvider>
      </PickerLookContext>,
    ),
  )
const hand = () => handOf(look, (one) => host.querySelector(one))
const words = () => hand().rows
const hasTab = () => hand().list?.starred !== null
const rows = () =>
  [...host.querySelectorAll('[data-slot="combobox-item"]')].map(
    (row) => row.getAttribute('data-model-option') ?? row.textContent,
  )
const get = (selector: string) => {
  const found = host.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`${selector} is missing`)
  return found
}
const click = (selector: string) => act(async () => get(selector).click())
const tab = (label: string) =>
  click(`[data-model-picker-sidebar] button[aria-label^="${label}"]`)
const search = () => {
  if (!searchRef.current) throw new Error('no search')
  return searchRef.current
}
const type = (text: string) =>
  act(async () => {
    search().focus()
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(search(), text)
    search().dispatchEvent(new Event('input', { bubbles: true }))
  })
const press = (key: string, over: KeyboardEventInit = {}) =>
  act(async () => {
    const target = document.activeElement ?? search()
    target.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        bubbles: true,
        cancelable: true,
        ...over,
      }),
    )
  })
const favorite = (instanceId: string, slug: string): ModelPick => ({
  instanceId,
  model: slug,
})

beforeEach(() => {
  vi.clearAllMocks()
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

  describe('the tabs', () => {
    it('opens on the chat’s harness, and on the favorites once one can be picked', async () => {
      await open()
      expect(rows()).toEqual([
        'openai::luna',
        'openai::astra',
        words().older(false),
      ])
      await act(async () => root.unmount())
      root = createRoot(host)
      await open({ favorites: [favorite('acp-codex', 'codex::sol')] })
      // A look without a tab for them has them first in their harness.
      expect(rows()[0]).toBe(hasTab() ? 'codex::sol' : 'openai::luna')
    })

    it('looking at another harness picks nothing, its model does', async () => {
      await open()
      await tab('Codex')
      expect(rows()).toEqual(['codex::astra', 'codex::sol'])
      expect(onPick).not.toHaveBeenCalled()
      await click('[data-model-option="codex::sol"]')
      expect(onPick).toHaveBeenCalledWith('acp-codex', 'codex::sol')
    })

    it('leads to what a signed-out harness needs', async () => {
      await open()
      await tab('Grok')
      expect(get('[data-provider-setup]').textContent).toContain(
        'Sign in first',
      )
      await click('[data-provider-setup] button')
      // Whoever opens it closes the picker, where that is needed.
      expect(onClose).not.toHaveBeenCalled()
      expect(onSetup).toHaveBeenCalledWith('acp-grok')
    })

    it('keeps a harness the chat can’t go to shut, and says why', async () => {
      await open({
        favorites: [favorite('acp-codex', 'codex::sol')],
        getInstanceDisabledReason: (entry) =>
          entry.instanceId === 'acp-codex'
            ? 'This chat can’t switch yet'
            : null,
      })
      expect(rows()[0]).toBe('openai::luna')
      const codex = get('[aria-label="Codex: This chat can’t switch yet"]')
      await act(async () => codex.click())
      expect(rows()[0]).toBe('openai::luna')
      await type('sol')
      expect(rows()).toEqual([])
    })

    it('says that a list is still being read, instead of that there is none', async () => {
      await open({
        modelOptionsByInstance: new Map([['iii', III]]),
        loadingInstanceIds: new Set(['acp-codex']),
      })
      await tab('Codex')
      expect(host.textContent).toContain('Loading models…')
    })
  })

  describe('the rows', () => {
    it('puts starred models first and keeps an older one that is starred', async () => {
      await open({
        favorites: [favorite('iii', 'openai::relic')],
        getInstanceDisabledReason: (entry) =>
          entry.instanceId === 'iii' ? null : 'no',
      })
      expect(rows()).toEqual(['openai::relic', 'openai::luna', 'openai::astra'])
    })

    it('folds older models away, open from the start for a chat on one', async () => {
      await open()
      const fold = [
        ...host.querySelectorAll<HTMLElement>('[role="option"]'),
      ].at(-1)
      await act(async () => fold?.click())
      expect(rows()).toContain('openai::relic')
      await act(async () => root.unmount())
      root = createRoot(host)
      await open({ model: 'openai::relic' })
      expect(rows().slice(-2)).toEqual(['openai::relic', words().older(true)])
    })

    it('stars without picking', async () => {
      await open()
      await click('[data-model-option="openai::astra"] [data-model-star]')
      expect(onStar).toHaveBeenCalledWith('iii', 'openai::astra')
      expect(onPick).not.toHaveBeenCalled()
    })

    it('lists backends under headings, the chat’s open, one that is away with its reason', async () => {
      const iii = providerInstanceEntry(
        harness('iii', 'iii'),
        {
          models: [
            model('a::1', 'One', { subProvider: 'Acme' }),
            model('b::1', 'Two', { subProvider: 'Borealis' }),
          ],
          state: 'ready',
          subProviders: [
            { name: 'Acme' },
            { name: 'Borealis' },
            { name: 'Dune', unavailableReason: 'No key yet' },
          ],
        },
        'iii',
      )
      await open({
        model: 'a::1',
        instanceEntries: [iii],
        modelOptionsByInstance: optionsOf([iii]),
      })
      expect(rows()).toEqual([
        words().section('Acme', 1),
        'a::1',
        words().section('Borealis', 1),
        words().away('Dune', 'No key yet'),
      ])
      // The heading says it already. A search has no headings, so there it stands
      // under the name.
      const providers = () =>
        [...host.querySelectorAll('[data-model-provider]')].map(
          (one) => one.textContent,
        )
      expect(providers()).toEqual([])
      await type('one')
      expect(rows()).toEqual(['a::1'])
      expect(providers()).toEqual(['Acme'])
    })

    const many = Array.from({ length: 2000 }, (_, n) =>
      model(`m::${n}`, `Model ${n}`),
    )
    const allOf = (list = many) =>
      act(async () => {
        const row = [
          ...host.querySelectorAll<HTMLElement>('[role="option"]'),
        ].find((one) => one.textContent === words().all(list.length))
        if (!row) throw new Error('no way to all of them')
        row.click()
      })

    it('starts a long list with the starred models, then the ones used last', async () => {
      await open({
        model: 'm::40',
        modelOptionsByInstance: new Map([['iii', many]]),
        favorites: [favorite('iii', 'm::900')],
        usedLast: [
          favorite('acp-codex', 'codex::sol'),
          favorite('iii', 'm::70'),
          favorite('iii', 'm::gone'),
          favorite('iii', 'm::900'),
        ],
      })
      // It opens on the starred ones.
      await tab('iii')
      const order = ['m::900', 'm::40', 'm::70', 'm::1999']
      order.push('m::0', 'm::1', 'm::2', 'm::3', 'm::4')
      const { first = 0 } = hand().list ?? {}
      const top = [...order.slice(0, first), words().all(2000)]
      expect(rows()).toEqual(top)
      // The others come under them, each once, and nothing above moves.
      await allOf()
      expect(rows().slice(0, first + 2)).toEqual([...top, order[first]])
      await allOf()
      expect(rows()).toEqual(top)
      // A search goes over all of them.
      await type('model 1234')
      expect(rows()).toEqual(['m::1234'])
    })

    it('keeps its rows in place after a pick, until the list is folded again', async () => {
      const list = many.slice(0, 40)
      const over = { modelOptionsByInstance: new Map([['iii', list]]) }
      await open({ ...over, model: 'm::0' })
      await allOf(list)
      const before = rows()
      await open({ ...over, model: 'm::30' })
      expect(rows()).toEqual(before)
      await allOf(list)
      expect(rows()[0]).toBe('m::30')
    })

    it('has the model just picked among the first once the search is cleared', async () => {
      const over = { modelOptionsByInstance: new Map([['iii', many]]) }
      await open({ ...over, model: 'm::0' })
      await type('model 1234')
      await open({ ...over, model: 'm::1234' })
      await type('')
      expect(rows()[0]).toBe('m::1234')
    })

    it('fills the first places with models that can be picked', async () => {
      await open({
        model: 'm::0',
        modelOptionsByInstance: new Map([['iii', many]]),
        getModelDisabledReason: (_, slug) =>
          Number(slug.slice(3)) < 1990 ? 'No key yet' : null,
      })
      // One that can't be picked is in its tooltip's hands, and no row of `rows`.
      const first = [...host.querySelectorAll('[data-model-option]')]
        .slice(0, 3)
        .map((row) => row.getAttribute('data-model-option'))
      expect(first).toEqual(['m::0', 'm::1999', 'm::1990'])
    })

    it('draws a long list in part only', async () => {
      await open({ modelOptionsByInstance: new Map([['iii', many]]) })
      await allOf()
      expect(rows().length).toBeGreaterThan(5)
      expect(rows().length).toBeLessThan(100)
    })
  })

  describe('search and keys', () => {
    it('searches every harness, also by its name', async () => {
      await open()
      await type('codex')
      expect(rows()).toEqual(['codex::astra', 'codex::sol'])
      // None is open: it goes over all of them.
      expect(
        host.querySelector('[data-model-picker-sidebar] [aria-pressed="true"]'),
      ).toBeNull()
      await press('Enter')
      expect(onPick).toHaveBeenCalledWith('acp-codex', 'codex::astra')
    })

    it('takes no model nobody chose for Enter right after opening', async () => {
      await open({ favorites: [favorite('acp-codex', 'codex::sol')] })
      act(() => search().focus())
      await press('Enter')
      // Where the list opens on the chat's own model, that is the one marked.
      if (hasTab()) expect(onPick).not.toHaveBeenCalled()
      else expect(onPick).toHaveBeenCalledExactlyOnceWith('iii', 'openai::luna')
    })

    it('picks by number, over the rows that can be picked', async () => {
      await open({
        getModelDisabledReason: (_, slug) =>
          slug === 'openai::luna' ? 'No key' : null,
      })
      act(() => search().focus())
      await press('1', { ctrlKey: true })
      expect(onPick).toHaveBeenCalledWith('iii', 'openai::astra')
      await click('[data-model-option="openai::luna"]')
      expect(onPick).toHaveBeenCalledTimes(1)
      await press('2', { ctrlKey: true, repeat: true })
      expect(onPick).toHaveBeenCalledTimes(1)
    })

    it('goes left to the rail, right to the effort, and by shortcut to the next harness', async () => {
      await open()
      act(() => search().focus())
      await press('ArrowLeft')
      expect(document.activeElement?.getAttribute('aria-label')).toBe('iii')
      act(() => search().focus())
      await press('ArrowRight')
      expect(onFocusEffort).toHaveBeenCalled()
      await press('ArrowDown', { ctrlKey: true, shiftKey: true })
      expect(rows()).toEqual(['codex::astra', 'codex::sol'])
    })

    it('leaves the keys of an input method alone', async () => {
      await open()
      await type('astra')
      await press('Enter', { isComposing: true })
      await press('Escape', { isComposing: true })
      expect(onPick).not.toHaveBeenCalled()
      expect(onClose).not.toHaveBeenCalled()
      await press('Escape')
      expect(onClose).toHaveBeenCalled()
    })
    it('keeps typed keys to itself, but not the palette’s', async () => {
      await open()
      const heard = vi.fn()
      document.addEventListener('keydown', heard)
      search().focus()
      await press('k')
      expect(heard).not.toHaveBeenCalled()
      const mac = shortcutPlatform() === 'mac'
      await press('k', { metaKey: mac, ctrlKey: !mac })
      expect(heard).toHaveBeenCalledTimes(1)
      get('[data-model-star]').focus()
      await press('k')
      expect(heard).toHaveBeenCalledTimes(1)
      await press('k', { metaKey: mac, ctrlKey: !mac })
      expect(heard).toHaveBeenCalledTimes(2)
      document.removeEventListener('keydown', heard)
    })
  })
})

describe.each(EVERY)('on a touch screen, in the look %s', (drawn) => {
  beforeEach(() => {
    look = drawn
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query.includes('coarse'),
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
  })
  afterEach(() => vi.stubGlobal('matchMedia', undefined))
  const codex = () =>
    get('[data-model-picker-sidebar] button[aria-label^="Codex"]')
  /** As the browser does: the event first, then the click it stands for. */
  const choose = (event: Event) =>
    act(async () => {
      codex().focus()
      codex().dispatchEvent(event)
      codex().click()
      await new Promise((done) => requestAnimationFrame(() => done(null)))
    })

  it('goes on in the list after a tab chosen by a key, not after a tap', async () => {
    await open()
    await choose(new Event('pointerdown', { bubbles: true }))
    expect(document.activeElement).toBe(codex())
    await choose(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(document.activeElement).toBe(search())
    await press('ArrowDown')
    await press('Enter')
    expect(onPick).toHaveBeenCalledWith(
      'acp-codex',
      expect.stringContaining('codex::'),
    )
  })
})

describe('on a phone, in a look that has a list by provider', () => {
  beforeEach(() => {
    look = 'classic'
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query.includes('max-width'),
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
  })
  afterEach(() => vi.stubGlobal('matchMedia', undefined))
  const list = [
    model('b::1', 'One', { provider: 'Borealis' }),
    model('a::1', 'Two', { provider: 'Acme' }),
    model('b::2', 'Three', { provider: 'Borealis' }),
  ]
  const headings = () =>
    [...host.querySelectorAll<HTMLElement>('[data-provider-group]')].map(
      (one) => one.dataset.providerGroup,
    )

  it('has each provider once, over its models, and leads to its settings', async () => {
    const onConfigureProvider = vi.fn()
    await open({
      model: 'b::2',
      modelOptionsByInstance: new Map([['iii', list]]),
      favorites: [favorite('iii', 'b::2')],
      onConfigureProvider,
    })
    expect(rows()).toEqual(['a::1', 'b::2', 'b::1'])
    expect(headings()).toEqual(['Acme', 'Borealis'])
    await click('[data-provider-group="Borealis"] button')
    expect(onConfigureProvider).toHaveBeenCalledWith('b')
    expect(onPick).not.toHaveBeenCalled()
    // A search is one list, by what matches best.
    await type('three')
    expect(headings()).toEqual([])
  })

  it('picks no model for an Enter on that button', async () => {
    const onConfigureProvider = vi.fn()
    await open({
      model: 'b::2',
      modelOptionsByInstance: new Map([['iii', list]]),
      onConfigureProvider,
    })
    get('[data-provider-group="Acme"] button').focus()
    await press('Enter')
    expect(onPick).not.toHaveBeenCalled()
  })

  it('keeps two providers of one name apart, and older models with their own', async () => {
    await open({
      model: 'a::1',
      modelOptionsByInstance: new Map([
        [
          'iii',
          [
            model('a::1', 'One', { provider: 'Acme' }),
            model('b::1', 'Two', { provider: 'Borealis' }),
            model('a2::1', 'Three', { provider: 'Acme' }),
            model('a::0', 'Zero', { provider: 'Acme', isLegacy: true }),
          ],
        ],
      ]),
    })
    expect(headings()).toEqual(['Acme', 'Acme', 'Borealis'])
    const fold = [...host.querySelectorAll<HTMLElement>('[role="option"]')].at(
      -1,
    )
    await act(async () => fold?.click())
    expect(rows()).toEqual(['a::1', 'a::0', 'a2::1', 'b::1', 'Older models'])
    expect(headings()).toEqual(['Acme', 'Acme', 'Borealis'])
  })
})
