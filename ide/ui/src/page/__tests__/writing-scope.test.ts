import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { inMainCheckout, projectAt, writingScope } from '../writing-scope'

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

describe('the main checkout of a worktree', () => {
  it('keeps the folder inside it', () => {
    const worktree = '/trees/fix\n/code/app/.git/worktrees/fix\n'
    expect(inMainCheckout('/trees/fix', worktree)).toBe('/code/app')
    expect(inMainCheckout('/trees/fix/web', worktree)).toBe('/code/app/web')
  })

  it('is nothing for the main checkout itself, a bare repository and a submodule', () => {
    expect(inMainCheckout('/code/app', '/code/app\n/code/app/.git')).toBeNull()
    expect(inMainCheckout('/trees/fix', '/trees/fix\n/code/app.git/worktrees/fix')).toBeNull()
    expect(inMainCheckout('/trees/fix/sub', '/trees/fix/sub\n/code/app/.git/worktrees/fix/modules/sub')).toBeNull()
  })
})

const PATHS = '/trees/fix\n/code/app/.git/worktrees/fix\n'
const missing = Object.assign(new Error('Function not found'), { code: 'function_not_found' })
const failed = Object.assign(new Error('the engine is restarting'), { code: 'timeout' })

type Git = { exit_code: number | null; stdout?: string; timed_out?: boolean }

/** An engine with these answers; an error is thrown. */
function engine({
  projects = { version: 2, projects: PROJECTS } as unknown,
  paths = { exit_code: 0, stdout: PATHS } as Git | Error,
  repository = 'ada/app' as string | null | Error,
}) {
  const ran: string[] = []
  const call = async (id: string, payload: { args?: string[]; path?: string }) => {
    if (id === 'shell::scm::repository') {
      expect(payload).toEqual({ path: expect.stringMatching(/^\//) })
      if (repository instanceof Error) throw repository
      return { repository }
    }
    const [flag, command] = payload.args ?? []
    if (id === 'shell::exec') {
      expect(flag).toBe('--no-optional-locks')
      ran.push(command)
    }
    const answer = id === 'harness::projects::list' ? projects : paths
    if (answer instanceof Error) throw answer
    return answer
  }
  return { host: { iii: { call } } as unknown as Host, ran }
}

describe('the scope of a text', () => {
  const scope = (answers: Parameters<typeof engine>[0], root = '/trees/fix') => writingScope(engine(answers).host, root)

  it('spells a repository in one way, however its address was typed', async () => {
    expect(await scope({ projects: missing, repository: 'Ada/App' })).toEqual(['repo:ada/app'])
  })

  it('goes from the project to the repository, in a worktree too', async () => {
    expect(await scope({})).toEqual(['project:prj_app', 'repo:ada/app'])
  })

  it('prefers a project of the worktree itself', async () => {
    const own = { version: 2, projects: [...PROJECTS, { id: 'prj_fix', folders: ['/trees/fix'] }] }
    const { host, ran } = engine({ projects: own })
    expect(await writingScope(host, '/trees/fix')).toEqual(['project:prj_fix', 'repo:ada/app'])
    expect(ran).toEqual([])
  })

  it('leaves out what is not there: a harness, projects, a remote', async () => {
    expect(await scope({ projects: missing })).toEqual(['repo:ada/app'])
    expect(await scope({ projects: { projects: [{ path: '/code' }] } }, '/code')).toEqual(['repo:ada/app'])
    expect(await scope({ repository: null })).toEqual(['project:prj_app'])
    expect(await scope({ projects: missing, repository: null })).toEqual([])
  })

  it('fails with the reason when something that may be there cannot be read', async () => {
    await expect(scope({ projects: failed })).rejects.toThrow(/project can't be read.*the engine is restarting/)
    await expect(scope({ paths: { exit_code: 128 } })).rejects.toThrow(/project can't be read.*git ended with 128/)
    await expect(scope({ repository: failed })).rejects.toThrow(/repository can't be read.*the engine is restarting/)
    await expect(scope({ paths: { exit_code: null, timed_out: true } })).rejects.toThrow(/project.*took too long/)
  })
})
