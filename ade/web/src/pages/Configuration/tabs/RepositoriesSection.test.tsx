// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import { RepositoriesSection } from './RepositoriesSection'

const project = (name: string, repositories?: object): ChatProject => ({
  id: `prj_${name}`,
  name,
  color: 'blue',
  folders: [`/home/me/${name}`],
  created_at_ms: 1,
  updated_at_ms: 1,
  repositories,
})
const PROJECTS = [
  project('ferry', { merge_method: 'rebase' }),
  project('tides'),
  project('lamps', { merge_method: 'octopus' }),
]

let root: Root
let host: HTMLElement
const setRepositories = vi.fn()
const onOpenProject = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setRepositories.mockReset().mockResolvedValue(undefined)
  onOpenProject.mockReset()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

const show = (repositories?: object) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <RepositoriesSection
          chatSettings={{
            settings: {
              descriptions: { agent_writes: true },
              ...(repositories ? { repositories } : {}),
            },
            setRepositories,
          }}
          projects={PROJECTS}
          onOpenProject={onOpenProject}
        />
      </TooltipProvider>,
    ),
  )
const click = async (node: Element | null | undefined) => {
  if (!node) throw new Error(`Not there: ${document.body.textContent}`)
  await act(async () => (node as HTMLElement).click())
}
const named = (label: string) =>
  host.querySelector(`button[aria-label="${label}"]`)
const back = 'Back to “Last selected”'

it('is not there on a harness without these settings', async () => {
  await show()
  expect(host.textContent).toBe('')
})

it('chooses the merge method, and goes back to the last selected', async () => {
  await show({ merge_method: null })
  expect(named('Default merge method')?.textContent).toContain('Last selected')
  expect(named(back)).toBeNull()
  await click(named('Default merge method'))
  await click(
    [...document.querySelectorAll('[role=option]')].find(
      ({ textContent }) => textContent === 'Squash and merge',
    ),
  )
  expect(setRepositories).toHaveBeenLastCalledWith({ merge_method: 'squash' })

  await show({ merge_method: 'squash' })
  await click(named(back))
  expect(setRepositories).toHaveBeenLastCalledWith({ merge_method: null })
})

it('names the projects that differ, and opens one', async () => {
  await show({ merge_method: null })
  await click(named('Default merge method: 1 project differs'))
  const entries = [...document.querySelectorAll('[role=menuitem]')]
  expect(entries.map(({ textContent }) => textContent)).toEqual([
    'ferryRebase and merge',
  ])
  await click(entries[0])
  expect(onOpenProject).toHaveBeenCalledWith(PROJECTS[0])
})

it('removes agent credits until somebody keeps them', async () => {
  await show({ merge_method: null })
  const label = 'Remove agent credits when merging'
  const on = () => host.querySelector(`[role=switch][aria-label="${label}"]`)
  expect(on()?.getAttribute('aria-checked')).toBe('true')
  expect(named('Back to removing them')).toBeNull()
  await click(on())
  expect(setRepositories).toHaveBeenLastCalledWith({
    remove_agent_credits: false,
  })
  await show({ remove_agent_credits: false })
  expect(on()?.getAttribute('aria-checked')).toBe('false')
  await click(named('Back to removing them'))
  expect(setRepositories).toHaveBeenLastCalledWith({
    remove_agent_credits: true,
  })
})

it('says it when it was not saved', async () => {
  await show({ merge_method: 'merge' })
  setRepositories.mockRejectedValue(new Error('The disk is full.'))
  await click(named(back))
  expect(host.querySelector('[role=alert]')?.textContent).toContain(
    'The disk is full.',
  )
})
