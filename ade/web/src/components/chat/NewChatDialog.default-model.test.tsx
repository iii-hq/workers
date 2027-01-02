// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { resetHarnessModelsForTests } from '@/hooks/use-harness-models'
import { resetNewChatStartForTests } from '@/hooks/use-new-chat-start'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { saveNewChatNoProject } from '@/lib/storage'
import { loadOpenedParts } from './model-picker/opened-parts'
import { NewChatDialog } from './NewChatDialog'

const mocks = vi.hoisted(() => ({ call: vi.fn(), settings: vi.fn() }))
vi.mock('@/lib/models-catalog', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  fetchHarnessModels: async () => ({
    providers: [],
    rows: ['astra', 'sol'].map((id) => ({
      id,
      provider: 'codex',
      display_name: id.toUpperCase(),
      supports_thinking: true,
      reasoning_efforts: [{ effort: 'low' }, { effort: 'high' }],
      speeds: [{ speed: 'fast' }],
    })),
  }),
  subscribeHarnessModelChanges: async () => () => {},
}))
vi.mock('@/lib/backend/projects', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getChatSettings: mocks.settings,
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
    addConnectionStateListener: () => () => {},
  }),
}))
const profile = vi.hoisted(() => ({ pick: (_: object) => {} }))
vi.mock('./AgentProfilePicker', () => ({
  AgentProfilePicker: (props: {
    onAgentProfileChange: (p: object) => void
  }) => {
    profile.pick = props.onAgentProfileChange
    return null
  },
}))
const folder = vi.hoisted(() => ({ pick: (_: string) => {} }))
vi.mock('./DirectoryPicker', () => ({
  DirectoryPicker: (props: { onChange: (dir: string) => void }) => {
    folder.pick = props.onChange
    return null
  },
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

const ASTRA = {
  harness: 'acp-codex',
  model: 'codex::astra',
  options: [{ id: 'effort', value: 'high' }],
}
const OWN = [
  { id: 'openai::own', label: 'Own' },
  { id: 'openai::two', label: 'Two' },
]
const onCreate = vi.fn()
let root: Root
let host: HTMLDivElement
const settle = () =>
  act(async () => {
    for (let i = 0; i < 6; i++) await new Promise((done) => setTimeout(done, 0))
  })
const get = (selector: string) => {
  const found = document.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`${selector} is missing`)
  return found
}
const click = async (selector: string) => {
  await act(async () => get(selector).click())
  await settle()
}
async function show(answer: object | Promise<object>) {
  mocks.call.mockImplementation(async (fn: string) =>
    fn === 'harness::new-chat-model' ? answer : {},
  )
  await act(async () =>
    root.render(
      <TooltipProvider>
        <NewChatDialog
          open
          onOpenChange={() => {}}
          modelOptions={OWN}
          catalogLoading={false}
          onCreate={onCreate}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}
async function create() {
  const field = get('textarea') as HTMLTextAreaElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      'value',
    )?.set?.call(field, 'Go')
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
  const button = [...document.querySelectorAll('button')].find((one) =>
    /^create/i.test(one.textContent ?? ''),
  )
  await act(async () => button?.click())
  return onCreate.mock.lastCall?.[0]
}
const TRIGGER = '[data-model-picker-trigger]'

// Its own test is `opened-parts.test.tsx`.
beforeAll(loadOpenedParts)
beforeEach(() => {
  localStorage.clear()
  onCreate.mockReset()
  resetNewChatStartForTests()
  const settings = {
    descriptions: { agent_writes: true },
    new_chats: { default: ASTRA },
  }
  mocks.settings.mockResolvedValue(settings)
  seedChatSettingsForTests(settings as never)
  setChatCapabilitiesForTests({ harnesses: true, chatSettings: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        ...BUILT_IN_HARNESS,
        id: 'acp-codex',
        name: 'Codex',
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  resetChatSettingsForTests()
  resetHarnessModelsForTests()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

it('opens on the default of any harness and hands it on', async () => {
  await show({ selection: ASTRA, source: 'global' })
  expect(get(TRIGGER).textContent).toContain('Astra')
  expect((await create())?.start).toEqual({
    from: { selection: ASTRA },
    picked: false,
  })
})

it('takes what the person picks instead', async () => {
  await show({ selection: ASTRA, source: 'global' })
  await click(TRIGGER)
  await click('[data-model-option="codex::sol"]')
  expect((await create())?.start).toEqual({
    from: { selection: { harness: 'acp-codex', model: 'codex::sol' } },
    picked: true,
  })
})

it('is as before when nothing is set', async () => {
  await show({ selection: null, source: null, skipped: [] })
  expect(get(TRIGGER).textContent).toContain('Own')
  expect(await create()).toMatchObject({ model: 'openai::own' })
  expect(onCreate.mock.lastCall?.[0].start).toBeUndefined()
})

it('keeps what was picked before the harness answered', async () => {
  let answer!: (value: object) => void
  await show(new Promise<object>((done) => (answer = done)))
  await click(TRIGGER)
  await click('[data-model-option="openai::two"]')
  await act(async () => answer({ selection: ASTRA, source: 'global' }))
  await settle()
  expect(get(TRIGGER).textContent).toContain('Two')
  expect(await create()).toMatchObject({ model: 'openai::two' })
  expect(onCreate.mock.lastCall?.[0].start).toBeUndefined()
})

it('creates nothing before it knows what the chat starts on', async () => {
  let answer!: (value: object) => void
  await show(new Promise<object>((done) => (answer = done)))
  expect(await create()).toBeUndefined()
  await act(async () => answer({ selection: ASTRA, source: 'global' }))
  await settle()
  expect((await create())?.start.from).toEqual({ selection: ASTRA })
})

it('does not wait for a harness that can’t say', async () => {
  await show(Promise.reject(new Error('gone')))
  expect(await create()).toMatchObject({ model: 'openai::own' })
})

it('keeps the picked model with a profile that names none, at its effort', async () => {
  await show({ selection: ASTRA, source: 'global' })
  await click(TRIGGER)
  await click('[data-model-option="codex::sol"]')
  await act(async () =>
    profile.pick({ id: 'p', name: 'P', reasoningEffort: 'low' }),
  )
  expect((await create())?.start).toEqual({
    from: {
      selection: {
        harness: 'acp-codex',
        model: 'codex::sol',
        options: [{ id: 'effort', value: 'low' }],
      },
    },
    picked: true,
  })
})

it('does not start in one folder on what counts in another', async () => {
  await show({ selection: ASTRA, source: 'project' })
  mocks.call.mockRejectedValue(new Error('gone'))
  await act(async () => folder.pick('/other'))
  await settle()
  expect(await create()).toMatchObject({ model: 'openai::own' })
  expect(onCreate.mock.lastCall?.[0].start).toBeUndefined()
})

it('brings no agent profile to a harness that takes none', async () => {
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        ...BUILT_IN_HARNESS,
        id: 'acp-codex',
        name: 'Codex',
        capabilities: { ...ALL_HARNESS_CAPABILITIES, profiles: false },
      },
    ],
  })
  await show({ selection: ASTRA, source: 'global' })
  await act(async () =>
    profile.pick({ id: 'p', name: 'P', reasoningEffort: 'low' }),
  )
  const made = await create()
  expect(made?.agentProfile).toBeUndefined()
  // Nor its effort.
  expect(made?.start.from.selection).toEqual(ASTRA)
})

it('does not run another model fast because the default was', async () => {
  const options = [{ id: 'fastMode', value: true }]
  await show({ selection: { ...ASTRA, options }, source: 'global' })
  await click(TRIGGER)
  await click('[data-model-option="codex::sol"]')
  expect((await create())?.start.from.selection.options).toBeUndefined()
})

it('asks for a chat out of every project, not for the default folder’s', async () => {
  saveNewChatNoProject(true)
  await show({ selection: ASTRA, source: 'global' })
  expect(mocks.call).toHaveBeenCalledWith('harness::new-chat-model', {
    project_id: 'none',
  })
})
