/* The commit box against a real git: files a stash or a merge left in
   conflict, and the commit that ends a merge. Outside `src` because it
   drives git through node APIs (see git-host.ts). */

import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { entryPaths } from '../src/page/commit-tree'
import { gitComparison, isConflicted } from '../src/page/git'
import { gitCommitChanges, gitDiscard } from '../src/page/git-actions'
import { commit, env, host, setAfterGit, sh } from './git-host'

let dir: string
let repo: string

const write = (file: string, content: string) => writeFileSync(join(repo, file), content)
const status = () => sh(repo, 'status', '--porcelain')
const head = (file: string) => sh(repo, 'show', `HEAD:${file}`)
/** git, where a conflict (exit 1) is what the test wants. */
const conflicting = (...args: string[]) => {
  const out = spawnSync('git', args, { cwd: repo, env, encoding: 'utf8' })
  expect(out.stdout).toContain('CONFLICT')
}
const commitPaths = (paths: string[], options: { amend?: boolean; root?: string; author?: string } = {}) =>
  gitCommitChanges(host, options.root ?? repo, {
    message: 'from the box',
    paths,
    amend: options.amend ?? false,
    signOff: false,
    noVerify: false,
    author: options.author ?? '',
  })
/** A commit git refuses once everything is staged: nobody goes by that name. */
const refused = (paths: string[], root?: string) =>
  expect(commitPaths(paths, { author: 'nobody', root })).rejects.toThrow()
/** The panel's rows, as `path:status`, a `!` before one in conflict. */
async function rows(): Promise<string[]> {
  const state = await gitComparison(host, repo, 'uncommitted')
  if (state.kind !== 'ready') throw new Error(state.kind)
  return state.changes.map((entry) => `${isConflicted(entry) ? '!' : ''}${entry.path}:${entry.status}`).sort()
}
/** Every row's paths, as when all of them are ticked. */
async function everything(): Promise<string[]> {
  const state = await gitComparison(host, repo, 'uncommitted')
  if (state.kind !== 'ready') throw new Error(state.kind)
  return entryPaths(state.changes)
}

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-conflicts-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  setAfterGit(null)
  repo = join(dir, 'repo')
  mkdirSync(join(repo, 'sub'), { recursive: true })
  sh(dir, 'init', '-q', '-b', 'main', repo)
  for (const file of ['a.txt', 'b.txt', 'gone.txt', 'old.txt', 'sub/s.txt']) write(file, `${file}\nbase\n`)
  sh(repo, 'add', '.')
  sh(repo, 'commit', '-q', '-m', 'base')
})

afterEach(() => rmSync(dir, { recursive: true, force: true }))

/** a.txt in conflict after a stash pop, b.txt changed by the stash too. */
function stashConflict() {
  write('a.txt', 'mine\n')
  write('b.txt', 'mine\n')
  sh(repo, 'stash')
  commit(repo, 'a.txt', 'theirs\n', 'theirs')
  conflicting('stash', 'pop')
}

/** A merge of `side` that stops on a.txt, and also changes b.txt, deletes
    gone.txt, renames old.txt and adds new.txt. */
function mergeConflict() {
  sh(repo, 'switch', '-q', '-c', 'side')
  write('a.txt', 'side\n')
  write('b.txt', 'side\n')
  write('new.txt', 'side\n')
  sh(repo, 'rm', '-q', 'gone.txt')
  sh(repo, 'mv', 'old.txt', 'renamed.txt')
  sh(repo, 'add', '.')
  sh(repo, 'commit', '-q', '-m', 'side')
  sh(repo, 'switch', '-q', 'main')
  commit(repo, 'a.txt', 'main\n', 'main')
  conflicting('merge', 'side')
}

