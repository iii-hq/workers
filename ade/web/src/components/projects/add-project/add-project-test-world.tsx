/** An engine with folders, services and a harness around `AddProjectPage`. */
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import {
  type ChatCapabilities,
  NO_CHAT_CAPABILITIES,
} from '@/lib/chat-capabilities'
import { AddProjectPage, type AddProjectPageHandle } from './AddProjectPage'
import { resetEngine } from './add-project-test-engine'
import { forgetFolderListings } from './folder-listing'
import { forgetTyped } from './typed-text'
import type { AddProjectHost } from './use-add-project-views'
import { forgetRepositoryLists } from './use-repository-lists'

export const FULL: ChatCapabilities = {
  ...NO_CHAT_CAPABILITIES,
  loaded: true,
  projects: true,
  cloneProjects: true,
  createNewProjects: true,
  cloneRepositories: true,
  createRepositories: true,
  repositorySources: [{ worker: 'github', canList: true, canSearch: false }],
}

export const spies = {
  onExit: vi.fn(),
  onClose: vi.fn(),
  openProject: vi.fn(),
  openExistingProject: vi.fn(),
  openFolder: vi.fn(async () => {}),
  openWorkerSetup: vi.fn(),
}

let root: Root | null = null
const page = createRef<AddProjectPageHandle>()
let there = true
export const goSomewhereElse = () => {
  there = false
}

export async function settle(ms = 0): Promise<void> {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms))
  })
}

export async function open(host: Partial<AddProjectHost> = {}): Promise<void> {
  const box = document.body.appendChild(document.createElement('div'))
  root = createRoot(box)
  await act(async () =>
    root?.render(
      <TooltipProvider>
        <AddProjectPage
          ref={page}
          projects={[]}
          capabilities={FULL}
          canBrowse
          projectsFolder={null}
          currentProjectCwd={null}
          captureProjectOpen={() => () => there}
          {...spies}
          {...host}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}

export async function close(): Promise<void> {
  await act(async () => root?.unmount())
  root = null
  document.body.replaceChildren()
}

export async function reset(): Promise<void> {
  if (root) await close()
  there = true
  resetEngine()
  for (const spy of Object.values(spies)) spy.mockClear()
  forgetTyped()
  forgetFolderListings()
  forgetRepositoryLists()
  seedChatProjectsForTests(null)
}

export const field = () => document.querySelector('input') as HTMLInputElement
export const rows = () =>
  [...document.querySelectorAll('[role="option"]')].map(
    (row) => row.querySelector('.truncate')?.textContent ?? row.textContent,
  )
export const row = (title: string) =>
  [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
    (each) => each.querySelector('.truncate')?.textContent === title,
  )
export const button = (name: string) =>
  [...document.querySelectorAll('button')].find((each) =>
    (each.getAttribute('aria-label') ?? each.textContent ?? '').startsWith(
      name,
    ),
  )
export const shown = () => document.body.textContent ?? ''

export async function type(value: string): Promise<void> {
  const set = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  await act(async () => {
    set?.call(field(), value)
    field().dispatchEvent(new Event('input', { bubbles: true }))
  })
  await settle()
}

export async function press(
  key: string,
  more: KeyboardEventInit = {},
): Promise<KeyboardEvent> {
  const event = new KeyboardEvent('keydown', {
    key,
    bubbles: true,
    cancelable: true,
    ...more,
  })
  await act(async () => {
    field().dispatchEvent(event)
  })
  await settle()
  return event
}

export async function click(element: Element | undefined): Promise<void> {
  if (!element) throw new Error('nothing to click')
  await act(async () => {
    element.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true }),
    )
  })
  await settle()
}

export async function goBack(): Promise<void> {
  await act(async () => page.current?.back())
  await settle()
}
