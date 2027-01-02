import { describe, expect, it, vi } from 'vitest'
import {
  ALL_HARNESS_CAPABILITIES,
  type HarnessCatalog,
  type HarnessState,
} from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import {
  attachSession,
  continueHarness,
  conversationTitle,
  discoverConversations,
  discoveryNotices,
  fallbackTitle,
  importConversation,
  listAgentSessions,
  listedHarnesses,
  previewAgentSession,
  previewConversation,
  previewNotices,
  projectName,
  promptText,
  searchSessions,
  sessionConversation,
  titleFromPrompt,
} from './conversation-import'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
it('uses read discovery/preview functions and imports only explicitly selected ids', async () => {
  const call = vi.fn().mockResolvedValue({})
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  await discoverConversations({
    source: 'codex',
    query: 'project',
    cursor: 'next',
  })
  await previewConversation('claude-code', 'history-1')
  await importConversation('claude-code', 'history-1')
  expect(call.mock.calls).toEqual([
    [
      'ade::conversations::discover',
      { source: 'codex', query: 'project', cursor: 'next' },
    ],
    ['ade::conversations::preview', { source: 'claude-code', id: 'history-1' }],
    ['ade::conversations::import', { source: 'claude-code', id: 'history-1' }],
  ])
})

it('asks the import to continue in the agent only when told to', async () => {
  const call = vi.fn().mockResolvedValue({})
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  await importConversation('codex', 'a', 'acp-codex')
  await importConversation('codex', 'a')
  expect(call.mock.calls).toEqual([
    [
      'ade::conversations::import',
      { source: 'codex', id: 'a', continue_in: 'acp-codex' },
    ],
    ['ade::conversations::import', { source: 'codex', id: 'a' }],
  ])
})