describe('after a stash that conflicts', () => {
  it('refuses a file with its markers in it and leaves everything as it was', async () => {
    stashConflict()
    expect(await rows()).toEqual(['!a.txt:modified', 'b.txt:modified'])
    const before = [status(), sh(repo, 'rev-parse', 'HEAD')]
    await expect(commitPaths(['a.txt', 'b.txt'])).rejects.toThrow('a.txt still has conflict markers')
    expect([status(), sh(repo, 'rev-parse', 'HEAD')]).toEqual(before)
  })

  it('commits the other files, and the resolved one once it is ticked', async () => {
    stashConflict()
    await commitPaths(['b.txt'])
    expect(status()).toBe('UU a.txt')
    write('a.txt', 'both\n')
    await commitPaths(['a.txt'])
    expect(head('a.txt')).toBe('both')
    expect(status()).toBe('')
  })

  it('says what to do with a file settled to what HEAD has, when it is ticked alone', async () => {
    stashConflict()
    write('a.txt', 'theirs\n')
    await expect(commitPaths(['a.txt'])).rejects.toThrow('If one is still in conflict, roll it back to settle it')
    expect(await rows()).toContain('!a.txt:modified')
    await gitDiscard(host, repo, [{ path: 'a.txt', status: 'modified', staged: false }])
    expect(await rows()).toEqual(['b.txt:modified'])
  })

  it('commits past a file that neither side has any more', async () => {
    write('a.txt', 'mine\n')
    sh(repo, 'stash')
    sh(repo, 'rm', '-q', 'a.txt')
    sh(repo, 'commit', '-q', '-m', 'without a')
    conflicting('stash', 'pop')
    rmSync(join(repo, 'a.txt'))
    expect(await rows()).toEqual([])
    write('b.txt', 'mine\n')
    await commitPaths(['b.txt'])
    expect(status()).toBe('')
    expect(head('b.txt')).toBe('mine')
  })

  it('refuses a half-resolved file, one git calls binary, and one with longer markers', async () => {
    write('.gitattributes', 'a.txt -diff\nb.txt conflict-marker-size=10\n')
    sh(repo, 'add', '.')
    sh(repo, 'commit', '-q', '-m', 'attributes')
    write('a.txt', 'mine\n')
    write('b.txt', 'mine\n')
    sh(repo, 'stash')
    write('a.txt', 'theirs\n')
    write('b.txt', 'theirs\n')
    sh(repo, 'commit', '-q', '-a', '-m', 'theirs')
    conflicting('stash', 'pop')
    expect(readFileSync(join(repo, 'b.txt'), 'utf8')).toContain('<<<<<<<<<< ')
    await expect(commitPaths(['a.txt', 'b.txt'])).rejects.toThrow('a.txt and b.txt still have conflict markers')
    write('a.txt', 'both\n>>>>>>> Stashed changes\n')
    await expect(commitPaths(['a.txt'])).rejects.toThrow('a.txt still has conflict markers')
  })

  it('takes a heading underline, markers HEAD already has, and a file git add settled', async () => {
    const guide = 'Guide\n=======\n\n<<<<<<< ours\n=======\n>>>>>>> theirs\n'
    commit(repo, 'a.txt', guide, 'a guide about conflicts')
    write('a.txt', `${guide}mine\n`)
    sh(repo, 'stash')
    commit(repo, 'a.txt', `${guide}theirs\n`, 'theirs')
    conflicting('stash', 'pop')
    write('a.txt', `${guide}both\n\nMore\n=======\n`)
    await commitPaths(['a.txt'])
    expect(status()).toBe('')

    sh(repo, 'stash', 'drop')
    stashConflict()
    sh(repo, 'add', 'a.txt')
    await commitPaths(['a.txt'])
    expect(head('a.txt')).toContain('<<<<<<<')
  })
})

describe('file names and filters', () => {
  it('leaves a conflict alone whose name a ticked one matches as a pattern', async () => {
    const both = (content: string) => {
      write('[id].ts', content)
      write('i.ts', content)
      sh(repo, 'add', '.')
    }
    both('base\n')
    sh(repo, 'commit', '-q', '-m', 'pages')
    both('mine\n')
    sh(repo, 'stash')
    both('theirs\n')
    sh(repo, 'commit', '-q', '-m', 'theirs')
    conflicting('stash', 'pop')
    write('[id].ts', 'both\n')
    await commitPaths(['[id].ts'])
    expect(status()).toBe('UU i.ts')
    expect(head('i.ts')).toBe('theirs')
  })

  it('looks at the file on disk when a filter changes what git stores', async () => {
    stashConflict()
    write('.gitattributes', 'a.txt filter=pointer\n')
    sh(repo, 'config', 'filter.pointer.clean', 'cat >/dev/null; echo pointer')
    await expect(commitPaths(['a.txt'])).rejects.toThrow('a.txt still has conflict markers')
    write('a.txt', 'both\n')
    await commitPaths(['a.txt'])
    expect(head('a.txt')).toBe('pointer')
  })
})

