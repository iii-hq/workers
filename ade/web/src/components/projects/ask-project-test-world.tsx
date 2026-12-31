/** A pane with one unsent chat around `AskProject`, for its tests. */
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, createRef, useEffect, useRef, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { CONSOLE_CONFIG_QUERY_KEY } from '@/hooks/lib/console-config-writer'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  onComposerAttach,
  onComposerFocusRequest,
  onComposerInsert,
  registerComposer,
} from '@/lib/composer-insert'
import type { Attachment, Conversation } from '@/types/chat'
import { AskProject, type AskProjectHandle } from './AskProject'
import { PaletteFrame } from './new-chat-page-test-frame'

export const project = (id: string, ...folders: string[]): ChatProject => ({
  id,
  name: id,
  color: 'teal',
  folders,
  created_at_ms: 1,
  updated_at_ms: 1,
})
export const web = project('web', '/w/web')
export const api = project('api', '/w/api')

export const spies = {
  onWorkingDir: vi.fn(),
  onNoProject: vi.fn(),
  onMoveToProject: vi.fn(),
  onOpenDialog: vi.fn(),
  onStartAnother: vi.fn(),
  focused: vi.fn(),
  inserted: vi.fn(),
  attached: vi.fn(),
}
export const texts = new Map<string, string>()
export const files = new Map<string, Attachment[]>()
const drafts = {
  getDraftText: (id: string) => texts.get(id),
  setDraftText: (id: string, text: string) => void texts.set(id, text),
  getDraftAttachments: (id: string) => files.get(id),
  setDraftAttachments: (id: string, next: Attachment[]) =>
    void files.set(id, next),
}

