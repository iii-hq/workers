import { describe, expect, it, vi } from 'vitest'
import type { ChatProject, createProject } from '@/lib/backend/projects'
import {
  canTurnIntoProject,
  chatsToBring,
  freeProjectColor,
  projectNameFor,
  type TurnEngine,
  turnIntoProject,
} from './turn-into-project'

const FOLDER = '/home/u/scratch/regex'

function project(
  id: string,
  name: string,
  folders: string[],
  color: ChatProject['color'] = 'blue',
): ChatProject {
  return { id, name, color, folders, created_at_ms: 0, updated_at_ms: 0 }
}

const chat = {
  id: 'chat',
  title: 'Regex for log lines',
  workingDir: FOLDER,
  projectId: 'none',
}

describe('canTurnIntoProject', () => {
  const at = (workingDir: string | null, extra = {}) => ({
    ...chat,
    workingDir,
    ...extra,
  })

  it('takes a folder of the chat’s own', () => {
    expect(canTurnIntoProject(at(`${FOLDER}/`), ['/srv/stack'], [])).toBe(true)
    const unmarked = at(FOLDER, { projectId: undefined })
    expect(canTurnIntoProject(unmarked, ['/srv/stack'], [])).toBe(true)
  })

  it('leaves out the folder all chats share, and one around it', () => {
    expect(canTurnIntoProject(at('/srv/stack'), ['/srv/stack/'], [])).toBe(
      false,
    )
    expect(canTurnIntoProject(at('/srv'), ['/srv/stack'], [])).toBe(false)
    expect(canTurnIntoProject(at('/'), ['/srv/stack'], [])).toBe(false)
    // A name that only begins the same is another folder.
    expect(canTurnIntoProject(at('/srv/sta'), ['/srv/stack'], [])).toBe(true)
  })

  it('knows the shared folder in both spellings of a link', () => {
    const shared = ['/srv/link', '/data/stack']
    for (const folder of shared)
      expect(canTurnIntoProject(at(folder), shared, [])).toBe(false)
  })

  it('offers it where no folder is shared', () => {
    expect(canTurnIntoProject(at(FOLDER), [], [])).toBe(true)
  })

  it('offers nothing while the shared folder isn’t known', () => {
    expect(canTurnIntoProject(at(FOLDER), null, [])).toBe(false)
    expect(canTurnIntoProject(at(null), ['/srv/stack'], [])).toBe(false)
  })

  it('leaves out drafts, sub-agents and chats in a project', () => {
    const projects = [project('prj_a', 'a', ['/w/a'])]
    for (const extra of [
      { draft: true },
      { parentId: 'chat' },
      { projectId: 'prj_a' },
    ])
      expect(canTurnIntoProject(at(FOLDER, extra), ['/srv'], projects)).toBe(
        false,
      )
    // Its project is gone: it is listed under No project.
    const orphan = at(FOLDER, { projectId: 'prj_gone' })
    expect(canTurnIntoProject(orphan, ['/srv'], projects)).toBe(true)
  })

  it('leaves out a folder that is a project, not one inside it', () => {
    const inside = [project('a', 'a', ['/home/u/scratch'])]
    const same = [project('a', 'a', [`${FOLDER}/`])]
    expect(canTurnIntoProject(at(FOLDER), ['/srv/stack'], same)).toBe(false)
    expect(canTurnIntoProject(at(FOLDER), ['/srv/stack'], inside)).toBe(true)
  })
})

describe('projectNameFor', () => {
  it('is the chat’s title, or the folder’s name without one', () => {
    expect(projectNameFor('  Regex for\n log lines ', FOLDER, [])).toBe(
      'Regex for log lines',
    )
    expect(projectNameFor('New chat', FOLDER, [])).toBe('regex')
    expect(projectNameFor(' ', FOLDER, [])).toBe('regex')
  })

  it('numbers a taken name, whatever its case', () => {
    const taken = [
      project('a', 'regex for LOG lines', []),
      project('b', 'Regex for log lines-2', []),
    ]
    expect(projectNameFor(chat.title, FOLDER, taken)).toBe(
      'Regex for log lines-3',
    )
  })

  it('fits 40 characters, number included, and never halves one', () => {
    const title = '🦆'.repeat(50)
    const first = projectNameFor(title, FOLDER, [])
    expect(first).toBe('🦆'.repeat(40))
    const second = projectNameFor(title, FOLDER, [project('a', first, [])])
    expect(second).toBe(`${'🦆'.repeat(38)}-2`)
  })
})

describe('freeProjectColor', () => {
  it('is one no project has, else the rarest', () => {
    expect(freeProjectColor([])).toBe('blue')
    expect(freeProjectColor([project('a', 'a', [], 'blue')])).toBe('purple')
  })
})

describe('chatsToBring', () => {
  it('takes the chats without a project in this very folder', () => {
    const others = [
      chat,
      { ...chat, id: 'same', workingDir: `${FOLDER}/` },
      { ...chat, id: 'elsewhere', workingDir: '/home/u/scratch' },
      { ...chat, id: 'below', workingDir: `${FOLDER}/src` },
      { ...chat, id: 'in-a-project', projectId: 'prj_a' },
      { ...chat, id: 'sub-agent', parentId: 'chat' },
      { ...chat, id: 'unsent', draft: true },
      { ...chat, id: 'unmarked', projectId: undefined },
      { ...chat, id: 'same' },
    ]
    expect(chatsToBring(chat, others, FOLDER)).toEqual([
      'chat',
      'same',
      'unmarked',
    ])
  })
})

/** An engine that keeps projects and refuses as the harness does: the name
 * is looked at before the folder. */