/** Both sides rename a.txt, and with `edited` they change the same line. */
function renamedTwice(edited: boolean) {
  const lines = (tenth: string) => Array.from({ length: 20 }, (_, i) => `${i === 10 ? tenth : i}\n`).join('')
  write('a.txt', lines('ten'))
  sh(repo, 'commit', '-q', '-a', '-m', 'long')
  sh(repo, 'switch', '-q', '-c', 'side')
  sh(repo, 'mv', 'a.txt', 'one.txt')
  if (edited) write('one.txt', lines('one'))
  sh(repo, 'commit', '-q', '-a', '-m', 'one')
  sh(repo, 'switch', '-q', 'main')
  sh(repo, 'mv', 'a.txt', 'two.txt')
  if (edited) write('two.txt', lines('two'))
  sh(repo, 'commit', '-q', '-a', '-m', 'two')
}

describe('during a merge', () => {
  it('ends the merge with everything ticked: changes, deletions, renames and new files', async () => {
    mergeConflict()
    expect(await rows()).toEqual([
      '!a.txt:modified',
      'b.txt:modified',
      'gone.txt:deleted',
      'new.txt:added',
      'renamed.txt:renamed',
    ])
    write('a.txt', 'both\n')
    await commitPaths(await everything())
    expect(sh(repo, 'rev-list', '--parents', '-n1', 'HEAD').split(' ')).toHaveLength(3)
    expect(head('a.txt')).toBe('both')
    expect(sh(repo, 'ls-tree', '-r', '--name-only', 'HEAD').split('\n')).toEqual([
      'a.txt',
      'b.txt',
      'new.txt',
      'renamed.txt',
      'sub/s.txt',
    ])
    expect(status()).toBe('')
  })

  it('names what is missing instead of committing less or more than was ticked', async () => {
    mergeConflict()
    const all = await everything()
    await expect(commitPaths(all.filter((path) => path !== 'a.txt'))).rejects.toThrow(
      'a merge is committed whole, and a.txt is still in conflict: resolve and tick it first',
    )
    write('a.txt', 'both\n')
    await expect(commitPaths(['a.txt', 'b.txt'])).rejects.toThrow('gone.txt, new.txt and 2 more belong to it')
    await expect(commitPaths(all, { amend: true })).rejects.toThrow('a merge is under way')
    expect(status()).toContain('UU a.txt')
  })

  it('records what is on disk, also for files that are back to HEAD there', async () => {
    mergeConflict()
    write('a.txt', 'both\n')
    write('b.txt', 'b.txt\nbase\n')
    rmSync(join(repo, 'new.txt'))
    expect(await rows()).toEqual(['!a.txt:modified', 'gone.txt:deleted', 'renamed.txt:renamed'])
    await commitPaths(await everything())
    expect(status()).toBe('')
    expect(head('b.txt')).toBe('b.txt\nbase')
  })

  it('takes a deletion whose file is still there, ignored', async () => {
    write('.env', 'one\n')
    sh(repo, 'add', '.env')
    sh(repo, 'commit', '-q', '-m', 'env')
    sh(repo, 'switch', '-q', '-c', 'side')
    sh(repo, 'rm', '-q', '.env')
    write('.gitignore', '.env\n')
    write('a.txt', 'side\n')
    sh(repo, 'add', '.')
    sh(repo, 'commit', '-q', '-m', 'side')
    sh(repo, 'switch', '-q', 'main')
    commit(repo, 'a.txt', 'main\n', 'main')
    conflicting('merge', 'side')
    write('.env', 'local\n')
    write('a.txt', 'both\n')
    await commitPaths(['.env', '.gitignore', 'a.txt'])
    expect(status()).toBe('')
    expect(readFileSync(join(repo, '.env'), 'utf8')).toBe('local\n')
  })

  it('leaves an unticked change of your own out of the merge commit', async () => {
    write('sub/s.txt', 'my own\n')
    mergeConflictWithout('sub/s.txt')
    write('a.txt', 'both\n')
    await commitPaths((await everything()).filter((path) => path !== 'sub/s.txt'))
    expect(status()).toBe('M sub/s.txt')
    expect(head('sub/s.txt')).toContain('base')
  })

  it('lists a file resolved to HEAD, and commits a merge that changes nothing', async () => {
    sh(repo, 'switch', '-q', '-c', 'side')
    commit(repo, 'a.txt', 'side\n', 'side')
    sh(repo, 'switch', '-q', 'main')
    commit(repo, 'a.txt', 'main\n', 'main')
    conflicting('merge', 'side')
    write('a.txt', 'main\n')
    expect(await rows()).toEqual(['!a.txt:modified'])
    await commitPaths(['a.txt'])
    expect(sh(repo, 'rev-list', '--parents', '-n1', 'HEAD').split(' ')).toHaveLength(3)
    expect(status()).toBe('')
  })

  it('works from a subfolder', async () => {
    sh(repo, 'switch', '-q', '-c', 'side')
    commit(repo, 'sub/s.txt', 'side\n', 'side')
    sh(repo, 'switch', '-q', 'main')
    commit(repo, 'sub/s.txt', 'main\n', 'main')
    conflicting('merge', 'side')
    const root = join(repo, 'sub')
    await expect(commitPaths(['s.txt'], { root })).rejects.toThrow('s.txt still has conflict markers')
    write('sub/s.txt', 'both\n')
    await commitPaths(['s.txt'], { root })
    expect(status()).toBe('')
  })

  it('settles both names of a file that two sides renamed', async () => {
    renamedTwice(false)
    conflicting('merge', 'side')
    // a.txt is in conflict too, but there is no such file left to settle.
    expect(await rows()).toEqual(['!one.txt:added', '!two.txt:modified'])
    await commitPaths(await everything())
    expect(status()).toBe('')
    expect(sh(repo, 'ls-tree', '--name-only', 'HEAD')).toContain('one.txt')
  })

  it('knows the longer markers git writes when a rename is part of the conflict', async () => {
    renamedTwice(true)
    conflicting('merge', 'side')
    expect(readFileSync(join(repo, 'two.txt'), 'utf8')).toContain('<<<<<<<< ')
    await expect(commitPaths(await everything())).rejects.toThrow('still have conflict markers')
  })

  it('says so when part of the merge lies outside the opened folder', async () => {
    const root = join(repo, 'sub')
    const both = (content: string) => {
      write('a.txt', content)
      write('sub/s.txt', content)
      sh(repo, 'commit', '-q', '-a', '-m', content.trim())
    }
    sh(repo, 'switch', '-q', '-c', 'side')
    both('side\n')
    sh(repo, 'switch', '-q', 'main')
    both('main\n')
    conflicting('merge', 'side')
    write('sub/s.txt', 'both\n')
    const before = status()
    await expect(commitPaths(['s.txt'], { root })).rejects.toThrow('../a.txt is still in conflict: open the top folder')
    expect(status()).toBe(before)
    write('a.txt', 'both\n')
    sh(repo, 'add', 'a.txt')
    await expect(commitPaths(['s.txt'], { root })).rejects.toThrow('also changes a.txt outside this folder')
    await commitPaths(['a.txt', 'sub/s.txt'])
    expect(status()).toBe('')
  })
})

