// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { TurnEngine } from '@/lib/turn-into-project'
import type { Conversation } from '@/types/chat'
import { useTurnIntoProject } from './useTurnIntoProject'

const FOLDER = '/home/u/scratch/regex'

function chat(id: string, extra: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: 'Regex',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    workingDir: FOLDER,
    projectId: 'none',
    ...extra,
  }
}

let root: Root | undefined
afterEach(async () => {
  await act(async () => root?.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

function mount(
  move: TurnEngine['move'],
  create: TurnEngine['create'] = async (input) => ({
    project: { id: 'prj_1', ...input, created_at_ms: 0, updated_at_ms: 0 },
    moved: 0,
  }),
) {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  let shown: Conversation[] = []
  const engine = {
    projects: async () => [],
    sharedFolders: async () => ['/srv/stack'],
    chat: async (id: string) => shown.find((chat) => chat.id === id) ?? null,
    chatsIn: async () => [],
    create,
  }
  let turn: (id: string) => void = () => {}
  function Probe({ chats }: { chats: Conversation[] }) {
    const { turnIntoProject, turnIntoProjectDialog } = useTurnIntoProject(
      chats,
      move,
      engine,
    )
    turn = turnIntoProject
    return turnIntoProjectDialog
  }
  return {
    show: (chats: Conversation[]) => {
      shown = chats
      return act(async () => root?.render(<Probe chats={chats} />))
    },
    turn: (...ids: string[]) =>
      act(async () => {
        for (const id of ids) turn(id)
      }),
  }
}

const alert = () => document.querySelector('[role="alertdialog"]')
const press = (label: string) =>
  act(async () =>
    [...document.querySelectorAll('button')]
      .find((button) => button.textContent === label)
      ?.click(),
  )

describe('useTurnIntoProject', () => {
  it('says nothing when it worked, and runs once for two clicks', async () => {
    const move = vi.fn(async () => {})
    const { show, turn } = mount(move)
    await show([chat('a')])
    await turn('a', 'a')
    expect(move.mock.calls).toEqual([[['a'], 'prj_1']])
    expect(alert()).toBeNull()
  })

  it('says why it failed and tries again with the chats as they are by then', async () => {
    const move = vi
      .fn<TurnEngine['move']>()
      // The engine's calls fail with plain objects.
      .mockRejectedValueOnce({ message: 'the engine is away' })
      .mockRejectedValueOnce({ message: 'still away' })
      .mockResolvedValue(undefined)
    const { show, turn } = mount(move)
    await show([chat('a'), chat('b')])
    await turn('a')
    expect(alert()?.textContent).toContain('the engine is away')

    // Another window took one of them elsewhere.
    await show([chat('a'), chat('b', { projectId: 'prj_x' })])
    await press('Retry turn into project')
    expect(alert()?.textContent).toContain('still away')
    await press('Retry turn into project')
    expect(move).toHaveBeenLastCalledWith(['a'], 'prj_1')
    expect(alert()).toBeNull()
  })
  it('keeps each failure until its own dialog was closed', async () => {
    const move = vi.fn<TurnEngine['move']>(async ([id]) => {
      throw { message: `${id} failed` }
    })
    const { show, turn } = mount(move)
    await show([chat('a'), chat('b', { workingDir: '/home/u/scratch/b' })])
    await turn('a', 'b')
    expect(alert()?.textContent).toContain('a failed')
    expect(alert()?.textContent).not.toContain('b failed')
    await press('Close')
    expect(document.body.textContent).toContain('b failed')
  })
})
