import { describe, expect, it } from 'vitest'
import type { Message } from '@/types/chat'
import { messageFileDirectories, resolveChatFile } from './file-navigation'

/** Create a reference-bearing message with no implicit folder provenance. */
const message = (id: string): Message => ({
  id,
  role: 'assistant',
  content: 'reference',
  createdAt: 0,
})
/** Create a durable folder-change marker, including the prior scope for paged history. */
const scope = (
  id: string,
  path: string | null,
  previousPath?: string | null,
): Message => ({
  id,
  role: 'system',
  kind: 'working-dir',
  createdAt: 0,
  content: '',
  scope: { path, previousPath, cause: 'selected' },
})

describe('historical file directories', () => {
  it('uses both sides of durable changes, even in paged history', () => {
    const messages = [
      message('old'),
      scope('change', '/new', '/old'),
      message('new'),
    ]
    const dirs = messageFileDirectories(messages, '/other')
    expect(dirs.get('old')).toEqual({ path: '/old', recorded: true })
    expect(dirs.get('new')).toEqual({ path: '/new', recorded: true })
  })
  it('never substitutes the current folder for an explicitly unscoped interval', () => {
    const dirs = messageFileDirectories(
      [
        message('unknown'),
        scope('one', '/repo'),
        message('scoped'),
        scope('two', null, '/repo'),
        message('unscoped'),
      ],
      '/current',
    )
    expect(dirs.get('unknown')?.path).toBeNull()
    expect(dirs.get('scoped')?.path).toBe('/repo')
    expect(dirs.get('unscoped')?.path).toBeNull()
  })
  it('marks legacy or compacted history as unproven instead of claiming provenance', () => {
    expect(
      messageFileDirectories([message('legacy')], '/current').get('legacy'),
    ).toEqual({ path: '/current', recorded: false })
  })
})

describe('the folder recorded with a step', () => {
  const reply = (id: string, root?: string | null): Message => ({
    id,
    role: 'assistant',
    content: 'reference',
    createdAt: 0,
    ...(root === undefined ? {} : { root }),
  })
  const call = (id: string, root: string): Message => ({
    id,
    role: 'function-call',
    functionId: 'shell::exec',
    input: {},
    createdAt: 0,
    root,
  })
  const ask = (id: string): Message => ({
    id,
    role: 'user',
    content: '#file(a.ts)',
    createdAt: 0,
  })
  /** `/repo`, or `/repo?` where the person is asked. */
  const dirs = (messages: Message[], current: string, complete = true) =>
    Object.fromEntries(
      [...messageFileDirectories(messages, current, complete)].map(
        ([id, { path, recorded }]) => [id, `${path}${recorded ? '' : '?'}`],
      ),
    )

  it('counts over the current folder, without a marker of the change', () => {
    const messages = [ask('u1'), reply('a1', '/old'), ask('u2')]
    expect(dirs([...messages, reply('a2', '/new')], '/new')).toEqual({
      u1: '/old',
      a1: '/old',
      u2: '/new',
      a2: '/new',
    })
    // Not answered yet, and the folder is another one now.
    expect(dirs(messages, '/new').u2).toBe('/new?')
    expect(dirs(messages, '/old').u2).toBe('/old')
  })

  it('goes by the step that answers, also one without a word', () => {
    const messages = [ask('u1'), call('c1', '/repo'), reply('a1', '/repo.feat')]
    expect(dirs(messages, '/repo.feat')).toMatchObject({
      u1: '/repo',
      a1: '/repo.feat',
    })
  })

  it('leaves a message without an answer in the folder it was sent in', () => {
    const rest = [ask('u2'), reply('a2', '/new')]
    const marker = scope('moved', '/new', '/old')
    expect(dirs([ask('u1'), marker, ...rest], '/new').u1).toBe('/old')
    // After a reload the marker is gone.
    expect(dirs([ask('u1'), ...rest], '/new')).toMatchObject({
      u1: '/new?',
      u2: '/new',
    })
  })

  it('asks about a message whose turn failed, once another one follows', () => {
    const failed: Message = {
      id: 'n1',
      role: 'system',
      kind: 'turn-failure',
      content: 'It failed',
      createdAt: 0,
    }
    const messages = [ask('u1'), failed, ask('u2')]
    expect(dirs([...messages, reply('a2', '/new')], '/new')).toMatchObject({
      u1: '/new?',
      u2: '/new',
    })
    // Not answered yet: the last one was just sent.
    expect(dirs(messages, '/new')).toMatchObject({ u1: '/new?', u2: '/new' })
    // The same folder before and after leaves no doubt.
    expect(
      dirs([reply('a0', '/new'), ...messages, reply('a2', '/new')], '/new').u1,
    ).toBe('/new')
  })

  it('asks about a message sent while its turn moved to another folder', () => {
    const step = (turn: string, n: number, root: string) =>
      reply(`e_${turn}_${n}_assistant:0`, root)
    const moved = [step('t1', 0, '/repo'), ask('u2')]
    expect(dirs([...moved, step('t1', 1, '/feat')], '/feat').u2).toBe('/feat?')
    expect(dirs([...moved, step('t1', 1, '/repo')], '/repo').u2).toBe('/repo')
    // A new turn: the person had changed the folder before writing.
    expect(dirs([...moved, step('t2', 0, '/feat')], '/feat').u2).toBe('/feat')
  })

  it('needs no complete history', () => {
    expect(dirs([reply('a1', '/repo')], '/repo', false).a1).toBe('/repo')
  })

  it('asks about an older reply once anything names another folder', () => {
    const steps = [reply('old'), reply('a1', '/a'), reply('a2', '/b')]
    expect(dirs(steps, '/b').old).toBe('/b?')
    expect(dirs([...steps, scope('moved', '/c', '/b')], '/c').old).toBe('/c?')
    expect(dirs([reply('old'), reply('a1', '/b')], '/b').old).toBe('/b')
  })

  it('knows a step without a folder from one before folders were recorded', () => {
    const messages = [reply('a1', null), reply('a2', '/new')]
    expect(dirs(messages, '/new')).toEqual({ a1: 'null', a2: '/new' })
  })
})