/** mergeConflict, run with an uncommitted change to `file`. */
function mergeConflictWithout(file: string) {
  const own = readFileSync(join(repo, file), 'utf8')
  sh(repo, 'checkout', '--', file)
  mergeConflict()
  write(file, own)
}

/** A submodule `lib` whose new commit is on `side`, with a.txt changed on both.
    Its folder is at the old commit, as `git merge` leaves it. */
function submoduleBump(): string {
  const lib = join(dir, 'lib')
  sh(dir, 'init', '-q', '-b', 'main', lib)
  commit(lib, 'l.txt', 'one\n', 'one')
  sh(repo, '-c', 'protocol.file.allow=always', 'submodule', 'add', '-q', lib, 'lib')
  sh(repo, 'commit', '-q', '-m', 'with lib')
  const own = join(repo, 'lib')
  const old = sh(own, 'rev-parse', 'HEAD')
  commit(own, 'l.txt', 'two\n', 'two')
  const bumped = sh(own, 'rev-parse', 'HEAD')
  sh(repo, 'switch', '-q', '-c', 'side')
  write('a.txt', 'side\n')
  sh(repo, 'commit', '-q', '-a', '-m', 'side')
  sh(repo, 'switch', '-q', 'main')
  sh(own, 'checkout', '-q', old)
  commit(repo, 'a.txt', 'main\n', 'main')
  return bumped
}
const libOf = () => sh(repo, 'rev-parse', 'HEAD:lib')

