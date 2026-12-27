import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { inMainCheckout, projectAt, repositoryOf, writingScope } from '../writing-scope'

// The real one is supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui/format', () => ({
  errorCode: (error: { code?: string }) => error.code,
  errorMessage: (error: { message: string }) => error.message,
}))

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

const PATHS = '/trees/fix\n/code/app/.git/worktrees/fix\n/code/app/.git\n'
const REMOTE = 'git@github.com:ada/app.git\n'
const missing = Object.assign(new Error('Function not found'), { code: 'function_not_found' })
const failed = Object.assign(new Error('the engine is restarting'), { code: 'timeout' })

type Git = { exit_code: number | null; stdout?: string; timed_out?: boolean }

/** An engine with these answers; an error is thrown. */
function engine({
  projects = { version: 2, projects: PROJECTS } as unknown,
  paths = { exit_code: 0, stdout: PATHS } as Git | Error,
  remote = { exit_code: 0, stdout: REMOTE } as Git | Error,
}) {
  const ran: string[] = []
  const call = async (id: string, payload: { args?: string[] }) => {
    const [flag, command] = payload.args ?? []
    if (id === 'shell::exec') {
      expect(flag).toBe('--no-optional-locks')
      ran.push(command)
    }
    const answer = id === 'harness::projects::list' ? projects : command === 'rev-parse' ? paths : remote
    if (answer instanceof Error) throw answer
    return answer
  }
  return { host: { iii: { call } } as unknown as Host, ran }
}

describe('the scope of a text', () => {
  const scope = (answers: Parameters<typeof engine>[0], root = '/trees/fix') => writingScope(engine(answers).host, root)

  it('goes from the project to the repository, in a worktree too', async () => {
    expect(await scope({})).toEqual(['project:prj_app', 'repo:ada/app'])
  })

  it('prefers a project of the worktree itself', async () => {
    const own = { version: 2, projects: [...PROJECTS, { id: 'prj_fix', folders: ['/trees/fix'] }] }
    const { host, ran } = engine({ projects: own })
    expect(await writingScope(host, '/trees/fix')).toEqual(['project:prj_fix', 'repo:ada/app'])
    expect(ran).toEqual(['config'])
  })

  it('leaves out what is not there: a harness, projects, a remote', async () => {
    expect(await scope({ projects: missing })).toEqual(['repo:ada/app'])
    expect(await scope({ projects: { projects: [{ path: '/code' }] } }, '/code')).toEqual(['repo:ada/app'])
    expect(await scope({ remote: { exit_code: 1, stdout: '' } })).toEqual(['project:prj_app'])
    expect(await scope({ projects: missing, remote: { exit_code: 0, stdout: '/srv/app.git\n' } })).toEqual([])
  })

  it('fails with the reason when something that may be there cannot be read', async () => {
    await expect(scope({ projects: failed })).rejects.toThrow(/project can't be read.*the engine is restarting/)
    await expect(scope({ paths: { exit_code: 128 } })).rejects.toThrow(/project can't be read.*git ended with 128/)
    await expect(scope({ remote: failed })).rejects.toThrow(/repository can't be read.*the engine is restarting/)
    await expect(scope({ remote: { exit_code: null, timed_out: true } })).rejects.toThrow(/repository.*took too long/)
  })
})