it("offers to continue only in the source's own ready harness that has adopt", () => {
  const catalog = (state: 'ready' | 'sign_in'): HarnessCatalog => ({
    default: 'iii',
    harnesses: [
      {
        id: 'acp-codex',
        name: 'Codex',
        description: '',
        worker: 'acp-client',
        state,
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
      {
        id: 'acp-opencode',
        name: 'OpenCode',
        description: '',
        worker: 'acp-client',
        state,
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
      // A person's own entry under the key `claude`: another ACP agent.
      {
        id: 'acp-claude',
        name: 'My agent',
        description: '',
        worker: 'acp-client',
        state,
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
  expect(continueHarness('codex', catalog('ready'), ['acp-codex'])?.id).toBe(
    'acp-codex',
  )
  // An older acp-client without adopt.
  expect(continueHarness('codex', catalog('ready'), [])).toBeNull()
  expect(continueHarness('codex', catalog('sign_in'), ['acp-codex'])).toBeNull()
  expect(
    continueHarness('codex', { default: 'iii', harnesses: [] }, ['acp-codex']),
  ).toBeNull()
  // Adopt on another agent only.
  expect(
    continueHarness('codex', catalog('ready'), ['acp-opencode']),
  ).toBeNull()
  // No ACP agent continues a Claude Code history: Claude Code is the
  // `claude-code` harness, and `acp-claude` is not Claude Code.
  expect(
    continueHarness('claude-code', catalog('ready'), [
      'acp-claude',
      'acp-codex',
    ]),
  ).toBeNull()
  const withClaudeCode = catalog('ready')
  withClaudeCode.harnesses.push({
    id: 'claude-code',
    name: 'Claude Code',
    description: '',
    worker: 'provider-claude-code',
    state: 'ready',
    capabilities: ALL_HARNESS_CAPABILITIES,
  })
  expect(
    continueHarness('claude-code', withClaudeCode, ['claude-code'])?.id,
  ).toBe('claude-code')
  // An older provider-claude-code without adopt.
  expect(
    continueHarness('claude-code', withClaudeCode, ['acp-codex']),
  ).toBeNull()
})

it('keeps separate server IDs when importing the same source twice', async () => {
  const call = vi
    .fn()
    .mockResolvedValueOnce({
      session_id: 'new-1',
      imported_messages: 3,
      total_messages: 3,
    })
    .mockResolvedValueOnce({
      session_id: 'new-2',
      imported_messages: 3,
      total_messages: 3,
    })
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  const first = await importConversation('codex', 'same-source')
  const second = await importConversation('codex', 'same-source')
  expect(first.session_id).toBe('new-1')
  expect(second.session_id).toBe('new-2')
  expect(call).toHaveBeenCalledTimes(2)
})

it('says a timed-out import may still be running instead of reporting a plain failure', async () => {
  const call = vi
    .fn()
    .mockRejectedValue(
      new Error(
        'Invocation timeout after 300000ms: ade::conversations::import',
      ),
    )
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  await expect(importConversation('codex', 'big')).rejects.toThrow(
    /may still be running/,
  )
  call.mockRejectedValue(new Error('permission denied'))
  await expect(importConversation('codex', 'big')).rejects.toThrow(
    'permission denied',
  )
})

describe('titles', () => {
  const conductor = [
    '<system_instruction>',
    'You are working inside Conductor.',
    'Do not rename the branch.',
    '</system_instruction>',
    '',
    '<system_instruction>',
    'The user has attached these files. Read them before proceeding.',
    '- .context/attachments/zZIgBQ/image.png (63.3 KB)',
    '</system_instruction>',
    '',
    'you have to redesign this section. the current is not looking good .context/attachments/zZIgBQ/image.png',
  ].join('\n')

  it("keeps the person's words and drops injected context and attachment paths", () => {
    expect(promptText(conductor)).toBe(
      'you have to redesign this section. the current is not looking good',
    )
    expect(titleFromPrompt(conductor)).toBe('you have to redesign this section')
  })

  it("titles Codex and Claude Code prompts by the person's first sentence", () => {
    const codex =
      '# AGENTS.md instructions for /repo\n\n<INSTRUCTIONS>\nbe terse\n</INSTRUCTIONS>\n<environment_context>\n  <cwd>/repo</cwd>\n</environment_context>\nWhy does the release lane fail? It passed yesterday.'
    expect(titleFromPrompt(codex)).toBe('Why does the release lane fail?')
    const reminder =
      '<system-reminder>\nToday is Tuesday.\n</system-reminder>\n## Group the sidebar by project'
    expect(titleFromPrompt(reminder)).toBe('Group the sidebar by project')
  })

  it('has no title for a turn that was all context, even one cut short', () => {
    expect(
      titleFromPrompt(
        '<command-name>/clear</command-name>\n<command-message>clear</command-message>',
      ),
    ).toBeNull()
    // The title an older worker sent: the raw prompt clipped at 100 characters.
    expect(
      titleFromPrompt(
        '<system_instruction> You are working inside Conductor, a Mac app that lets the user run many coding',
      ),
    ).toBeNull()
  })

  it('leaves ordinary angle brackets in a question alone', () => {
    expect(titleFromPrompt('Why is a <div> inside a <p> invalid?')).toBe(
      'Why is a <div> inside a <p> invalid?',
    )
  })

  it('clips a long first line at a word', () => {
    const title = titleFromPrompt('word '.repeat(40)) ?? ''
    expect(title.endsWith('…')).toBe(true)
    expect(Array.from(title).length).toBeLessThanOrEqual(101)
  })

  it('falls back to the project and the day the history started', () => {
    const conversation = {
      id: 'x',
      source: 'codex' as const,
      title:
        '<system_instruction> You are working inside Conductor, a Mac app that lets',
      cwd: '/work/belo-horizonte',
      created_at: Date.UTC(2026, 9, 25, 21),
      updated_at: Date.UTC(2026, 9, 25, 22),
    }
    expect(conversationTitle(conversation)).toBe('belo-horizonte · Oct 25')
    expect(conversationTitle({ ...conversation, cwd: null })).toBe(
      'Conversation · Oct 25',
    )
    expect(
      conversationTitle({ ...conversation, title: 'Group the sidebar' }),
    ).toBe('Group the sidebar')
    expect(projectName('C:\\src\\harness-e2e\\')).toBe('harness-e2e')
    expect(fallbackTitle(undefined, Number.NaN)).toBe('Conversation')
  })
})

describe('notices', () => {
  it('turns an older worker’s boilerplate warnings into counts and flags', () => {
    expect(
      discoveryNotices({
        source: 'codex',
        directory: '/home/a/.codex',
        available: true,
        conversations: [],
        next_cursor: null,
        warnings: [
          '3 empty, unsupported, or unreadable histories were skipped.',
          'The directory is mounted read-only.',
        ],
      }),
    ).toEqual({
      skipped: 3,
      reasons: [],
      problems: ['The directory is mounted read-only.'],
    })
    expect(
      previewNotices({
        warnings: [
          'Reasoning, attachments, and subagent activity are not imported.',
          'Preview shows the last 50 messages; import includes the full history.',
          'The last record is still being written and was omitted.',
        ],
      }),
    ).toEqual({
      truncated: true,
      problems: ['The last record is still being written and was omitted.'],
    })
    expect(
      previewNotices({
        truncated: true,
        warnings: [],
      }),
    ).toEqual({ truncated: true, problems: [] })
  })

  it('says why histories were skipped, each reason once', () => {
    const { skipped, reasons } = discoveryNotices({
      source: 'claude-code',
      directory: '/home/a/.claude',
      available: true,
      conversations: [],
      next_cursor: null,
      warnings: [],
      skipped: 3,
      skipped_histories: [
        { id: 'a', reason: 'No messages' },
        { id: 'b', reason: 'Too odd' },
        { id: 'c', reason: 'No messages' },
      ],
    })
    expect(skipped).toBe(3)
    expect(reasons).toEqual(['2: No messages', '1: Too odd'])
  })
})

const session = {
  agent_session_id: 'ses_1',
  cwd: '/work/app',
  title: 'Fix the parser',
  updated_at: '2026-12-10T09:00:00Z',
}

it('asks an agent for its sessions, for one folder when given, and says a failed call as failed', async () => {
  const answer = { status: 'ok', sessions: [session], truncated: false }
  const call = vi.fn().mockResolvedValue(answer)
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  expect(await listAgentSessions('acp-opencode')).toEqual(answer)
  await listAgentSessions('acp-opencode', '/work/app')
  expect(call.mock.calls).toEqual([
    ['acp-opencode::harness::sessions', {}],
    ['acp-opencode::harness::sessions', { cwd: '/work/app' }],
  ])
  call.mockRejectedValueOnce(new Error('Invocation timeout after 300000ms'))
  expect(await listAgentSessions('acp-opencode')).toEqual({
    status: 'failed',
    message: 'Invocation timeout after 300000ms',
  })
})

it('says an answer in no shape it knows as failed', async () => {
  const call = vi.fn()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  for (const answer of [
    { status: 'later', message: 'Soon.' },
    { sessions: [session], truncated: false },
    { status: 'ok', truncated: false },
    { status: 'sign_in' },
    null,
  ]) {
    call.mockResolvedValueOnce(answer)
    expect(await listAgentSessions('acp-opencode')).toEqual({
      status: 'failed',
      message: 'The agent answered with a session list the ADE cannot read.',
    })
  }
})

it("asks acp-client for a listed session's preview, past the agent's own budget, and says a failed call as failed", async () => {
  const answer = {
    status: 'ok',
    messages: [{ id: 'h0', role: 'user', text: 'Fix the parser' }],
    truncated: false,
  }
  const call = vi.fn().mockResolvedValue(answer)
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  expect(await previewAgentSession('acp-opencode', session)).toEqual(answer)
  expect(call.mock.calls).toEqual([
    [
      'acp-client::sessions::preview',
      { harness: 'acp-opencode', agent_session_id: 'ses_1', cwd: '/work/app' },
      { timeoutMs: 75_000 },
    ],
  ])
  for (const known of [
    {
      status: 'unsupported',
      message: "OpenCode does not replay a session's messages.",
    },
    { status: 'failed', message: 'session/load failed: session gone' },
    {
      status: 'continued',
      message:
        'A chat already continues this OpenCode session: its messages are in that chat.',
    },
  ]) {
    call.mockResolvedValueOnce(known)
    expect(await previewAgentSession('acp-opencode', session)).toEqual(known)
  }
  call.mockRejectedValueOnce(new Error('Invocation timeout after 75000ms'))
  expect(await previewAgentSession('acp-opencode', session)).toEqual({
    status: 'failed',
    message: 'Invocation timeout after 75000ms',
  })
})

it('says a preview in no shape it knows as failed', async () => {
  const call = vi.fn()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  for (const bad of [
    { status: 'ok', truncated: false },
    { status: 'ok', messages: [] },
    { status: 'later', message: 'x' },
    { status: 'failed' },
    { status: 'continued' },
    null,
  ]) {
    call.mockResolvedValueOnce(bad)
    expect(await previewAgentSession('acp-opencode', session)).toEqual({
      status: 'failed',
      message: 'The agent answered with a preview the ADE cannot read.',
    })
  }
})

it('attaches a listed session to a new chat on its agent, with the title it is shown by', async () => {
  const call = vi.fn().mockResolvedValue({ session_id: 'chat-1' })
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  expect(
    await attachSession('acp-opencode', session, 'Fix the parser'),
  ).toEqual({
    session_id: 'chat-1',
  })
  expect(call.mock.calls).toEqual([
    [
      'ade::conversations::attach',
      {
        harness: 'acp-opencode',
        agent_session_id: 'ses_1',
        cwd: '/work/app',
        title: 'Fix the parser',
        own_title: true,
      },
    ],
  ])
  // A session the agent gave no title: the dialog made one up, and says so.
  await attachSession(
    'acp-opencode',
    { ...session, title: null },
    'app · 10 Dec',
  )
  expect(call.mock.calls[1][1]).toMatchObject({
    title: 'app · Dec 10',
    own_title: false,
  })
})

it('offers as listed sources the ready and signed-out agents that list, apart from the file sources', () => {
  const entry = (id: string, state: HarnessState = 'ready') => ({
    id,
    name: id,
    description: '',
    worker: 'acp-client',
    state,
    capabilities: ALL_HARNESS_CAPABILITIES,
  })
  const catalog: HarnessCatalog = {
    default: 'iii',
    harnesses: [
      entry('iii'),
      entry('acp-codex'),
      entry('acp-opencode'),
      entry('acp-grok', 'sign_in'),
      entry('acp-kimi', 'install'),
      entry('acp-gemini'),
    ],
  }
  expect(
    listedHarnesses(catalog, [
      'acp-codex',
      'acp-grok',
      'acp-kimi',
      'acp-opencode',
    ]).map((h) => h.id),
  ).toEqual(['acp-opencode', 'acp-grok'])
  expect(listedHarnesses(catalog, [])).toEqual([])
})

it('shows a listed session as a row: its title, else its folder and day', () => {
  const row = sessionConversation(session)
  expect(row).toEqual({
    id: 'ses_1',
    title: 'Fix the parser',
    cwd: '/work/app',
    created_at: Date.parse('2026-12-10T09:00:00Z'),
    updated_at: Date.parse('2026-12-10T09:00:00Z'),
  })
  expect(
    conversationTitle(sessionConversation({ ...session, title: null })),
  ).toBe('app · Dec 10')
  const bare = sessionConversation({
    ...session,
    title: null,
    updated_at: null,
  })
  expect(Number.isNaN(bare.updated_at)).toBe(true)
  expect(conversationTitle(bare)).toBe('app')
})

it('searches listed sessions by title and folder, ignoring case', () => {
  const other = {
    ...session,
    agent_session_id: 'ses_2',
    cwd: '/work/site',
    title: null,
  }
  expect(searchSessions([session, other], ' PARSER ')).toEqual([session])
  expect(searchSessions([session, other], 'site')).toEqual([other])
  expect(searchSessions([session, other], '')).toEqual([session, other])
})

it('searches a folder under home as the row shows it', () => {
  const home = { ...session, cwd: '/home/u/work/app' }
  expect(searchSessions([home, session], '~/work')).toEqual([home])
})
