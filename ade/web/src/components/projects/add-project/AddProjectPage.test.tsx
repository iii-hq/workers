// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const toasts = vi.hoisted(() => ({ add: vi.fn(), close: vi.fn() }))
vi.mock('@/components/ui/Toast', () => ({
  toastManager: toasts,
  stackedToast: (options: object) => options,
}))
vi.mock('@/lib/iii-client', async () => {
  const { client } = await import('./add-project-test-engine')
  return { getIiiClient: async () => client }
})
vi.mock('@/lib/function-presence', () => ({
  functionRegistered: async () => true,
}))

import { callsOf, engine, project, refusal } from './add-project-test-engine'
import {
  button,
  click,
  close,
  FULL,
  field,
  goBack,
  goSomewhereElse,
  open,
  press,
  reset,
  row,
  rows,
  settle,
  shown,
  spies,
  type,
} from './add-project-test-world'
import { forgetHostFolders } from './folder-listing'

const toast = () => toasts.add.mock.lastCall?.[0]

beforeEach(async () => {
  forgetHostFolders()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  toasts.add.mockClear()
  toasts.close.mockClear()
  await reset()
})
afterEach(reset)

describe('the sources', () => {
  it('are T3’s, in its order, and all of them always', async () => {
    await open()
    expect(rows()).toEqual([
      'New project',
      'Local folder',
      'Git URL',
      'GitHub repository',
      'GitLab repository',
    ])
    expect(document.activeElement).toBe(field())
  })

  it('are narrowed by typing; Enter takes the first', async () => {
    await open()
    await type('git url')
    expect(rows()).toEqual(['Git URL'])
    await press('Enter')
    expect(field().placeholder).toBe('Enter Git clone URL')
  })

  it('say that an older harness takes only a folder, and lead there', async () => {
    await open({
      capabilities: {
        ...FULL,
        cloneProjects: false,
        createNewProjects: false,
      },
    })
    expect(rows()).toEqual(['Local folder'])
    expect(shown()).toContain('GitLab repository')
    expect(shown()).toContain('Needs a newer harness.')
    await click(button('Setup Required: New project'))
    expect(spies.openWorkerSetup).toHaveBeenCalledWith('harness')
  })

  it('say what an older IDE worker is missing, and lead there', async () => {
    await open({
      capabilities: {
        ...FULL,
        cloneRepositories: false,
        createRepositories: false,
      },
    })
    expect(rows()).toEqual(['Local folder'])
    expect(shown()).toContain('Needs the IDE worker, or a newer one.')
    await click(button('Setup Required: Git URL'))
    expect(spies.openWorkerSetup).toHaveBeenCalledWith('ide')
  })

  it('lead back to the search, with Escape and with Backspace', async () => {
    await open()
    await goBack()
    expect(spies.onExit).toHaveBeenCalledTimes(1)
    await press('Backspace')
    expect(spies.onExit).toHaveBeenCalledTimes(2)
  })
})