describe('a submodule', () => {
  it.each(['merge', 'cherry-pick'])('gets the commit the %s brings, not the one its folder is at', async (how) => {
    const bumped = submoduleBump()
    conflicting(how, 'side')
    write('a.txt', 'both\n')
    await expect(commitPaths(['a.txt'])).rejects.toThrow('lib belongs to it: tick it too')
    await commitPaths(await everything())
    expect(libOf()).toBe(bumped)
    expect(head('a.txt')).toBe('both')
  })

  it('gets the commit its folder is at when only the person moved it', async () => {
    const bumped = submoduleBump()
    sh(repo, 'switch', '-q', '-c', 'other', 'main~1')
    commit(repo, 'a.txt', 'other\n', 'other')
    conflicting('merge', 'main')
    write('a.txt', 'both\n')
    sh(join(repo, 'lib'), 'checkout', '-q', bumped)
    await commitPaths(['a.txt', 'lib'])
    expect(libOf()).toBe(bumped)
  })

  it('goes with the merge that removes it', async () => {
    submoduleBump()
    sh(repo, 'switch', '-q', '-c', 'without', 'main')
    sh(repo, 'rm', '-q', 'lib')
    write('a.txt', 'without\n')
    sh(repo, 'commit', '-q', '-a', '-m', 'without lib')
    sh(repo, 'switch', '-q', 'main')
    sh(repo, '-c', 'protocol.file.allow=always', 'submodule', 'update', '-q')
    commit(repo, 'a.txt', 'more\n', 'more')
    conflicting('merge', 'without')
    write('a.txt', 'both\n')
    // git leaves its folder, which is an unversioned row of its own now, unticked.
    expect(existsSync(join(repo, 'lib', 'l.txt'))).toBe(true)
    await commitPaths(['.gitmodules', 'a.txt', 'lib'])
    expect(sh(repo, 'ls-tree', '--name-only', 'HEAD').split('\n')).not.toContain('lib')
  })
})

describe('a cherry-pick', () => {
  it('is ended from the box too', async () => {
    sh(repo, 'switch', '-q', '-c', 'side')
    commit(repo, 'a.txt', 'side\n', 'side')
    sh(repo, 'switch', '-q', 'main')
    commit(repo, 'a.txt', 'main\n', 'main')
    conflicting('cherry-pick', 'side')
    write('a.txt', 'both\n')
    await commitPaths(['a.txt'])
    expect(status()).toBe('')
    expect(spawnSync('git', ['rev-parse', '-q', '--verify', 'CHERRY_PICK_HEAD'], { cwd: repo, env }).status).toBe(1)
  })
})

describe('a revert', () => {
  it('is committed whole, not half of it', async () => {
    write('a.txt', 'two\n')
    write('b.txt', 'two\n')
    sh(repo, 'commit', '-q', '-a', '-m', 'two')
    commit(repo, 'a.txt', 'three\n', 'three')
    conflicting('revert', '--no-edit', 'HEAD~1')
    await expect(commitPaths(['b.txt'])).rejects.toThrow('a revert is committed whole, and a.txt is still in conflict')
    write('a.txt', 'both\n')
    await commitPaths(['a.txt', 'b.txt'])
    expect(status()).toBe('')
    expect(head('b.txt')).toContain('base')
  })
})

