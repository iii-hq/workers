import { describe, expect, it, vi } from 'vitest'
import { chatSkills } from '@/lib/chat-skills'
import {
  expandSlashInvocations,
  fetchHarnessCommands,
  fetchSkillEntries,
  fuzzyFilterSlash,
  loadedSkillIds,
  mergeSlashEntries,
  parseCompactCommand,
  parseSlashBlockHeader,
  parseSlashInvocations,
  SLASH_COMMANDS,
  setDynamicSlashEntries,
  slashAttachmentBlock,
  slashChip,
  slashCommandLabel,
  takePickedSkills,
} from './slash-commands'

const call = vi.hoisted(() => vi.fn())
vi.mock('./iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

describe('fetchHarnessCommands', () => {
  it("reads the harness's commands as plain-text entries", async () => {
    call.mockResolvedValueOnce({
      harness: 'acp-codex',
      commands: [
        { name: 'review', description: 'Review the changes', input_hint: 'x' },
        { name: 'init' },
        { name: '' },
        { description: 'no name' },
        'not a row',
        null,
      ],
    })
    expect(await fetchHarnessCommands('acp-codex')).toEqual([
      { command: '/review', description: 'Review the changes', text: true },
      { command: '/init', description: '', text: true },
    ])
    expect(call).toHaveBeenCalledWith('harness::harnesses::commands', {
      harness: 'acp-codex',
    })
  })

  // Prevents: two rows of the menu that are one to it, where the arrow keys
  // stay on the first.
  it('a command the agent reports twice is one entry', async () => {
    call.mockResolvedValueOnce({
      commands: [
        { name: 'review', description: 'Review the changes' },
        { name: 'init' },
        { name: 'review', description: 'The same again' },
      ],
    })
    expect(await fetchHarnessCommands('acp-codex')).toEqual([
      { command: '/review', description: 'Review the changes', text: true },
      { command: '/init', description: '', text: true },
    ])
  })

  it('an answer without a list is no commands', async () => {
    call.mockResolvedValueOnce({})
    expect(await fetchHarnessCommands('acp-codex')).toEqual([])
  })
})

describe('parseCompactCommand', () => {
  it('the bare command compacts with no guidance', () => {
    expect(parseCompactCommand('/compact')).toEqual({})
    expect(parseCompactCommand('  /compact \n')).toEqual({})
  })

  it('text after the command is one-shot guidance', () => {
    expect(
      parseCompactCommand('/compact keep the DB schema; drop the CSS talk'),
    ).toEqual({ instructions: 'keep the DB schema; drop the CSS talk' })
    // A newline separates just as well as a space, and the guidance is trimmed.
    expect(
      parseCompactCommand('/compact\n  keep the migration plan  '),
    ).toEqual({
      instructions: 'keep the migration plan',
    })
  })

  it('takes the capitals a phone writes', () => {
    expect(parseCompactCommand('/Compact')).toEqual({})
    expect(parseCompactCommand('/COMPACT keep it')).toEqual({
      instructions: 'keep it',
    })
  })

  it('is not fooled by prose that merely mentions or resembles the command', () => {
    expect(parseCompactCommand('please /compact this')).toBe(null)
    expect(parseCompactCommand('/compaction is slow')).toBe(null)
    expect(parseCompactCommand('/compacted')).toBe(null)
    expect(parseCompactCommand('')).toBe(null)
  })
})

describe('parseSlashInvocations', () => {
  it('leaves a leading /name as ordinary text', () => {
    expect(parseSlashInvocations('/review-pr the auth changes')).toEqual([])
    expect(parseSlashInvocations('/review-pr')).toEqual([])
  })

  it('parses /skill:<id> including slashes in the id', () => {
    expect(parseSlashInvocations('/skill:coder/index do the thing')).toEqual([
      { kind: 'skill', id: 'coder/index' },
    ])
  })

  it('finds an invocation anywhere after whitespace or a paren', () => {
    expect(parseSlashInvocations('please run /skill:review-pr on it')).toEqual([
      { kind: 'skill', id: 'review-pr' },
    ])
    expect(parseSlashInvocations('(/skill:a)')).toEqual([
      { kind: 'skill', id: 'a' },
    ])
  })

  it('lists each id once, in order of first appearance', () => {
    expect(
      parseSlashInvocations('/skill:b then /skill:a then /skill:b again'),
    ).toEqual([
      { kind: 'skill', id: 'b' },
      { kind: 'skill', id: 'a' },
    ])
  })

  it('keeps a trailing period out of the id', () => {
    expect(parseSlashInvocations('use /skill:coder/index.')).toEqual([
      { kind: 'skill', id: 'coder/index' },
    ])
    expect(parseSlashInvocations('use /skill:v1.2/x, ok')).toEqual([
      { kind: 'skill', id: 'v1.2/x' },
    ])
  })

  it('built-ins are not invocations', () => {
    expect(parseSlashInvocations('/compact')).toEqual([])
    expect(parseSlashInvocations('/compact now')).toEqual([])
  })

  it('an absolute path or a slash inside a word is not an invocation', () => {
    expect(parseSlashInvocations('/home/x/y is broken')).toEqual([])
    expect(parseSlashInvocations('either/skill:or')).toEqual([])
    expect(parseSlashInvocations('either/or')).toEqual([])
  })
})

describe('slashCommandLabel', () => {
  it('drops the slash and the skill namespace', () => {
    expect(slashCommandLabel('/skill:coder/index')).toBe('coder/index')
    expect(slashCommandLabel('/compact')).toBe('compact')
  })
})

describe('mergeSlashEntries', () => {
  it('built-ins first; dynamic names shadowed by a built-in are dropped', () => {
    const merged = mergeSlashEntries([
      {
        command: '/compact',
        description: 'a skill named compact',
      },
      { command: '/skill:review-pr', description: 'review a pr' },
    ])
    expect(merged.slice(0, SLASH_COMMANDS.length)).toEqual(SLASH_COMMANDS)
    expect(merged.filter((c) => c.command === '/compact')).toHaveLength(1)
    expect(merged.some((c) => c.command === '/skill:review-pr')).toBe(true)
  })

  it('without built-ins a harness keeps its own /compact', () => {
    const own = { command: '/compact', description: 'the agent compacts' }
    expect(mergeSlashEntries([own], [])).toEqual([own])
  })
})

describe('slashAttachmentBlock', () => {
  it('wraps skill bodies', () => {
    expect(
      slashAttachmentBlock({ kind: 'skill', id: 'coder/index' }, 'Skill.'),
    ).toBe(
      '<skill id="coder/index">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\nSkill.\n</skill>',
    )
  })
})

describe('parseSlashBlockHeader', () => {
  it('round-trips skill blocks back to their invocation', () => {
    const inv = { kind: 'skill', id: 'coder/index' } as const
    expect(parseSlashBlockHeader(slashAttachmentBlock(inv, 'body'))).toEqual(
      inv,
    )
  })

  it('ignores plain text and attached-file blocks', () => {
    expect(parseSlashBlockHeader('hello <command name="x">')).toBeNull()
    expect(
      parseSlashBlockHeader('<attached-file path="a.rs">x</attached-file>'),
    ).toBeNull()
    expect(
      parseSlashBlockHeader('<command name="review-pr">x</command>'),
    ).toBeNull()
  })
})

describe('slashChip', () => {
  it('builds the collapsed skill chip', () => {
    expect(slashChip({ kind: 'skill', id: 'coder/index' }, 7)).toEqual({
      id: 'slash-/skill:coder/index',
      name: '/skill:coder/index',
      size: 7,
      type: 'text/x-skill',
    })
  })
})

describe('expandSlashInvocations gate', () => {
  // Prevents: a skill in a draft from before a reload sent as bare words.
  it('reads the skills once when no menu has yet', async () => {
    setDynamicSlashEntries(null)
    call.mockResolvedValueOnce({
      skills: [{ id: 'review-pr', title: 'Review', description: '' }],
    })
    const loaded = new Set(['review-pr'])
    const [first] = await expandSlashInvocations('/skill:review-pr x', loaded)
    expect(first?.status).toBe('attached')
    await expandSlashInvocations('/skill:review-pr y', loaded)
    expect(
      call.mock.calls.filter(([fn]) => fn === 'directory::skills::list'),
    ).toHaveLength(1)
    setDynamicSlashEntries(null)
  })

  // Prevents: a skill picked in the menu goes out as bare words, because an
  // older list landed after the menu's.
  it('goes by the list that was asked for last', async () => {
    setDynamicSlashEntries(null)
    let old = (_: object) => {}
    call.mockReturnValueOnce(new Promise((resolve) => (old = resolve)))
    call.mockResolvedValueOnce({
      skills: [{ id: 'new', title: 'New', description: '' }],
    })
    const first = fetchSkillEntries()
    await fetchSkillEntries()
    old({ skills: [{ id: 'gone', title: 'Gone', description: '' }] })
    expect((await first).map(({ command }) => command)).toEqual(['/skill:new'])
    const [found] = await expandSlashInvocations('/skill:new', new Set(['new']))
    expect(found?.status).toBe('attached')
    setDynamicSlashEntries(null)
  })

  it('says which skills did not come when they cannot be read', async () => {
    setDynamicSlashEntries(null)
    call.mockRejectedValueOnce(new Error('no directory'))
    expect(await expandSlashInvocations('/skill:a and /skill:b')).toEqual([
      { status: 'failed', command: '/skill:a' },
      { status: 'failed', command: '/skill:b' },
    ])
  })

  it('asks for nothing when the text names no skill', async () => {
    setDynamicSlashEntries(null)
    call.mockClear()
    expect(await expandSlashInvocations('/etc is full, and/or not')).toEqual([])
    expect(call).not.toHaveBeenCalled()
  })

  it('never expands slugs the palette did not offer', async () => {
    setDynamicSlashEntries([
      { command: '/skill:review-pr', description: 'review a pr' },
    ])
    expect(await expandSlashInvocations('/review-pr x')).toEqual([])
    expect(await expandSlashInvocations('/etc is full')).toEqual([])
    expect(await expandSlashInvocations('/compact now')).toEqual([])
    expect(await expandSlashInvocations('/skill:coder/index go')).toEqual([])
    setDynamicSlashEntries(null)
  })

  // Prevents: a pasted `/skill:` that brings a skill along that is off, and one
  // picked "for this message" that goes as a pointer to a copy the agent was
  // told not to follow.
  it('sends a skill that is off only when it was picked, and in full', async () => {
    call.mockClear()
    setDynamicSlashEntries([
      { command: '/skill:kits/review', description: '', skill: 'review' },
      { command: '/skill:release', description: '', skill: 'release' },
    ])
    call.mockResolvedValue({ id: 'kits/review', title: '', body: 'Review so.' })
    const skills = chatSkills({
      chatId: 'send',
      project: { skills: { review: false }, servers: {} },
      general: { skills: {}, servers: {} },
      write: () => {},
    })
    const send = () =>
      expandSlashInvocations(
        '/skill:kits/review then /skill:release',
        new Set(['kits/review', 'release']),
        [],
        skills,
        takePickedSkills('/skill:kits/review then /skill:release', skills)
          .pickedSkills,
      )
    const [review, release] = await send()
    expect(call).not.toHaveBeenCalled()
    expect(review).toEqual({
      status: 'off',
      command: '/skill:kits/review',
      name: 'review',
      where: 'off in this project',
    })
    expect(release).toMatchObject({ status: 'attached' })
    skills.useOnce('kits/review')
    expect((await send())[0]).toMatchObject({
      status: 'attached',
      block: expect.stringContaining('Review so.'),
    })
    expect((await send())[0]).toEqual(review)
    skills.switchOn('kits/review', 'review')
    expect((await send())[0]).toMatchObject({ status: 'attached' })
    expect((await send())[0]).toEqual(review)
    setDynamicSlashEntries(null)
  })

  // Prevents: a deleted pick attaching a skill now or on a later edit.
  it('takes only picks whose exact tokens are still present', async () => {
    const skills = chatSkills({
      chatId: 'deleted',
      project: { skills: { review: false }, servers: {} },
      general: { skills: {}, servers: {} },
      write: vi.fn(),
    })
    skills.useOnce('review')
    expect(takePickedSkills('/skill:review-more', skills)).toEqual({})
    expect(takePickedSkills('/skill:review', skills)).toEqual({})
    expect(
      await expandSlashInvocations('no token', undefined, [], skills, [
        'review',
      ]),
    ).toEqual([])
  })

  /* The dedupe branch also returns before any client is touched. */
  it('an already-loaded skill expands to a pointer without a refetch', async () => {
    setDynamicSlashEntries([
      { command: '/skill:coder/index', description: 'coder' },
    ])
    const [result] = await expandSlashInvocations(
      '/skill:coder/index go',
      new Set(['coder/index']),
    )
    expect(result?.status).toBe('attached')
    if (result?.status !== 'attached') throw new Error('unreachable')
    expect(result.block).toContain('already loaded')
    expect(result.block.length).toBeLessThan(200)
    // The pointer still collapses to the same chip on hydration.
    expect(parseSlashBlockHeader(result.block)).toEqual({
      kind: 'skill',
      id: 'coder/index',
    })
    setDynamicSlashEntries(null)
  })

  it('takes a skill along that was asked for in words, once', async () => {
    // No menu was open: the words were lit without one.
    setDynamicSlashEntries(null)
    const loaded = new Set(['babysit-pr', 'coder/index'])
    const ids = async (text: string, said: string[]) =>
      (await expandSlashInvocations(text, loaded, said)).map((expansion) =>
        expansion.status === 'attached' ? expansion.inv.id : 'failed',
      )
    expect(await ids('babysit this PR', ['babysit-pr'])).toEqual(['babysit-pr'])
    setDynamicSlashEntries([
      { command: '/skill:coder/index', description: 'coder' },
    ])
    expect(
      await ids('/skill:coder/index babysit', ['coder/index', 'babysit-pr']),
    ).toEqual(['coder/index', 'babysit-pr'])
    setDynamicSlashEntries(null)
  })

  it('expands every offered invocation in the text, mid-sentence too', async () => {
    setDynamicSlashEntries([
      { command: '/skill:coder/index', description: 'coder' },
      { command: '/skill:review-pr', description: 'review' },
    ])
    const results = await expandSlashInvocations(
      'fix it with /skill:coder/index then /skill:review-pr and /skill:unknown',
      new Set(['coder/index', 'review-pr']),
    )
    expect(results.map((r) => r.status === 'attached' && r.inv.id)).toEqual([
      'coder/index',
      'review-pr',
    ])
    setDynamicSlashEntries(null)
  })
})

describe('loadedSkillIds', () => {
  const skillMsg = {
    role: 'user',
    attachments: [slashChip({ kind: 'skill', id: 'coder/index' }, 7)],
  }

  it('collects skill chips from prior messages', () => {
    expect(loadedSkillIds([skillMsg]).has('coder/index')).toBe(true)
  })

  it('a compaction marker resets what counts as loaded', () => {
    expect(
      loadedSkillIds([skillMsg, { role: 'system', kind: 'compaction' }]).size,
    ).toBe(0)
  })

  it('plain attachments never count', () => {
    expect(
      loadedSkillIds([
        {
          role: 'user',
          attachments: [{ name: 'a.pdf', type: 'application/pdf' }],
        },
      ]).size,
    ).toBe(0)
  })
})

describe('fuzzyFilterSlash', () => {
  const entries = mergeSlashEntries([
    { command: '/skill:coder/index', description: 'coder' },
  ])

  it('empty query returns everything up to the limit', () => {
    expect(fuzzyFilterSlash('', entries)).toHaveLength(entries.length)
  })

  it('matches command and description substrings', () => {
    expect(
      fuzzyFilterSlash('skill:cod', entries).map((c) => c.command),
    ).toEqual(['/skill:coder/index'])
    expect(fuzzyFilterSlash('cod', entries).map((c) => c.command)).toEqual([
      '/skill:coder/index',
    ])
  })
})