describe('a local folder', () => {
  const browse = async (host = {}) => {
    await open(host)
    await click(row('Local folder'))
  }

  it('starts where projects go and lists what is there', async () => {
    await browse()
    expect(field().value).toBe('~/')
    expect(rows()).toEqual(['code', 'music'])
    await close()
    await browse({ projectsFolder: '~/code' })
    expect(field().value).toBe('~/code/')
    expect(rows()).toEqual(['..', 'api', 'web', 'website'])
  })

  it('goes into a folder and up again', async () => {
    await browse()
    await click(row('code'))
    expect(field().value).toBe('~/code/')
    await click(row('..'))
    expect(field().value).toBe('~/')
  })

  it('completes with Tab as a shell does', async () => {
    await browse()
    await type('~/co')
    await press('Tab')
    expect(field().value).toBe('~/code/')
    await type('~/code/w')
    await press('Tab')
    expect(field().value).toBe('~/code/web')
  })

  it('adds the folder in the field, not its first child', async () => {
    await browse()
    await type('~/code/web/')
    await press('Enter')
    expect(callsOf('harness::projects::create')).toEqual([
      {
        name: 'web',
        color: 'blue',
        folders: ['/home/ada/code/web'],
        bring_existing: true,
      },
    ])
    expect(spies.onClose).toHaveBeenCalled()
    expect(spies.openProject).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'prj_new' }),
      '/home/ada/code/web',
    )
  })

  it('goes into a chosen row with Enter, and adds with the modifier', async () => {
    await browse()
    await press('ArrowDown')
    await press('Enter')
    expect(field().value).toBe('~/code/')
    await press('ArrowDown')
    await press('Enter', { ctrlKey: true })
    expect(callsOf('harness::projects::create')[0]).toMatchObject({
      folders: ['/home/ada/code'],
    })
  })

  it('makes a folder that isn’t there', async () => {
    await browse()
    await type('~/code/new')
    expect(button('Create & Add')).toBeDefined()
    await press('Enter')
    expect(callsOf('shell::fs::mkdir')).toEqual([
      { path: '/home/ada/code/new', parents: true },
    ])
    expect(callsOf('harness::projects::create')).toHaveLength(1)
  })

  it('opens the project a folder belongs to', async () => {
    const web = project('web', '/home/ada/code/web')
    await browse({ projects: [web] })
    await type('~/code/web')
    await press('Enter')
    expect(spies.openExistingProject).toHaveBeenCalledWith(web)
    expect(callsOf('harness::projects::create')).toHaveLength(0)
  })

  it('takes a pasted path in place of the one there', async () => {
    await browse()
    await type("~/'/home/ada/code/web'")
    expect(field().value).toBe('/home/ada/code/web')
  })

  it('says why, and keeps the path', async () => {
    engine.answers['harness::projects::create'] = () => {
      throw refusal('bad_request', 'The harness said no.')
    }
    await browse()
    await type('~/code/web')
    await press('Enter')
    expect(toast()).toMatchObject({
      type: 'error',
      title: 'Failed to add project',
      description: 'The harness said no.',
    })
    expect(field().value).toBe('~/code/web')
    expect(spies.onClose).not.toHaveBeenCalled()
  })

  it('needs a chat with a folder for a relative path', async () => {
    await browse()
    await type('./web')
    expect(shown()).toContain('Relative paths require an active project.')
    await close()
    await browse({ currentProjectCwd: '/home/ada/code' })
    await type('./web')
    await press('Enter')
    expect(callsOf('harness::projects::create')[0]).toMatchObject({
      folders: ['/home/ada/code/web'],
    })
  })

  it('goes back when the field is emptied, and is there again after closing', async () => {
    await browse()
    await type('')
    expect(rows()).toContain('Git URL')
    await click(row('Local folder'))
    await type('~/code/we')
    await close()
    await browse()
    expect(field().value).toBe('~/code/we')
  })

  it('works on a harness without projects', async () => {
    await browse({ capabilities: { ...FULL, projects: false } })
    await type('~/code/web')
    await press('Enter')
    expect(spies.openFolder).toHaveBeenCalledWith('/home/ada/code/web')
    // Not once the person is somewhere else.
    await close()
    spies.openFolder.mockClear()
    await browse({ capabilities: { ...FULL, projects: false } })
    await type('~/code/web')
    goSomewhereElse()
    await press('Enter')
    expect(spies.openFolder).not.toHaveBeenCalled()
  })

  it('says how many chats came along', async () => {
    engine.answers['harness::projects::create'] = (input: {
      folders: string[]
    }) => ({ project: project('web', input.folders[0]), moved: 3 })
    await browse()
    await type('~/code/web')
    await press('Enter')
    expect(toast()).toMatchObject({
      type: 'success',
      title: 'Added web',
      description: 'The 3 chats in this folder are in it now.',
    })
  })

  it('says that it is there when it doesn’t open', async () => {
    await browse()
    await type('~/code/web')
    goSomewhereElse()
    await press('Enter')
    expect(spies.openProject).not.toHaveBeenCalled()
    expect(toast()).toMatchObject({
      type: 'success',
      title: 'Added web',
      description: '~/code/web',
    })
  })

  it('doesn’t come in over a page that was chosen meanwhile', async () => {
    forgetHostFolders()
    let answer: (value: unknown) => void = () => {}
    engine.answers['shell::workspace::roots'] = () =>
      new Promise((resolve) => {
        answer = resolve
      })
    await open()
    await click(row('Local folder'))
    await click(row('Git URL'))
    answer({ roots: ['/', '/home/ada'] })
    await settle()
    expect(field().placeholder).toBe('Enter Git clone URL')
    expect(field().value).toBe('')
  })
})

