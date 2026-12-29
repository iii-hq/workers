import { execFileSync } from 'node:child_process'
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import type { IiiClient } from '@/lib/iii-client'
import { changedAtLeast, linesBetween, readFolder } from './turn-changes'

// Git itself answers, in a folder of its own: made-up answers once hid that
// it counts nothing for a new file.
let repo: string
const run = (args: string[], cwd = repo) => {
  try {
    const stdout = execFileSync('git', args, {
      cwd,
      encoding: 'utf8',
      stdio: 'pipe',
      env: { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null' },
    })
    return { exit_code: 0, stdout }
  } catch (error) {
    const { status, stdout } = error as { status: number; stdout: string }
    return { exit_code: status, stdout }
  }
}
const call = (async (id: string, payload: unknown) => {
  if (id === 'shell::exec') {
    const { args, cwd } = payload as { args: string[]; cwd: string }
    return run(args, cwd)
  }
  expect(id).toBe('coder::read-file')
  const { paths } = payload as { paths: { path: string }[] }
  return {
    results: paths.map(({ path }) => {
      try {
        const content = readFileSync(path, 'utf8')
        // The worker's limit for one answer.
        if (content.length > 1024 * 1024)
          return { success: false, error: { code: 'C218' } }
        return { success: true, content }
      } catch {
        return { success: false }
      }
    }),
  }
}) as IiiClient['call']

const text = (count: number, word = 'line') =>
  Array.from({ length: count }, (_, i) => `${word} ${i}\n`).join('')
const write = (path: string, content: string) =>
  writeFileSync(join(repo, path), content)
const commit = () => {
  run(['add', '-A'])
  run([
    ...['-c', 'user.name=Sam', '-c', 'user.email=sam@example.com'],
    ...['commit', '-qm', 'all'],
  ])
}

beforeEach(() => {
  repo = realpathSync(mkdtempSync(join(tmpdir(), 'turn-changes-')))
  run(['init', '-q', '-b', 'main'])
  mkdirSync(join(repo, 'sub'))
  for (const name of ['a.ts', 'b.ts', 'c.ts', 'fü r.ts', 'sub/d.ts'])
    write(name, text(100))
  commit()
})
afterEach(() => rmSync(repo, { recursive: true, force: true }))

/** Whether `turn` is worth a look, after `earlier` was there already. */
async function worthIt(turn: () => void, earlier = () => {}, cwd = repo) {
  earlier()
  const before = await readFolder(call, cwd)
  if (!before) return null
  turn()
  return changedAtLeast(call, before, { files: 3, lines: 50 })
}
const three = (word: string) => () => {
  for (const name of ['x.ts', 'y.ts', 'z.ts']) write(name, text(5, word))
}

/** Three files in conflict, solved but not staged. */
const conflicts = () => {
  const all = (word: string) => {
    for (const name of ['a.ts', 'b.ts', 'c.ts']) write(name, text(5, word))
  }
  run(['checkout', '-qb', 'other'])
  all('theirs')
  commit()
  run(['checkout', '-q', 'main'])
  all('ours')
  commit()
  run(['merge', 'other'])
  all('solved')
}

it.each<[string, () => void, (() => void)?]>([
  ['three new files', three('new')],
  [
    'three conflicts solved in another way',
    () => {
      for (const name of ['a.ts', 'b.ts', 'c.ts'])
        write(name, text(9, 'better'))
    },
    conflicts,
  ],
  ['a long new file', () => write('x.ts', text(60))],
  ['half of a file', () => write('a.ts', text(75) + text(25, 'new'))],
  ['a file with an odd name', () => write('fü r.ts', text(100, 'new'))],
  ['a deleted file', () => rmSync(join(repo, 'a.ts'))],
  ['three rewritten files Git doesn’t track', three('new'), three('old')],
  [
    'one rewritten file Git doesn’t track',
    () => write('x.ts', text(60, 'new')),
    () => write('x.ts', text(60, 'old')),
  ],
  [
    'a changed file changed again, its counts the same',
    () => write('a.ts', text(100, 'newer')),
    () => write('a.ts', text(100, 'new')),
  ],
  [
    'renamed files, rewritten after that',
    () => {
      for (const name of ['1.ts', '2.ts', '3.ts']) write(name, text(100, 'new'))
    },
    () => {
      run(['mv', 'a.ts', '1.ts'])
      run(['mv', 'b.ts', '2.ts'])
      run(['mv', 'c.ts', '3.ts'])
    },
  ],
  ['a new file too long to read', () => write('x.ts', text(200_000))],
  [
    'more files than can be told apart',
    () => {
      for (let i = 0; i < 510; i++) write(`many-${i}.ts`, '')
    },
  ],
  [
    'a renamed and rewritten file',
    () => {
      run(['mv', 'a.ts', 'moved.ts'])
      write('moved.ts', text(100, 'new'))
    },
  ],
])('is worth a look: %s', async (_, turn, earlier) => {
  expect(await worthIt(turn, earlier)).toBe(true)
})

it.each<[string, () => void, (() => void)?]>([
  ['nothing', () => {}],
  ['nothing, beside what was changed before', () => {}, three('old')],
  ['a few lines', () => write('a.ts', text(95))],
  [
    'a few lines of a long new file',
    () => write('x.ts', text(205)),
    () => write('x.ts', text(200)),
  ],
  ['a renamed file', () => run(['mv', 'a.ts', 'moved.ts'])],
  ['files that were only staged', () => run(['add', '-A']), three('old')],
  [
    'a moved file that was only staged',
    () => run(['add', '-A']),
    () => {
      write('moved.ts', readFileSync(join(repo, 'a.ts'), 'utf8'))
      rmSync(join(repo, 'a.ts'))
    },
  ],
  [
    'solved conflicts that were only staged',
    () => run(['add', '-A']),
    conflicts,
  ],
  [
    'one line in a file whose name is a pattern',
    () => write('[ab].ts', `${text(100)}one\n`),
    () => {
      write('[ab].ts', text(100))
      commit()
      write('b.ts', text(100, 'new'))
    },
  ],
  [
    'everything committed',
    () => {
      three('new')()
      commit()
    },
  ],
])('is not: %s', async (_, turn, earlier) => {
  expect(await worthIt(turn, earlier)).toBe(false)
})

it('looks at the whole repository from a folder inside it', async () => {
  expect(await worthIt(three('new'), undefined, join(repo, 'sub'))).toBe(true)
})

it('gets past what has no content: links, folders, deleted files', async () => {
  const earlier = () => {
    symlinkSync('nowhere', join(repo, '0-link'))
    rmSync(join(repo, 'b.ts'))
    write('x.ts', text(60, 'old'))
  }
  expect(await worthIt(() => write('x.ts', text(60, 'new')), earlier)).toBe(
    true,
  )
  expect(await worthIt(() => {})).toBe(false)
})

it('says nothing about a folder with too much in it already', async () => {
  const earlier = () => {
    for (let i = 0; i < 510; i++) write(`many-${i}.ts`, '')
  }
  expect(await worthIt(three('new'), earlier)).toBeNull()
})

it('knows a folder without Git', async () => {
  rmSync(join(repo, '.git'), { recursive: true })
  expect(await worthIt(three('new'))).toBeNull()
})

it('counts lines only one side has', () => {
  expect(linesBetween('', text(60))).toBe(60)
  expect(linesBetween('a\nb\nc\n', 'c\nb\na\n')).toBe(0)
  expect(linesBetween('a\na\n', 'a\nb')).toBe(2)
})