describe('initial folder provenance', () => {
  it('trusts the unchanged folder only with complete, uncompacted history', () => {
    expect(
      messageFileDirectories([message('initial')], '/repo', true).get(
        'initial',
      ),
    ).toEqual({ path: '/repo', recorded: true })
    expect(
      messageFileDirectories([message('paged')], '/repo', false).get('paged'),
    ).toEqual({ path: '/repo', recorded: false })
    const compacted: Message = {
      id: 'compact',
      role: 'system',
      kind: 'compaction',
      content: '',
      createdAt: 0,
    }
    expect(
      messageFileDirectories(
        [compacted, message('summary')],
        '/repo',
        true,
      ).get('summary'),
    ).toEqual({ path: '/repo', recorded: false })
    expect(
      messageFileDirectories(
        [compacted, scope('change', '/known', '/before'), message('known')],
        '/repo',
        true,
      ).get('known'),
    ).toEqual({ path: '/known', recorded: true })
  })
})

describe('resolveChatFile', () => {
  it('accepts absolute files without a workspace and leaves canonicalization to the worker', () => {
    expect(resolveChatFile({ path: '/other/file.ts' }, null)).toBe(
      '/other/file.ts',
    )
    expect(resolveChatFile({ path: '~/notes/a.md' }, '/repo')).toBe(
      '~/notes/a.md',
    )
    expect(
      resolveChatFile({ path: '~/notes/a.md', inFolder: true }, '/repo'),
    ).toBe('/repo/~/notes/a.md')
    expect(resolveChatFile({ path: '../symlink/file.ts' }, '/repo/')).toBe(
      '/repo/../symlink/file.ts',
    )
    expect(resolveChatFile({ path: 'a#b?.ts' }, '/repo')).toBe('/repo/a#b?.ts')
  })
  it.each([
    '',
    'src/',
    '//host/a',
    'C:\\repo\\a.ts',
    'javascript:x',
    'src/\0a',
  ])('rejects %s', (path) => {
    expect(() => resolveChatFile({ path }, '/repo')).toThrow()
  })
  it('rejects unknown directories and invalid numeric coordinates', () => {
    expect(() => resolveChatFile({ path: 'a.ts' }, null)).toThrow(
      'original folder',
    )
    expect(() => resolveChatFile({ path: 'a.ts' }, 'relative')).toThrow(
      'original folder',
    )
    expect(() =>
      resolveChatFile({ path: 'a.ts', range: { from: 0, to: 4 } }, '/repo'),
    ).toThrow('invalid')
    expect(() =>
      resolveChatFile(
        { path: 'a.ts', range: { from: 1, to: Infinity } },
        '/repo',
      ),
    ).toThrow('invalid')
  })
})