describe('a Git URL', () => {
  const address = async (url: string, host = {}) => {
    await open(host)
    await click(row('Git URL'))
    await type(url)
    await press('Enter')
  }

  it('suggests a folder and clones there', async () => {
    await address('acme/web', { projectsFolder: '~/code' })
    expect(field().value).toBe('~/code/web')
    expect(shown()).toContain('https://github.com/acme/web.git')
    await type('~/code/shop')
    await press('Enter')
    const [request] = callsOf('harness::projects::clone')
    expect(request).toMatchObject({
      url: 'https://github.com/acme/web.git',
      path: '/home/ada/code/shop',
    })
    expect(request.key).toEqual(expect.any(String))
    expect(spies.onClose).toHaveBeenCalled()
    expect(spies.openProject).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'prj_clone' }),
      '/home/ada/code/shop',
    )
  })

  it('suggests a folder that is known where the home folder isn’t', async () => {
    engine.answers['shell::workspace::roots'] = () => ({
      roots: ['/', '/srv/code'],
    })
    await address('acme/web')
    expect(field().value).toBe('/srv/code/web')
    await press('Enter')
    expect(callsOf('harness::projects::clone')[0].path).toBe('/srv/code/web')
  })

  it('finds the repository of a page', async () => {
    await address('https://github.com/acme/web/pull/12/files?w=1')
    expect(field().value).toBe('~/web')
    await goBack()
    await type('https://git.example.com/team/sub/web/-/tree/main')
    await press('Enter')
    expect(shown()).toContain('https://git.example.com/team/sub/web')
    expect(field().value).toBe('~/web')
  })

  it('never sends a login, and says so', async () => {
    await address('https://ada:hunter2@example.com/acme/web.git')
    expect(shown()).toContain('The login in the address is not used.')
    expect(document.body.innerHTML).not.toContain('hunter2')
    await press('Enter')
    expect(callsOf('harness::projects::clone')[0].url).toBe(
      'https://example.com/acme/web.git',
    )
    expect(JSON.stringify(engine.calls)).not.toContain('hunter2')
  })

  it('sends nothing when nobody can tell where a login ends', async () => {
    await address('https://ada:hunter/2@example.com/acme/web.git')
    expect(toast()).toMatchObject({ title: 'Clone failed' })
    expect(JSON.stringify(engine.calls)).not.toContain('hunter')
    expect(field().value).toContain('hunter/2')
  })

  it('goes back to the address, and keeps it', async () => {
    await address('acme/web')
    await goBack()
    expect(field().value).toBe('acme/web')
    await goBack()
    await click(row('Git URL'))
    expect(field().value).toBe('acme/web')
  })

  it('asks with the same key after an answer got lost', async () => {
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('ide_unavailable', 'The IDE worker did not answer.')
    }
    await address('acme/web')
    await press('Enter')
    await press('Enter')
    const [first, second] = callsOf('harness::projects::clone')
    expect(second.key).toBe(first.key)
    // After closing it by accident too.
    await close()
    await address('acme/web')
    await press('Enter')
    expect(callsOf('harness::projects::clone')[2].key).toBe(first.key)
    // Another folder is another attempt.
    await type('~/other')
    await press('Enter')
    expect(callsOf('harness::projects::clone')[3].key).not.toBe(first.key)
  })

  it('clones once for two presses', async () => {
    let answer: (value: unknown) => void = () => {}
    engine.answers['harness::projects::clone'] = () =>
      new Promise((resolve) => {
        answer = resolve
      })
    await address('acme/web')
    await press('Enter')
    await press('Enter')
    expect(callsOf('harness::projects::clone')).toHaveLength(1)
    answer({ revision: 2, project: project('prj_clone', '/home/ada/web') })
    await settle()
    expect(spies.openProject).toHaveBeenCalledTimes(1)
  })

  it('leaves the person where they went meanwhile', async () => {
    await address('acme/web')
    goSomewhereElse()
    await press('Enter')
    expect(callsOf('harness::projects::clone')).toHaveLength(1)
    expect(spies.openProject).not.toHaveBeenCalled()
  })

  it('opens the project that has it, or clones a second copy', async () => {
    engine.answers['harness::projects::clone'] = (input: {
      second_copy?: boolean
      path: string
    }) => {
      if (!input.second_copy)
        throw refusal('repository_exists', 'It is here already.', {
          project_id: 'web',
          project_name: 'web',
        })
      return { revision: 2, project: project('prj_two', input.path) }
    }
    const web = project('web', '/srv/web')
    await address('acme/web', { projects: [web] })
    await press('Enter')
    expect(shown()).toContain('“web” has this repository already')
    await click(row('Open web'))
    expect(spies.openExistingProject).toHaveBeenCalledWith(web)
    await click(row('Clone a second copy'))
    expect(callsOf('harness::projects::clone')[1]).toMatchObject({
      second_copy: true,
    })
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('shows the harness’s sentence and keeps the folder', async () => {
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('folder_not_free', 'Something else is in this folder.')
    }
    await address('acme/web')
    await press('Enter')
    expect(toast()).toMatchObject({
      title: 'Clone failed',
      description: 'Something else is in this folder.',
    })
    expect(field().value).toBe('~/web')
  })

  it('takes a failure away once somebody types or goes back', async () => {
    toasts.add.mockReturnValue('failed')
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('ide_refused', 'Use the https address.')
    }
    for (const goOn of [goBack, () => type('~/other')]) {
      await address('acme/web')
      await press('Enter')
      expect(toasts.close).not.toHaveBeenCalledWith('failed')
      await goOn()
      expect(toasts.close).toHaveBeenCalledWith('failed')
      toasts.close.mockClear()
      await close()
    }
    toasts.add.mockReset()
  })

  it('leaves a failure that comes after somebody typed on', async () => {
    toasts.add.mockReturnValue('late')
    let refuse = (_: unknown) => {}
    engine.answers['harness::projects::clone'] = () =>
      new Promise((_, no) => (refuse = no))
    await address('acme/web')
    await press('Enter')
    await type('~/other')
    refuse(refusal('ide_refused', 'Use the https address.'))
    await settle()
    expect(toast()).toMatchObject({ title: 'Clone failed' })
    await type('~/others')
    expect(toasts.close).not.toHaveBeenCalledWith('late')
    toasts.add.mockReset()
  })

  it('tells one failure at a time', async () => {
    toasts.add.mockReturnValueOnce('first').mockReturnValueOnce('second')
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('ide_refused', 'Use the https address.')
    }
    await address('acme/web')
    await press('Enter')
    await press('Enter')
    expect(toasts.close).toHaveBeenCalledWith('first')
    expect(toasts.close).not.toHaveBeenCalledWith('second')
    toasts.add.mockReset()
  })

  it('makes the folders above only when the harness misses them', async () => {
    engine.answers['harness::projects::clone'] = ({
      path,
    }: {
      path: string
    }) => {
      if (!engine.folders['/home/ada/shops'])
        throw refusal('ide_refused', 'The folder above is not there.', {
          ide_code: 'S211',
        })
      return { revision: 2, project: project('prj_clone', path) }
    }
    await address('acme/web')
    await type('~/shops/web')
    expect(button('Create & Clone')).toBeDefined()
    await press('Enter')
    expect(callsOf('shell::fs::mkdir')).toEqual([
      { path: '/home/ada/shops', parents: true },
    ])
    const [first, second] = callsOf('harness::projects::clone')
    expect(second).toEqual(first)
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('makes no folder for an address that is refused', async () => {
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('ide_refused', 'Only https and ssh.', { ide_code: 'S210' })
    }
    await address('http://example.com/acme/web')
    await type('~/shops/web')
    await press('Enter')
    expect(toast()).toMatchObject({ description: 'Only https and ssh.' })
    expect(callsOf('shell::fs::mkdir')).toEqual([])
  })

  const lateRefusal = async () => {
    let refuse: () => void = () => {}
    engine.answers['harness::projects::clone'] = (input: {
      second_copy?: boolean
      path: string
    }) =>
      input.second_copy
        ? { revision: 2, project: project('prj_two', input.path) }
        : new Promise((_, reject) => {
            refuse = () =>
              reject(
                refusal('repository_exists', 'It is here already.', {
                  project_id: 'web',
                  project_name: 'web',
                }),
              )
          })
    await address('acme/web', { projects: [project('web', '/srv/web')] })
    await press('Enter')
    return async () => {
      refuse()
      await settle()
    }
  }

  it('says nothing about another repository when an answer is late', async () => {
    const refuse = await lateRefusal()
    await goBack()
    await type('acme/other')
    await press('Enter')
    await refuse()
    expect(shown()).toContain('acme/other')
    expect(shown()).not.toContain('has this repository already')
    expect(toasts.add).not.toHaveBeenCalled()
  })

  it('offers both in the corner once the page is closed', async () => {
    const refuse = await lateRefusal()
    await close()
    await refuse()
    expect(toast()).toMatchObject({
      title: '“web” has this repository already',
      actionProps: { children: 'Open web' },
    })
    toast().actionProps.onClick()
    expect(spies.openExistingProject).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'web' }),
    )
    toast().data.secondaryActionProps.onClick()
    await settle()
    expect(callsOf('harness::projects::clone')[1]).toMatchObject({
      url: 'https://github.com/acme/web.git',
      second_copy: true,
    })
    expect(spies.openProject).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'prj_two' }),
      '/home/ada/web',
    )
  })

  it('stops at the next page while Enter is held', async () => {
    await open()
    await click(row('Git URL'))
    await type('acme/web')
    await press('Enter')
    await press('Enter', { repeat: true })
    expect(field().value).toBe('~/web')
    expect(callsOf('harness::projects::clone')).toHaveLength(0)
  })

  it('fetches older versions later only when asked to', async () => {
    await address('acme/web')
    await press('ArrowDown')
    await press('Enter')
    await press('Enter', { ctrlKey: true })
    expect(callsOf('harness::projects::clone')[0]).toMatchObject({
      older_files_later: true,
    })
  })
})