export const draft = (extra: Partial<Conversation> = {}): Conversation => ({
  id: 'chat',
  title: 'New chat',
  model: null,
  messages: [],
  draft: true,
  workingDir: '/w/api',
  workingDirPrefilled: true,
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

const handle = createRef<AskProjectHandle>()
let chats: Conversation[] = []
let setChats: (next: Conversation[]) => void
let setShown: (id: string) => void
let setReady: (ready: boolean) => void
let queries: QueryClient
let root: Root | null = null
let offs: (() => void)[] = []

const edit = (id: string, change: Partial<Conversation>) =>
  setChats(chats.map((c) => (c.id === id ? { ...c, ...change } : c)))

/** This chat's composer, which goes away with the pane, after the list. */
function PaneComposer() {
  useEffect(() => {
    const offs = [
      registerComposer('in-pane', 'chat'),
      onComposerInsert(spies.inserted, 'in-pane'),
      onComposerAttach(spies.attached, 'in-pane'),
    ]
    return () => {
      for (const off of offs) off()
    }
  }, [])
  return null
}

function World({
  first,
  ready,
  composer,
}: {
  first: Conversation[]
  ready: boolean
  composer: boolean
}) {
  const pane = useRef<HTMLDivElement>(null)
  const [list, setList] = useState(first)
  const [shown, show] = useState('chat')
  const [there, setThere] = useState(ready)
  chats = list
  setChats = (next) => {
    chats = next
    setList(next)
  }
  setShown = show
  setReady = setThere
  return (
    <div ref={pane} data-pane>
      <AskProject
        ref={handle}
        conversations={list}
        shownId={shown}
        pane={pane}
        ready={there}
        drafts={drafts}
        onWorkingDir={(id, dir) => {
          spies.onWorkingDir(id, dir)
          edit(id, {
            workingDir: dir,
            workingDirPrefilled: undefined,
            keepFolder: undefined,
            noProject: undefined,
          })
        }}
        onNoProject={(id) => {
          spies.onNoProject(id)
          edit(id, { workingDir: null, noProject: true, keepFolder: undefined })
        }}
        onMoveToProject={async (id, projectId) => {
          spies.onMoveToProject(id, projectId)
          edit(id, { projectId })
        }}
        onOpenDialog={spies.onOpenDialog}
        onStartAnother={spies.onStartAnother}
      />
      {composer ? <PaneComposer /> : null}
    </div>
  )
}

export async function mount(
  projects: ChatProject[] | null,
  {
    setting = 'ask',
    chat = draft(),
    ready = true,
    composer = false,
  }: {
    /** `null`: not read yet. */
    setting?: 'ask' | 'last' | null
    chat?: Conversation
    ready?: boolean
    /** With a composer of its own, in place of the one that stays. */
    composer?: boolean
  } = {},
) {
  if (composer) removeComposer()
  if (projects) seedChatProjectsForTests(projects)
  queries = new QueryClient({
    defaultOptions: {
      queries: { retry: false, staleTime: Number.POSITIVE_INFINITY },
    },
  })
  if (setting) storeSetting(setting)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root?.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider>
          <World first={[chat]} ready={ready} composer={composer} />
          <PaletteFrame />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
}
export const storeSetting = (value: 'ask' | 'last') =>
  queries.setQueryData(CONSOLE_CONFIG_QUERY_KEY, {
    newChat: { project: value },
  })
/** Something arrives. The settings' store tells its readers a tick later. */
export const later = (what: () => void) =>
  act(async () => {
    what()
    await new Promise((done) => setTimeout(done, 5))
  })
export async function unmount() {
  await act(async () => root?.unmount())
  root = null
}

export function setUpWorld() {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  for (const spy of Object.values(spies)) spy.mockReset()
  texts.clear()
  files.clear()
  localStorage.clear()
  setChatCapabilitiesForTests({ projects: true, folders: true })
  offs = [
    registerComposer('composer', 'chat'),
    onComposerFocusRequest(spies.focused, 'composer'),
    onComposerInsert(spies.inserted, 'composer'),
    onComposerAttach(spies.attached, 'composer'),
  ]
}
export async function tearDownWorld() {
  await unmount()
  removeComposer()
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  document.body.replaceChildren()
  vi.unstubAllGlobals()
}
/** No composer of this chat is on screen. */
export function removeComposer() {
  for (const off of offs) off()
  offs = []
}

export const ask = () => act(async () => handle.current?.ask('chat'))
export async function askForDialog() {
  let asked: boolean | undefined
  await act(async () => {
    asked = handle.current?.askForDialog()
  })
  return asked
}
export const chatNow = () => chats.find((c) => c.id === 'chat')
export const editChat = (change: Partial<Conversation>) =>
  act(async () => edit('chat', change))
export const removeChat = () => act(async () => setChats([]))
export const showChat = (id: string) => act(async () => setShown(id))
export const becomeReady = () => act(async () => setReady(true))

/** A composer as the chat view draws it, for a click or a key in it. */
export function composerOf(chatId: string): HTMLElement {
  const view = document.body.appendChild(document.createElement('div'))
  view.setAttribute('data-chat-session-id', chatId)
  const shell = view.appendChild(document.createElement('div'))
  shell.className = 'composer-shell'
  const editor = shell.appendChild(document.createElement('div'))
  editor.setAttribute('contenteditable', 'true')
  editor.tabIndex = 0
  shell.appendChild(document.createElement('button'))
  return editor
}

export const field = () =>
  document.querySelector<HTMLInputElement>('input[role="combobox"]')
const options = () => [
  ...document.querySelectorAll<HTMLElement>('[role="option"]'),
]
export const rows = () =>
  options().map((row) => row.querySelector('span span')?.textContent)
export const lit = () =>
  document.querySelector('[role="option"][data-highlighted] span span')
    ?.textContent
export const heading = () =>
  document.querySelector('[role="listbox"] [role="group"]')?.firstElementChild
    ?.textContent
export const notice = () =>
  document.querySelector('[role="alert"]')?.textContent
export const row = (name: string) =>
  options().find((option) => option.textContent?.includes(name))
export const choose = (name: string) => act(async () => row(name)?.click())
export const press = (key: string, extra: KeyboardEventInit = {}) =>
  act(async () => {
    field()?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        bubbles: true,
        cancelable: true,
        ...extra,
      }),
    )
  })
/** The palette's own search, the step behind the question. */
export const search = () =>
  document.querySelector<HTMLInputElement>('input[aria-label="Search the ADE"]')
export const pageBack = () =>
  act(async () =>
    document.querySelector<HTMLElement>('[data-page-back]')?.click(),
  )
export async function clickOutside() {
  const at = document.querySelector('[data-slot="dialog-overlay"]')
  for (const type of ['pointerdown', 'mousedown', 'pointerup', 'click'])
    await act(async () => {
      at?.dispatchEvent(
        new MouseEvent(type, { bubbles: true, cancelable: true }),
      )
    })
}
export const button = (name: string) =>
  [...document.querySelectorAll('button')].find((b) => b.textContent === name)
export async function type(text: string) {
  const input = field() as HTMLInputElement
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  await act(async () => {
    setter?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
export async function paste(text: string, ...pastedFiles: File[]) {
  const event = new Event('paste', { bubbles: true, cancelable: true })
  Object.assign(event, {
    clipboardData: { getData: () => text, files: pastedFiles },
  })
  await act(async () => field()?.dispatchEvent(event))
  return event
}
