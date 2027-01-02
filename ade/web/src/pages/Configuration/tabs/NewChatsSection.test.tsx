// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { loadOpenedParts } from '@/components/chat/model-picker/opened-parts'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { resetHarnessModelsForTests } from '@/hooks/use-harness-models'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { NewChats } from '@/lib/new-chats'
import { NewChatsSection } from './NewChatsSection'

const mocks = vi.hoisted(() => ({
  models: vi.fn(),
  call: vi.fn(),
  set: vi.fn(),
  get: vi.fn(),
}))
vi.mock('@/lib/models-catalog', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  fetchHarnessModels: mocks.models,
  subscribeHarnessModelChanges: async () => () => {},
}))
vi.mock('@/lib/backend/projects', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getChatSettings: mocks.get,
  setChatSettings: mocks.set,
}))
vi.mock('@/lib/backend', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getDefaultBackend: () => ({ id: 'real' }),
}))
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({
    browserId: 'tab',
    call: mocks.call,
    on: () => () => {},
    observe: () => () => {},
  }),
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

const row = (provider: string, id: string) => ({
  id,
  provider,
  display_name: id.toUpperCase(),
  supports_thinking: true,
  reasoning_efforts: [{ effort: 'low' }, { effort: 'high' }],
})
const SOL = { harness: 'iii', model: 'openai::sol' }
const base = { descriptions: { agent_writes: true } }

let host: HTMLDivElement
let root: Root
const settle = () =>
  act(async () => {
    for (let i = 0; i < 6; i++) await new Promise((done) => setTimeout(done, 0))
  })
async function show(new_chats?: NewChats, codexState = 'ready') {
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        ...BUILT_IN_HARNESS,
        id: 'acp-codex',
        name: 'Codex',
        state: codexState as 'ready',
        detail: codexState === 'ready' ? undefined : 'Sign in first',
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
  const settings = new_chats ? { ...base, new_chats } : base
  mocks.get.mockResolvedValue(settings)
  seedChatSettingsForTests(settings)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <NewChatsSection />
      </TooltipProvider>,
    ),
  )
  await settle()
}
const get = (selector: string) => {
  const found = document.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`${selector} is missing`)
  return found
}
const click = async (selector: string) => {
  await act(async () => get(selector).click())
  await settle()
}
const TRIGGER = '#settings-general-default-model [data-model-picker-trigger]'

// Its own test is `opened-parts.test.tsx`.
beforeAll(loadOpenedParts)
beforeEach(() => {
  mocks.call.mockReset().mockResolvedValue({ person_only: [] })
  mocks.set.mockReset().mockImplementation(async ({ new_chats }) => ({
    ...base,
    new_chats: { default: null, ...new_chats },
  }))
  mocks.models.mockImplementation(async (harness: string) => ({
    providers: [],
    rows:
      harness === 'iii'
        ? [row('openai', 'sol'), row('openai', 'luna')]
        : [row('codex', 'astra')],
  }))
  setChatCapabilitiesForTests({ harnesses: true, chatSettings: true })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetChatSettingsForTests()
  resetHarnessModelsForTests()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

it('does not show on a harness that keeps no default', async () => {
  await show()
  expect(host.textContent).toBe('')
})

it('says automatic, and stores a model of any harness with its level', async () => {
  await show({ default: null })
  expect(get(TRIGGER).textContent).toContain('Automatic')
  await click(TRIGGER)
  await click('[data-model-picker-sidebar] button[aria-label^="Codex"]')
  await click('[data-model-option="codex::astra"]')
  expect(mocks.set).toHaveBeenLastCalledWith({
    new_chats: { default: { harness: 'acp-codex', model: 'codex::astra' } },
  })
  await click('[aria-label="High reasoning effort"]')
  expect(mocks.set).toHaveBeenLastCalledWith({
    new_chats: {
      default: {
        harness: 'acp-codex',
        model: 'codex::astra',
        options: [{ id: 'effort', value: 'high' }],
      },
    },
  })
})

it('keeps the new model when a pick changes model and level at once', async () => {
  await show({
    default: { ...SOL, options: [{ id: 'effort', value: 'high' }] },
  })
  await click(TRIGGER)
  await click('[data-model-option="openai::luna"]')
  const { default: stored } = mocks.set.mock.lastCall?.[0].new_chats ?? {}
  expect(stored).toEqual({ harness: 'iii', model: 'openai::luna' })
})

it('goes back to automatic with one click', async () => {
  await show({ default: SOL })
  await click('[aria-label="Reset model"]')
  expect(mocks.set).toHaveBeenCalledWith({ new_chats: { default: null } })
  expect(document.querySelector('[aria-label="Reset model"]')).toBeNull()
})

it('keeps showing a model that can’t run, and says why', async () => {
  await show({ default: { ...SOL, model: 'openai::gone' } })
  expect(host.textContent).toContain('iii doesn’t offer this model now.')
  await show(
    {
      default: { harness: 'acp-codex', model: 'codex::astra' },
    },
    'sign_in',
  )
  expect(host.textContent).toContain('Codex: Sign in first')
})

it('says what the harness refused, and shows what was there', async () => {
  await show({ default: SOL })
  mocks.set.mockRejectedValueOnce({ code: 'bad_setting', message: 'No' })
  await click('[aria-label="Reset model"]')
  expect(get('[role="alert"]').textContent).toBe('Not saved: No')
  expect(get(TRIGGER).textContent).toContain('Sol')
})

it('says when others do not get the level, and only then', async () => {
  const line = 'Schedules and chats started by agents'
  await show({ default: SOL })
  expect(host.textContent).not.toContain(line)
  mocks.call.mockResolvedValue({ person_only: ['mode', 'effort'] })
  await show({
    default: { ...SOL, options: [{ id: 'effort', value: 'high' }] },
  })
  expect(host.textContent).toContain(line)
  // Nothing set: nothing to say.
  await show({ default: null })
  expect(host.textContent).not.toContain(line)
})

it('asks again once the harness has stored the pick', async () => {
  await show({ default: SOL })
  let store!: () => void
  mocks.set.mockImplementationOnce(
    ({ new_chats }) =>
      new Promise((done) => {
        store = () => {
          mocks.call.mockResolvedValue({ person_only: ['effort'] })
          done({ ...base, new_chats })
        }
      }),
  )
  await click(TRIGGER)
  await click('[aria-label="High reasoning effort"]')
  expect(host.textContent).not.toContain('Schedules and chats')
  await act(async () => store())
  await settle()
  expect(host.textContent).toContain('Schedules and chats')
})

it('says nothing of a refused change that a later one replaced', async () => {
  await show({ default: SOL })
  let refuse!: () => void
  mocks.set.mockImplementationOnce(
    () => new Promise((_, no) => (refuse = () => no({ message: 'No' }))),
  )
  await click(TRIGGER)
  await click('[aria-label="High reasoning effort"]')
  await click('[data-model-option="openai::luna"]')
  await act(async () => refuse())
  await settle()
  expect(host.textContent).not.toContain('Not saved')
  expect(get(TRIGGER).textContent).toContain('Luna')
})

it('says who stays on iii when the default is another harness’s', async () => {
  const stays = 'Chats started by agents or the terminal stay on iii.'
  await show({ default: SOL })
  expect(host.textContent).not.toContain(stays)
  await show({ default: { harness: 'acp-codex', model: 'codex::astra' } })
  expect(host.textContent).toContain(stays)
})