describe('a service', () => {
  const list = [
    {
      nameWithOwner: 'acme/old',
      url: 'https://github.com/acme/old',
      pushedAt: '2024-01-01T00:00:00Z',
    },
    {
      nameWithOwner: 'acme/web',
      url: 'https://github.com/acme/web',
      pushedAt: '2026-01-01T00:00:00Z',
    },
  ]
  beforeEach(() => {
    engine.answers['github::repo::list'] = () => ({ value: list })
    engine.answers['github::repo::view'] = () => ({ value: list[1] })
  })

  it('lists the account’s repositories, newest first, with search', async () => {
    await open()
    await click(row('GitHub repository'))
    expect(field().placeholder).toBe('Enter GitHub repository (owner/repo)')
    expect(rows()).toEqual(['acme/web', 'acme/old'])
    await type('old')
    expect(rows()).toEqual(['acme/old'])
    await click(row('acme/old'))
    expect(field().value).toBe('~/old')
    expect(callsOf('github::repo::view')).toHaveLength(0)
  })

  it('looks up what was typed', async () => {
    await open()
    await click(row('GitHub repository'))
    await type('acme/web')
    await press('Enter')
    expect(callsOf('github::repo::view')).toEqual([
      { repo: 'acme/web', project: 'acme/web' },
    ])
    expect(field().value).toBe('~/web')
  })

  it('drops the answer of a lookup that was typed over', async () => {
    let answer: (value: unknown) => void = () => {}
    engine.answers['github::repo::view'] = () =>
      new Promise((resolve) => {
        answer = resolve
      })
    await open()
    await click(row('GitHub repository'))
    await type('acme/web')
    await press('Enter')
    expect(button('Lookup')?.textContent).toContain('Working')
    await type('acme/other')
    answer({ value: list[1] })
    await settle()
    expect(field().value).toBe('acme/other')
  })

  it('looks up the repository of an address', async () => {
    await open()
    await click(row('GitHub repository'))
    await type('https://github.com/acme/web/blob/main/@acme/ui.ts')
    await press('Enter')
    expect(callsOf('github::repo::view')[0]).toMatchObject({ repo: 'acme/web' })
    expect(field().value).toBe('~/web')
  })

  it('says when an address is another service’s', async () => {
    await open()
    await click(row('GitHub repository'))
    await type('https://example.com/acme/web')
    await press('Enter')
    expect(toast()).toMatchObject({ title: 'Repository lookup failed' })
    expect(callsOf('github::repo::view')).toHaveLength(0)
  })

  it('answers a self-hosted service by where its repositories are', async () => {
    const mine = {
      path_with_namespace: 'team/web',
      web_url: 'https://git.acme.test/team/web',
      last_activity_at: '2026-01-01T00:00:00Z',
    }
    engine.answers['gitlab::repo::list'] = () => ({ projects: [mine] })
    engine.answers['gitlab::repo::view'] = () => mine
    await open({
      capabilities: {
        ...FULL,
        repositorySources: [
          { worker: 'gitlab', canList: true, canSearch: false },
        ],
      },
    })
    await click(row('GitLab repository'))
    await type('https://github.com/acme/web')
    await press('Enter')
    expect(toast()).toMatchObject({
      title: 'Repository lookup failed',
      description:
        'This is not the address of a GitLab repository. Clone it with Git URL.',
    })
    expect(callsOf('gitlab::repo::view')).toHaveLength(0)
    await type('https://git.acme.test/team/web/-/tree/main')
    await press('Enter')
    expect(callsOf('gitlab::repo::view')[0]).toMatchObject({
      project: 'team/web',
    })
    expect(field().value).toBe('~/web')
  })

  it('searches for words, not addresses', async () => {
    engine.answers['github::search::repos'] = () => ({ value: [] })
    await open({
      capabilities: {
        ...FULL,
        repositorySources: [
          { worker: 'github', canList: true, canSearch: true },
        ],
      },
    })
    await click(row('GitHub repository'))
    await type('https://ada:key@github.com/acme/web')
    // The list shows the repository the address is about.
    expect(rows()).toEqual(['acme/web'])
    await settle(350)
    await type('https://ada:key')
    await settle(350)
    await type('shop')
    await settle(350)
    expect(callsOf('github::search::repos').map(({ query }) => query)).toEqual([
      'acme/web',
      'shop',
    ])
  })

  it('says when only the owner was typed', async () => {
    await open()
    await click(row('GitHub repository'))
    await type('acme/')
    await press('Enter')
    expect(toast()).toMatchObject({ title: 'Repository name incomplete' })
  })
})