function engine(start: ChatProject[] = []) {
  const projects = [...start]
  const refuse = (code: string, message: string) => {
    throw new Error(JSON.stringify({ code, message }))
  }
  return {
    stored: projects,
    projects: vi.fn(async () => [...projects]),
    sharedFolders: vi.fn(async () => ['/srv/stack']),
    chat: vi.fn<TurnEngine['chat']>(async (id) => ({ ...chat, id })),
    chatsIn: vi.fn<TurnEngine['chatsIn']>(async () => []),
    create: vi.fn<typeof createProject>(async (input) => {
      if (projects.some((p) => p.name === input.name))
        refuse('name_taken', `A project named “${input.name}” already exists`)
      if (projects.some((p) => p.folders.includes(input.folders[0])))
        refuse('folder_taken', 'taken')
      const made = project(
        `prj_${projects.length + 1}`,
        input.name,
        input.folders,
        input.color,
      )
      projects.push(made)
      return { project: made, moved: 0 }
    }),
    move: vi.fn<TurnEngine['move']>(async () => {}),
  }
}

describe('turnIntoProject', () => {
  it('makes the project where the folder is and moves the chats', async () => {
    const e = engine()
    e.chatsIn.mockResolvedValue([
      { ...chat, id: 'beyond-the-list' },
      { ...chat, id: 'in-another', projectId: 'prj_x' },
    ])
    // The list doesn't know yet that one of them is in a project.
    const listed = ['chat', 'other', 'in-another'].map((id) => ({
      ...chat,
      id,
    }))
    await turnIntoProject(chat, listed, e)
    expect(e.create).toHaveBeenCalledWith({
      name: 'Regex for log lines',
      color: 'blue',
      folders: [FOLDER],
      bring_existing: false,
    })
    expect(e.chatsIn).toHaveBeenCalledWith(FOLDER)
    expect(e.move.mock.calls).toEqual([
      [['chat', 'beyond-the-list', 'other'], 'prj_1'],
    ])
  })

  it('finishes what a first try left', async () => {
    const e = engine()
    e.move.mockRejectedValueOnce({ message: 'the engine is away' })
    await expect(turnIntoProject(chat, [chat], e)).rejects.toThrow(
      /^the engine is away$/,
    )
    await turnIntoProject(chat, [chat], e)
    expect(e.stored).toHaveLength(1)
    expect(e.move).toHaveBeenLastCalledWith(['chat'], 'prj_1')
  })

  it('goes by where the chats are now, not by the list', async () => {
    const e = engine()
    e.chat.mockImplementation(async (id) => {
      if (id === 'gone') return null
      const workingDir = id === 'left' ? '/w/other' : '/w/new'
      return { ...chat, id, workingDir }
    })
    const listed = ['chat', 'left', 'gone', 'here'].map((id) => ({
      ...chat,
      id,
      workingDir: '/w/new',
    }))
    await turnIntoProject(chat, listed, e)
    expect(e.stored[0].folders).toEqual(['/w/new'])
    expect(e.move).toHaveBeenCalledWith(['chat', 'here'], 'prj_1')
  })

  it('leaves a chat alone that is gone, elsewhere, or shares its folder by now', async () => {
    const elsewhere = project('prj_x', 'Elsewhere', ['/w/x'])
    for (const [now, words] of [
      [null, 'This chat is gone.'],
      [{ ...chat, projectId: 'prj_x' }, 'This chat is in “Elsewhere” by now.'],
      [
        { ...chat, workingDir: '/srv/stack' },
        'This chat has no folder of its own any more.',
      ],
    ] as const) {
      const e = engine([elsewhere])
      e.chat.mockResolvedValue(now)
      await expect(turnIntoProject(chat, [chat], e)).rejects.toThrow(words)
      expect(e.create).not.toHaveBeenCalled()
      expect(e.move).not.toHaveBeenCalled()
    }
  })

  it('joins the project another window made a moment before', async () => {
    const e = engine()
    // Read twice before it is made.
    e.projects.mockResolvedValueOnce([]).mockResolvedValueOnce([])
    e.stored.push(project('prj_first', 'Regex for log lines', [FOLDER]))
    await turnIntoProject(chat, [chat], e)
    expect(e.stored).toHaveLength(1)
    expect(e.move).toHaveBeenCalledWith(['chat'], 'prj_first')
  })

  it('takes another name when a project elsewhere has this one by now', async () => {
    const e = engine()
    // Read twice before it is made.
    e.projects.mockResolvedValueOnce([]).mockResolvedValueOnce([])
    e.stored.push(project('prj_else', 'Regex for log lines', ['/w/else']))
    await turnIntoProject(chat, [chat], e)
    expect(e.stored[1]).toMatchObject({
      name: 'Regex for log lines-2',
      folders: [FOLDER],
    })
    expect(e.move).toHaveBeenCalledWith(['chat'], 'prj_2')
  })

  it('says a refusal in the harness’s words, and moves nothing', async () => {
    const e = engine()
    e.create.mockRejectedValue(
      new Error(JSON.stringify({ code: 'bad_name', message: 'No such name' })),
    )
    await expect(turnIntoProject(chat, [chat], e)).rejects.toThrow(
      /^No such name$/,
    )
    expect(e.move).not.toHaveBeenCalled()
  })

  it('makes nothing when the folder’s chats can’t be read', async () => {
    const e = engine()
    e.chatsIn.mockRejectedValue(new Error('timed out'))
    await expect(turnIntoProject(chat, [chat], e)).rejects.toThrow('timed out')
    expect(e.create).not.toHaveBeenCalled()
  })
})