describe('a commit git refuses', () => {
  const index = () => sh(repo, 'ls-files', '-s')

  it('leaves half-staged, new and deleted files as they were', async () => {
    write('a.txt', 'staged half\n')
    sh(repo, 'add', 'a.txt')
    write('a.txt', 'staged half\nand the rest\n')
    write('new.txt', 'new\n')
    write('sub/[new].txt', 'new\n')
    rmSync(join(repo, 'gone.txt'))
    const before = [index(), status()]
    await refused(['a.txt', 'new.txt', 'sub/[new].txt', 'gone.txt'])
    expect([index(), status()]).toEqual(before)
    await refused(['[new].txt'], join(repo, 'sub'))
    expect([index(), status()]).toEqual(before)

    await commitPaths(['a.txt', 'new.txt', 'gone.txt'])
    expect(head('a.txt')).toBe('staged half\nand the rest')
    expect(status()).toBe('?? sub/[new].txt')
  })

  it('leaves a file that became a folder, and a folder that became a file', async () => {
    rmSync(join(repo, 'a.txt'))
    mkdirSync(join(repo, 'a.txt'))
    write('a.txt/inside', 'new\n')
    rmSync(join(repo, 'sub'), { recursive: true })
    write('sub', 'a file now\n')
    const before = [index(), status()]
    // Ticked together git refuses them itself; the new one alone it takes.
    await expect(commitPaths(['a.txt', 'a.txt/inside', 'sub', 'sub/s.txt'])).rejects.toThrow()
    expect([index(), status()]).toEqual(before)
    await refused(['a.txt/inside'])
    expect([index(), status()]).toEqual(before)
  })

  it('leaves what a sparse checkout keeps off the disk', async () => {
    sh(repo, 'update-index', '--skip-worktree', 'sub/s.txt')
    rmSync(join(repo, 'sub/s.txt'))
    write('new.txt', 'new\n')
    await refused(['new.txt', 'sub/s.txt'])
    expect(status()).toBe('?? new.txt')
    expect(sh(repo, 'ls-files', '-t', 'sub/s.txt')).toBe('S sub/s.txt')
  })

  it('leaves a conflict open, after a stash and in a merge', async () => {
    stashConflict()
    write('a.txt', 'both\n')
    const stashed = [index(), status()]
    await refused(['a.txt', 'b.txt'])
    expect([index(), status()]).toEqual(stashed)
    sh(repo, 'reset', '-q', '--hard')
    sh(repo, 'stash', 'drop')

    mergeConflict()
    write('a.txt', 'main\n')
    const merging = [index(), status()]
    await refused(await everything())
    expect([index(), status()]).toEqual(merging)
    await commitPaths(await everything())
    expect(status()).toBe('')
  })

  it.each(['sha1', 'sha256'])('works before the first commit (%s)', async (format) => {
    const empty = join(dir, 'empty')
    sh(dir, 'init', '-q', '-b', 'main', `--object-format=${format}`, empty)
    writeFileSync(join(empty, 'first.txt'), 'first\n')
    await refused(['first.txt'], empty)
    expect(sh(empty, 'status', '--porcelain')).toBe('?? first.txt')
    await commitPaths(['first.txt'], { root: empty })
    expect(sh(empty, 'status', '--porcelain')).toBe('')
  })
})

describe('a commit with no conflict', () => {
  it('stages only what git has to be told about', async () => {
    write('a.txt', 'changed\n')
    write('fresh.txt', 'fresh\n')
    const added: string[][] = []
    setAfterGit((args) => {
      if (args[0] === 'add') added.push(args)
    })
    await commitPaths(['a.txt', 'fresh.txt'])
    expect(added).toEqual([['add', '-A', '--', ':(literal)fresh.txt']])
    expect(status()).toBe('')
  })

  it('amends after git revert -n', async () => {
    commit(repo, 'a.txt', 'two\n', 'two')
    commit(repo, 'b.txt', 'two\n', 'three')
    sh(repo, 'revert', '-n', 'HEAD~1')
    await commitPaths(['a.txt'], { amend: true })
    expect(status()).toBe('')
    expect(sh(repo, 'rev-list', '--count', 'HEAD')).toBe('3')
  })

  it('takes a deletion and a rename staged in a terminal', async () => {
    sh(repo, 'rm', '-q', 'gone.txt')
    sh(repo, 'mv', 'old.txt', 'renamed.txt')
    write('b.txt', 'unticked\n')
    await commitPaths(['gone.txt', 'old.txt', 'renamed.txt'])
    expect(status()).toBe('M b.txt')
  })
})