describe('a new project', () => {
  it('needs only a name, and says where it goes', async () => {
    await open({ projectsFolder: '~/code' })
    await click(row('New project'))
    expect(shown()).toContain('Goes in ~/code')
    await type('Größe & Büro')
    expect(shown()).toContain('Creates ~/code/grosse-buro')
    await press('Enter')
    expect(callsOf('harness::projects::create-new')).toEqual([
      {
        name: 'Größe & Büro',
        folder: '/home/ada/code',
        key: expect.any(String),
      },
    ])
    expect(toast()).toMatchObject({
      type: 'success',
      title: 'Created Größe & Büro',
    })
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('goes to another folder for this one, and keeps the name', async () => {
    await open()
    await click(row('New project'))
    await type('notes')
    await click(row('Folder'))
    expect(field().value).toBe('~/')
    await type('~/music/')
    await press('Enter')
    expect(field().value).toBe('notes')
    expect(shown()).toContain('Creates /home/ada/music/notes')
    await press('Enter')
    expect(callsOf('harness::projects::create-new')[0]).toMatchObject({
      name: 'notes',
      folder: '/home/ada/music',
    })
  })

  it('keeps the place chosen for it after going back', async () => {
    await open()
    await click(row('New project'))
    await click(row('Folder'))
    await type('~/music')
    await press('Enter')
    await goBack()
    await click(row('New project'))
    expect(shown()).toContain('Goes in /home/ada/music')
  })

  it('says why there is no first commit; the project is there', async () => {
    engine.answers['harness::projects::create-new'] = () => ({
      revision: 2,
      project: project('notes', '/home/ada/notes'),
      commit_failure: { reason: 'no_identity', message: 'Set user.name.' },
    })
    await open()
    await click(row('New project'))
    await type('notes')
    await press('Enter')
    expect(toast()).toMatchObject({
      type: 'warning',
      title: 'Created notes without a first commit',
      description: expect.stringContaining('Set user.name.'),
    })
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('leads to an existing one', async () => {
    await open()
    await click(row('New project'))
    await click(row('Add existing project'))
    expect(rows()).toContain('Git URL')
  })
})
