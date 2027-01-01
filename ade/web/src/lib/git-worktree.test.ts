import { describe, expect, it } from 'vitest'
import { readGitSummary } from './chat-aside'

/** What `readGitSummary` makes of one answer to its `rev-parse` call. */
async function read(revParse: string) {
  const calls: string[][] = []
  const call = (async (fn: string, payload?: Record<string, unknown>) => {
    if (fn !== 'shell::exec') return { repository: null, host: null }
    const args = payload?.args as string[]
    calls.push(args)
    if (args.includes('status')) return { exit_code: 0, stdout: '## main\n' }
    if (args.includes('rev-parse')) return { exit_code: 0, stdout: revParse }
    return { exit_code: 1, stdout: '' }
  }) as Parameters<typeof readGitSummary>[0]
  return { summary: await readGitSummary(call, '/work/x'), calls }
}

// Each answer has the form git gives for such a folder.
describe('the main checkout of a worktree', () => {
  it.each([
    [
      'a worktree, from any folder in it',
      '/work/fix\ntrue\n/work/shop/.git/worktrees/fix\n/work/shop/.git\n',
      '/work/shop',
    ],
    [
      'paths with spaces',
      '/work/a fix\ntrue\n/work/my shop/.git/worktrees/a fix\n/work/my shop/.git\n',
      '/work/my shop',
    ],
    [
      'a bare main repository, which has no checkout',
      '/work/fix\ntrue\n/work/shop.git/worktrees/fix\n/work/shop.git\n',
      '/work/shop.git',
    ],
  ])('names it for %s', async (_case, revParse, main) => {
    const { summary } = await read(revParse)
    expect(summary?.worktreeOf).toBe(main)
    expect(summary?.root).toBe(revParse.split('\n')[0])
  })

  it.each([
    ['an ordinary checkout', '/work/shop\ntrue\n.git\n.git\n'],
    [
      'a folder inside an ordinary checkout',
      '/work/shop\ntrue\n/work/shop/.git\n../.git\n',
    ],
    [
      'a submodule',
      '/work/shop/lib\ntrue\n/work/shop/.git/modules/lib\n/work/shop/.git/modules/lib\n',
    ],
    [
      'a submodule inside a worktree',
      '/work/fix/lib\ntrue\n/work/shop/.git/worktrees/fix/modules/lib\n/work/shop/.git/worktrees/fix/modules/lib\n',
    ],
    [
      'a git too old for --git-common-dir, which prints the flag back',
      '/work/fix\ntrue\n/work/shop/.git/worktrees/fix\n--git-common-dir\n',
    ],
    ['an answer with the top folder only', '/work/shop\n'],
    [
      'a worktree of a submodule, where git names its internal folder',
      '/work/lib-fix\ntrue\n/work/shop/.git/modules/lib/worktrees/lib-fix\n/work/shop/.git/modules/lib\n',
    ],
  ])('stays null for %s', async (_case, revParse) => {
    const { summary } = await read(revParse)
    expect(summary?.worktreeOf).toBeNull()
    expect(summary?.root).toBe(revParse.split('\n')[0])
  })

  it('keeps the whole path of a folder with a line break in its name', async () => {
    const { summary } = await read(
      '/work/one\na\ntrue\n/work/shop/.git/worktrees/a\n/work/shop/.git\n',
    )
    expect(summary?.root).toBe('/work/one\na')
    expect(summary?.worktreeOf).toBe('/work/shop')
  })

  it('keeps the top folder of a folder inside a git dir', async () => {
    const { summary } = await read('/work/shop/lib\nfalse\n.\n.\n')
    expect(summary?.root).toBe('/work/shop/lib')
  })

  it('asks in the call that reads the top folder', async () => {
    const { calls } = await read('/work/shop\ntrue\n.git\n.git\n')
    expect(calls.filter((args) => args.includes('rev-parse'))).toHaveLength(1)
  })
})
