import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { inMainCheckout, projectAt, repositoryOf, writingScope } from '../writing-scope'

const PROJECTS = [
  { id: 'prj_all', folders: ['/code'] },
  { id: 'prj_app', folders: ['/docs/app', '/code/app'] },
]

describe('the project of a folder', () => {
  it('is the one whose folder is the closest around it', () => {
    expect(projectAt(PROJECTS, '/code/app/web')).toBe('prj_app')
    expect(projectAt(PROJECTS, '/code/app')).toBe('prj_app')
    expect(projectAt(PROJECTS, '/code/apples')).toBe('prj_all')
    expect(projectAt(PROJECTS, '/elsewhere')).toBeNull()
    expect(projectAt([{ id: 'prj_root', folders: ['/'] }], '/elsewhere')).toBe('prj_root')
  })
})

describe('the repository of a remote', () => {
  it('is its owner and name, without the rest of the address', () => {
    for (const address of [
      'https://github.com/ada/app.git',
      'https://github.com/ada/app/',
      'https://ada:made-up-password@github.com/ada/app.git',
      'ssh://git@github.com:22/ada/app.git',
      'git@github.com:ada/app.git',
      'work:ada/app',
    ]) {
      expect(repositoryOf(address), address).toBe('ada/app')
    }
    expect(repositoryOf('git@gitlab.com:group/team/app.git')).toBe('group/team/app')
  })

  it('is nothing for a folder or an address it cannot read', () => {
    for (const address of ['', '/srv/git/ada/app.git', '../ada/app', 'file:///srv/ada/app', 'C:\\ada\\app', 'C:/ada/app']) {
      expect(repositoryOf(address), address).toBeNull()
    }
    expect(repositoryOf('https://github.com/ada/app?token=made-up')).toBeNull()
    expect(repositoryOf('https://github.com/app')).toBeNull()
  })
})

describe('the main checkout of a worktree', () => {
  it('keeps the folder inside it', () => {
    const worktree = '/trees/fix\n/code/app/.git/worktrees/fix\n/code/app/.git\n'
    expect(inMainCheckout('/trees/fix', worktree)).toBe('/code/app')
    expect(inMainCheckout('/trees/fix/web', worktree)).toBe('/code/app/web')
  })

  it('is nothing for the main checkout itself, a bare repository and an old git', () => {
    expect(inMainCheckout('/code/app', '/code/app\n/code/app/.git\n/code/app/.git')).toBeNull()
    expect(inMainCheckout('/trees/fix', '/trees/fix\n/code/app.git/worktrees/fix\n/code/app.git')).toBeNull()
    expect(inMainCheckout('/trees/fix', '/trees/fix\n/x/.git\n--path-format=absolute\n.git')).toBeNull()
  })
})

/** An engine with these answers; whatever has none fails. */
function engine(answers: { projects?: unknown; paths?: string; remote?: string }): Host {
  const call = async (id: string, payload: { args?: string[] }) => {
    if (id === 'harness::projects::list' && answers.projects !== undefined) return answers.projects
    const stdout = payload.args?.includes('rev-parse') ? answers.paths : answers.remote
    if (id !== 'shell::exec' || stdout === undefined) throw new Error(`no ${id}`)
    return { exit_code: 0, stdout, stderr: '' }
  }
  return { iii: { call } } as unknown as Host
}

describe('the scope of a text', () => {
  const paths = '/trees/fix\n/code/app/.git/worktrees/fix\n/code/app/.git\n'
  const projects = { version: 2, projects: PROJECTS }
  const remote = 'git@github.com:ada/app.git\n'

  it('goes from the project to the repository, in a worktree too', async () => {
    expect(await writingScope(engine({ projects, paths, remote }), '/trees/fix')).toEqual(['project:prj_app', 'repo:ada/app'])
  })

  it('prefers a project of the worktree itself', async () => {
    const own = { version: 2, projects: [...PROJECTS, { id: 'prj_fix', folders: ['/trees/fix'] }] }
    expect(await writingScope(engine({ projects: own, paths }), '/trees/fix')).toEqual(['project:prj_fix'])
  })

  it('leaves out what cannot be read', async () => {
    expect(await writingScope(engine({ paths, remote }), '/trees/fix')).toEqual(['repo:ada/app'])
    expect(await writingScope(engine({ projects: { projects: [{ path: '/code' }] }, paths }), '/code')).toEqual([])
    expect(await writingScope(engine({}), '/code')).toEqual([])
  })
})
