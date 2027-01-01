import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import {
  homePath,
  type PreviewMessage,
  sessionConversation,
} from '@/lib/conversation-import'
import {
  callSummary,
  DiscoveryFailed,
  HistoryRow,
  ImportFooter,
  type ImportSummary,
  mergePages,
  PreviewPane,
  previewCounts,
  previewRows,
  previewTitle,
  SessionsUnavailable,
  SourceUnavailable,
  summaryText,
  whenLabel,
} from './ImportConversationsDialog'

describe('summaryText', () => {
  it('announces a single imported conversation', () => {
    expect(
      summaryText({
        imported: 1,
        messages: 67,
        commands: 0,
        failed: 0,
        lastSessionId: 'session-a',
      }),
    ).toBe('Imported 1 chat · 67 messages')
  })

  it('announces a batch with the commands that came across', () => {
    expect(
      summaryText({
        imported: 2,
        messages: 70,
        commands: 12,
        failed: 0,
        lastSessionId: 'session-b',
      }),
    ).toBe('Imported 2 chats · 70 messages · 12 commands')
  })

  it('keeps a partial failure visible beside what was imported', () => {
    expect(
      summaryText({
        imported: 1,
        messages: 1,
        commands: 1,
        failed: 1,
        lastSessionId: 'session-c',
      }),
    ).toBe('Imported 1 chat · 1 message · 1 command · 1 failed')
  })

  it('does not claim an import when every conversation failed', () => {
    expect(
      summaryText({
        imported: 0,
        messages: 0,
        commands: 0,
        failed: 2,
        lastSessionId: null,
      }),
    ).toBe('Nothing imported · 2 failed')
  })

  it('names no message count when the chats carry none', () => {
    expect(
      summaryText({
        imported: 1,
        messages: 0,
        commands: 0,
        failed: 0,
        lastSessionId: 'chat-1',
      }),
    ).toBe('Imported 1 chat')
  })
})

describe('row copy', () => {
  it('shortens a source directory under the home folder', () => {
    expect(homePath('/Users/layon/.codex')).toBe('~/.codex')
    expect(homePath('/home/layon/.claude')).toBe('~/.claude')
    expect(homePath('/srv/codex')).toBe('/srv/codex')
  })

  it('renders elapsed time the way the sidebar does', () => {
    const now = 1_800_000_000_000
    expect(whenLabel(now - 2 * 60 * 60 * 1000, now)).toBe('2h ago')
    expect(whenLabel(now - 3000, now)).toBe('just now')
  })

  it('sums a call up as a verb and the argument that says the most', () => {
    expect(
      callSummary('Bash', {
        command: 'cd /repo/web && pnpm test\nmore',
        description: 'Run the web tests',
      }),
    ).toEqual({ kind: 'run', verb: 'Ran', detail: 'pnpm test' })
    expect(callSummary('exec', null)).toEqual({
      kind: 'run',
      verb: 'Ran a command',
      detail: '',
    })
    expect(callSummary('Read', { file_path: '/repo/src/App.tsx' })).toEqual({
      kind: 'read',
      verb: 'Read',
      detail: 'App.tsx',
    })
    expect(
      callSummary('apply_patch', {
        changes: { '/repo/a.ts': {}, '/repo/b.ts': {}, '/repo/c.ts': {} },
      }),
    ).toEqual({ kind: 'edit', verb: 'Edited', detail: 'a.ts and 2 more files' })
    expect(callSummary('Grep', { pattern: 'TODO' })).toMatchObject({
      verb: 'Searched',
      detail: 'TODO',
    })
    expect(callSummary('mcp__github__create_issue', {})).toMatchObject({
      kind: 'mcp',
      verb: 'create_issue',
      detail: 'github',
    })
    expect(callSummary('linear::search', {})).toMatchObject({ kind: 'mcp' })
    expect(callSummary('update_plan', { plan: [] })).toMatchObject({
      verb: 'Updated the plan',
    })
    expect(callSummary('Custom', { target: 'x', n: 2 })).toEqual({
      kind: 'other',
      verb: 'Custom',
      detail: 'x',
    })
  })

  it("sums up an ACP agent's call by its kind, never as an MCP tool", () => {
    expect(
      callSummary('agent::execute', {
        title: 'Run tests',
        kind: 'execute',
        command: 'cd /work/app && pnpm test\nmore',
      }),
    ).toEqual({ kind: 'run', verb: 'Ran', detail: 'pnpm test' })
    expect(
      callSummary('agent::execute', { title: 'Run tests', kind: 'execute' }),
    ).toEqual({ kind: 'run', verb: 'Ran a command', detail: 'Run tests' })
    expect(
      callSummary('agent::execute', {
        title: 'Enter the app',
        kind: 'execute',
        command: 'cd /work/app && ',
      }),
    ).toEqual({ kind: 'run', verb: 'Ran a command', detail: 'Enter the app' })
    expect(
      callSummary('agent::read', {
        title: 'read',
        kind: 'read',
        path: '/work/app/notes.txt',
      }),
    ).toEqual({ kind: 'read', verb: 'Read', detail: 'notes.txt' })
    expect(callSummary('agent::read', null)).toEqual({
      kind: 'read',
      verb: 'Read',
      detail: '',
    })
    expect(
      callSummary('agent::edit', { title: 'Edit a.ts', kind: 'edit' }),
    ).toEqual({ kind: 'edit', verb: 'Edited', detail: 'Edit a.ts' })
    expect(callSummary('agent::delete', { path: '/work/app/old.ts' })).toEqual({
      kind: 'edit',
      verb: 'Deleted',
      detail: 'old.ts',
    })
    expect(callSummary('agent::move', { path: '/work/app/b.ts' })).toEqual({
      kind: 'edit',
      verb: 'Moved',
      detail: 'b.ts',
    })
    expect(callSummary('agent::search', { title: 'TODO in src' })).toEqual({
      kind: 'search',
      verb: 'Searched',
      detail: 'TODO in src',
    })
    expect(
      callSummary('agent::fetch', { title: 'https://example.com/docs' }),
    ).toEqual({
      kind: 'fetch',
      verb: 'Fetched',
      detail: 'https://example.com/docs',
    })
    expect(callSummary('agent::plan', { title: 'Plan', kind: 'plan' })).toEqual(
      { kind: 'plan', verb: 'Updated the plan', detail: 'Plan' },
    )
    expect(callSummary('agent::think', { title: 'Weigh the options' })).toEqual(
      { kind: 'other', verb: 'Used a tool', detail: 'Weigh the options' },
    )
    expect(callSummary('agent::subagent', {})).toEqual({
      kind: 'other',
      verb: 'Used a tool',
      detail: '',
    })
    // only agent:: ids take the new branch
    expect(callSummary('harness::ask', {})).toMatchObject({ kind: 'mcp' })
  })
})

const transcript: PreviewMessage[] = [
  {
    id: 'u0',
    role: 'user',
    text: '<environment_context>\n<cwd>/repo</cwd>\n</environment_context>',
    timestamp: 0,
  },
  {
    id: 'u1',
    role: 'user',
    text: '<system-reminder>be brief</system-reminder>\nRun the tests',
    timestamp: 1,
  },
  {
    id: 'a1',
    role: 'assistant',
    text: '',
    timestamp: 2,
    calls: [
      {
        id: 'toolu_1',
        function_id: 'Bash',
        arguments: { command: 'pnpm test' },
      },
    ],
  },
  {
    id: 'r1',
    role: 'function_result',
    text: 'FAIL 1 test',
    timestamp: 3,
    call_id: 'toolu_1',
    function_id: 'Bash',
    is_error: true,
  },
  {
    id: 'r-orphan',
    role: 'function_result',
    text: 'ok',
    timestamp: 4,
    call_id: 'toolu_lost',
    function_id: 'Read',
  },
  { id: 'a2', role: 'assistant', text: 'One test fails.', timestamp: 5 },
]

describe('previewRows', () => {
  it('places each call where it happened and folds its result in', () => {
    const rows = previewRows(transcript)
    expect(rows.map((row) => row.kind)).toEqual([
      'text',
      'call',
      'call',
      'text',
    ])
    // A prompt shows the person's words; a turn of pure context is left out.
    expect(rows[0]).toMatchObject({ role: 'user', text: 'Run the tests' })
    expect(rows[1]).toEqual({
      kind: 'call',
      id: 'a1:toolu_1',
      functionId: 'Bash',
      call: 'run',
      verb: 'Ran',
      detail: 'pnpm test',
      failed: true,
    })
    // A result whose call fell outside the preview window still shows.
    expect(rows[2]).toMatchObject({
      functionId: 'Read',
      verb: 'Read a file',
      failed: false,
    })
  })

  it.each([
    ['Bash', { command: 'API_KEY=hunter2 make' }, 'API_KEY=••• make'],
    ['agent::execute', { command: 'mysql -phunter2 a' }, 'mysql -p••• a'],
    ['agent::execute', { title: 'API_KEY=hunter2 make' }, 'API_KEY=••• make'],
    [
      'WebFetch',
      { url: 'https://x.dev/?token=hunter2' },
      'https://x.dev/?token=•••',
    ],
    ['deploy', { how: 'deploy --token hunter2' }, 'deploy --token •••'],
    ['sign_in', { password: 'hunter2' }, '•••'],
  ])(
    'leaves a credential out of the row of a call: %s %j',
    (id, args, detail) => {
      const calls = [{ id: 'c1', function_id: id, arguments: args }]
      const rows = previewRows([
        { id: 'a1', role: 'assistant', text: '', timestamp: 1, calls },
      ])
      expect(rows).toEqual([expect.objectContaining({ kind: 'call', detail })])
    },
  )

  it('counts text turns and commands separately', () => {
    expect(previewCounts(transcript)).toEqual({ messages: 3, commands: 2 })
  })
})

describe('preview pane', () => {
  const conversation = {
    id: '0198ff66-9317-7000-8000-000000000001',
    source: 'claude-code' as const,
    title: 'Group the sidebar',
    cwd: '/home/layon/workspaces/workers',
    created_at: 1,
    updated_at: 2,
  }

  it('renders commands as quiet one-line rows under the conversation header', () => {
    const html = renderToStaticMarkup(
      <PreviewPane
        sourceLabel="Claude Code"
        conversation={conversation}
        preview={{ messages: transcript, warnings: [] }}
        error=""
        loading={false}
      />,
    )
    expect(html).toContain('Group the sidebar')
    expect(html).toContain('data-function-id="Bash"')
    expect(html).toContain('data-function-status="error"')
    expect(html).toContain('pnpm test')
    expect(html).not.toContain('Called')
    expect(html).toContain('3 messages · 2 commands')
    expect(html).toContain('data-preview-role="user"')
    expect(html).not.toContain('environment_context')
  })

  it('says the preview window once, quietly, and keeps warn tone for real problems', () => {
    const html = renderToStaticMarkup(
      <PreviewPane
        sourceLabel="Codex"
        conversation={{ ...conversation, message_count: 48, command_count: 9 }}
        preview={{
          messages: transcript,
          warnings: [
            'Reasoning, attachments, and subagent activity are not imported.',
            'Preview shows the last 50 messages; import includes the full history.',
            'The last record is still being written and was omitted.',
          ],
        }}
        error=""
        loading={false}
      />,
    )
    expect(html).toContain('Showing the last 3 of 48 messages')
    expect(html).toContain('48 messages · 9 commands')
    expect(html).not.toContain('Reasoning, attachments')
    expect(html).toContain('text-warn')
    expect(html).toContain('The last record is still being written')
  })

  it('titles an untitled history by its first prompt when the preview starts there', () => {
    const untitled = {
      ...conversation,
      title: '<system_instruction> You are working inside Conductor, a Mac',
      created_at: Date.UTC(2026, 9, 25),
    }
    expect(
      previewTitle(untitled, {
        messages: transcript,
        warnings: [],
      }),
    ).toBe('Run the tests')
    expect(
      previewTitle(untitled, {
        messages: transcript,
        truncated: true,
        warnings: [],
      }),
    ).toBe('workers · Oct 25')
  })

  it('shows the folder a continued chat will run in', () => {
    const moved = {
      ...conversation,
      cwd: '/work/app/sub',
      launch_cwd: '/work/app',
    }
    const chip = (continuing?: boolean) =>
      renderToStaticMarkup(
        <PreviewPane
          sourceLabel="Claude Code"
          conversation={moved}
          preview={null}
          error=""
          loading
          continuing={continuing}
        />,
      )
    expect(chip(true)).toContain('<span class="truncate">app</span>')
    expect(chip()).toContain('<span class="truncate">sub</span>')
  })

  it('asks for a selection before there is anything to show', () => {
    const html = renderToStaticMarkup(
      <PreviewPane
        sourceLabel="Codex"
        conversation={null}
        preview={null}
        error=""
        loading={false}
      />,
    )
    expect(html).toContain('Nothing to preview')
  })

  const session = {
    agent_session_id: 'ses_1',
    cwd: '/work/app',
    title: 'Fix the parser',
    updated_at: null,
  }
  const listedConversation = {
    ...sessionConversation(session),
    launch_cwd: session.cwd,
  }
  const pane = (props: Partial<Parameters<typeof PreviewPane>[0]>) =>
    renderToStaticMarkup(
      <PreviewPane
        listed
        sourceLabel="OpenCode"
        conversation={listedConversation}
        preview={null}
        error=""
        loading={false}
        continuing
        {...props}
      />,
    )

  it("says each state of a listed agent's preview in its own words", () => {
    expect(pane({ conversation: null })).toContain(
      'Choose a session to read the end of it here.',
    )
    const loading = pane({ loading: true })
    expect(loading).toMatch(
      /role="status"[^>]*>.*Asking OpenCode for this session/,
    )
    const unsupported = pane({
      unsupported: "OpenCode does not replay a session's messages.",
    })
    expect(unsupported).toContain('No preview')
    expect(unsupported).toContain('The session can still be continued.')
    const failed = pane({
      error: 'session/load failed: session gone',
      onRetry: vi.fn(),
    })
    expect(failed).toContain('role="alert"')
    expect(failed).toContain('OpenCode could not replay this session')
    expect(failed).toContain('session/load failed: session gone')
    expect(failed).toContain('Try again')
    const empty = pane({
      preview: { messages: [], truncated: false, warnings: [] },
    })
    expect(empty).toContain('Nothing to show')
    expect(empty).toContain('OpenCode replayed no messages for this session.')
    expect(empty).toMatch(/role="status"[^>]*>.*Nothing to show/)
    const shown = pane({
      preview: {
        messages: [
          { id: 'h0', role: 'user', text: 'Fix the parser please' },
          {
            id: 'h1',
            role: 'assistant',
            text: 'Fixed.',
            calls: [
              {
                id: 'c1',
                function_id: 'agent::read',
                arguments: {
                  title: 'read',
                  kind: 'read',
                  path: '/work/app/parser.ts',
                },
              },
            ],
          },
        ],
        truncated: true,
        warnings: [],
      },
    })
    expect(shown).toContain('Showing the latest activity')
    expect(shown).toContain('parser.ts')
    expect(shown).toContain('aria-label="OpenCode"')
    for (const html of [loading, unsupported, failed, empty, shown])
      expect(html).not.toContain('Invalid Date')
  })
})

describe('history row', () => {
  const conversation = {
    id: '0198ff66-9317-7000-8000-000000000002',
    source: 'codex' as const,
    title: 'Release lane next is dead',
    cwd: '/home/layon/workspaces/workers',
    created_at: 1,
    updated_at: 1_800_000_000_000 - 5 * 60 * 60 * 1000,
  }

  it('says a copy is imported and a listed session is continued', () => {
    const word = (status: 'importing' | 'done', listed: boolean) =>
      renderToStaticMarkup(
        <HistoryRow
          conversation={conversation}
          listed={listed}
          selected
          open={false}
          status={status}
          busy
          now={1_800_000_000_000}
          onToggle={vi.fn()}
          onOpen={vi.fn()}
        />,
      )
    expect(word('importing', false)).toContain('Importing')
    expect(word('done', false)).toContain('Imported')
    expect(word('importing', true)).toContain('Continuing')
    expect(word('importing', true)).not.toContain('Importing')
    expect(word('done', true)).toContain('Continued')
    expect(word('done', true)).not.toContain('Imported')
  })

  it('marks selection, the open preview, and the import outcome on the row', () => {
    const html = renderToStaticMarkup(
      <HistoryRow
        conversation={conversation}
        selected
        open
        status="failed"
        failure="history moved during import"
        busy={false}
        now={1_800_000_000_000}
        onToggle={vi.fn()}
        onOpen={vi.fn()}
      />,
    )
    expect(html).toContain('data-selected="true"')
    expect(html).toContain('type="checkbox"')
    expect(html).toContain('checked=""')
    expect(html).toContain('aria-current="true"')
    expect(html).toContain('data-status="failed"')
    expect(html).toContain('workers · 5h ago')
    expect(html).toContain('history moved during import')
    expect(html).toContain('Failed')
  })

  it('titles a row by the person’s words and counts its messages', () => {
    const html = renderToStaticMarkup(
      <HistoryRow
        conversation={{
          ...conversation,
          title:
            '<system_instruction>\nYou are in Conductor.\n</system_instruction>\nFix the release lane',
          message_count: 12,
        }}
        selected={false}
        open={false}
        busy={false}
        now={1_800_000_000_000}
        onToggle={vi.fn()}
        onOpen={vi.fn()}
      />,
    )
    expect(html).toContain('Fix the release lane')
    expect(html).not.toContain('system_instruction')
    expect(html).toContain('workers · 5h ago · 12 messages')
  })

  it('shows a listed session by title, folder and last update, with no count', () => {
    const html = renderToStaticMarkup(
      <HistoryRow
        conversation={sessionConversation({
          agent_session_id: 'ses_1',
          cwd: '/home/layon/workspaces/workers',
          title: 'Fix the parser',
          updated_at: new Date(
            1_800_000_000_000 - 5 * 60 * 60 * 1000,
          ).toISOString(),
        })}
        listed
        selected={false}
        open={false}
        busy={false}
        now={1_800_000_000_000}
        onToggle={vi.fn()}
        onOpen={vi.fn()}
      />,
    )
    expect(html).toContain('Fix the parser')
    // The whole folder, so two sessions in folders of the same name can be told apart.
    expect(html).toContain('~/workspaces/workers · 5h ago<')
    expect(html).not.toContain('message')
  })

  it('opens a previewable listed row as a file row, not a toggle', () => {
    const render = (previewable?: boolean) =>
      renderToStaticMarkup(
        <HistoryRow
          conversation={conversation}
          listed
          previewable={previewable}
          selected={false}
          open
          busy={false}
          now={1_800_000_000_000}
          onToggle={vi.fn()}
          onOpen={vi.fn()}
        />,
      )
    expect(render(true)).toContain('aria-current="true"')
    expect(render(true)).not.toContain('aria-pressed')
    expect(render()).toContain('aria-pressed="false"')
  })
})

describe('discovery states', () => {
  it('offers the other source when one has no history', () => {
    const html = renderToStaticMarkup(
      <SourceUnavailable
        source="codex"
        directory="/Users/layon/.codex"
        onSwitch={vi.fn()}
        onRetry={vi.fn()}
      />,
    )
    expect(html).toContain('No Codex history on this machine')
    expect(html).toContain('~/.codex')
    expect(html).toContain('Try Claude Code')
    expect(html).toContain('Check again')
  })

  it('keeps the raw error in mono beside a retry', () => {
    const html = renderToStaticMarkup(
      <DiscoveryFailed
        error="permission denied (os error 13)"
        onRetry={vi.fn()}
      />,
    )
    expect(html).toContain('role="alert"')
    expect(html).toContain('Could not read the history directory')
    expect(html).toContain('permission denied (os error 13)')
    expect(html).toContain('Retry')
    expect(html).toContain('Copy error')
  })

  it('says in place of the list why an agent’s sessions are not there', () => {
    const html = (
      answer: Parameters<typeof SessionsUnavailable>[0]['answer'],
    ) =>
      renderToStaticMarkup(
        <SessionsUnavailable
          agent="OpenCode"
          answer={answer}
          onRetry={vi.fn()}
        />,
      )
    for (const message of [
      'OpenCode cannot list its sessions.',
      'OpenCode cannot continue a session it started elsewhere.',
    ]) {
      const unsupported = html({ status: 'unsupported', message })
      // The agent's sentence is the only text: shown once, no second line, nothing to retry.
      expect(unsupported.split(message)).toHaveLength(2)
      expect(unsupported).not.toContain('could not list')
      expect(unsupported).not.toContain('Retry')
      expect(unsupported).not.toContain('Check again')
    }
    const signIn = html({
      status: 'sign_in',
      message: 'Sign in on this computer, then check again.',
    })
    expect(signIn).toContain('Sign in to OpenCode')
    expect(signIn).toContain('Sign in on this computer, then check again.')
    expect(signIn).toContain('Check again')
    expect(signIn).not.toContain('role="alert"')
    const failed = html({
      status: 'failed',
      message: 'The agent exited before it answered.',
    })
    expect(failed).toContain('role="alert"')
    expect(failed).toContain('OpenCode could not list its sessions')
    expect(failed).toContain('The agent exited before it answered.')
    expect(failed).toContain('Retry')
  })
})

describe('footer', () => {
  const noop = vi.fn()
  const handlers = {
    onCancel: noop,
    onImport: noop,
    onImportMore: noop,
    onRetryFailed: noop,
    onOpen: noop,
  }

  it('shows one primary action while browsing', () => {
    const html = renderToStaticMarkup(
      <ImportFooter
        phase="browse"
        selectedCount={3}
        canImport
        progress={{ done: 0, total: 0, title: '' }}
        summary={null}
        continueIn={null}
        {...handlers}
      />,
    )
    expect(html).toContain('Import 3 chats')
    expect(html).toContain('Cancel')
    expect(html).toContain('stay behind')
    expect(html).not.toContain('Open chat')
  })

  it('names the count on the primary action, and disables it with none', () => {
    const footer = (selectedCount: number) =>
      renderToStaticMarkup(
        <ImportFooter
          phase="browse"
          selectedCount={selectedCount}
          canImport={selectedCount > 0}
          progress={{ done: 0, total: 0, title: '' }}
          summary={null}
          continueIn={null}
          {...handlers}
        />,
      )
    expect(footer(1)).toContain('Import 1 chat<')
    expect(footer(0)).toMatch(/disabled=""[^>]*>Import</)
  })

  it('reports determinate progress while importing', () => {
    const html = renderToStaticMarkup(
      <ImportFooter
        phase="importing"
        selectedCount={3}
        canImport={false}
        progress={{ done: 1, total: 3, title: 'Second conversation' }}
        summary={null}
        continueIn={null}
        {...handlers}
      />,
    )
    expect(html).toContain('Importing 2 of 3')
    expect(html).toContain('Second conversation')
    expect(html).toContain('width:33%')
    expect(html).not.toContain('Cancel')
  })

  it('summarises a partial batch and keeps a way to retry', () => {
    const html = renderToStaticMarkup(
      <ImportFooter
        phase="done"
        selectedCount={0}
        canImport={false}
        progress={{ done: 3, total: 3, title: '' }}
        summary={{
          imported: 2,
          messages: 41,
          commands: 9,
          failed: 1,
          lastSessionId: 'session-z',
        }}
        continueIn={null}
        {...handlers}
      />,
    )
    expect(html).toContain(
      'Imported 2 chats · 41 messages · 9 commands · 1 failed',
    )
    expect(html).toContain('Open last imported')
    expect(html).toContain('Import more')
  })

  it('offers a retry when nothing was imported', () => {
    const html = renderToStaticMarkup(
      <ImportFooter
        phase="done"
        selectedCount={0}
        canImport={false}
        progress={{ done: 1, total: 1, title: '' }}
        summary={{
          imported: 0,
          messages: 0,
          commands: 0,
          failed: 1,
          lastSessionId: null,
        }}
        continueIn={null}
        {...handlers}
      />,
    )
    expect(html).toContain('role="alert"')
    expect(html).toContain('Nothing imported · 1 failed')
    expect(html).toContain('Retry failed')
  })

  const continueIn = (checked: boolean) =>
    renderToStaticMarkup(
      <ImportFooter
        phase="browse"
        selectedCount={1}
        canImport
        progress={{ done: 0, total: 0, title: '' }}
        summary={null}
        continueIn={{
          name: 'Claude Code',
          openElsewhere: 'Type /bg there first.',
          checked,
          onChange: noop,
        }}
        {...handlers}
      />,
    )

  it('offers to continue in the agent, and says what that means', () => {
    const html = continueIn(true)
    expect(html).toContain('Continue in Claude Code')
    expect(html).toContain('aria-checked="true"')
    expect(html).toContain('picks each session up')
    expect(html).not.toContain('stay behind')
  })

  it('keeps the plain note when the person turns it off', () => {
    const html = continueIn(false)
    expect(html).toContain('Continue in Claude Code')
    expect(html).toContain('aria-checked="false"')
    expect(html).toContain('stay behind')
  })

  it('shows no choice for a source that cannot continue', () => {
    const html = renderToStaticMarkup(
      <ImportFooter
        phase="browse"
        selectedCount={1}
        canImport
        progress={{ done: 0, total: 0, title: '' }}
        summary={null}
        continueIn={null}
        {...handlers}
      />,
    )
    expect(html).not.toContain('Continue in')
    expect(html).toContain('stay behind')
  })

  it('continues every chosen session in a listed agent, with no copy to choose', () => {
    const html = renderToStaticMarkup(
      <ImportFooter
        phase="browse"
        selectedCount={2}
        canImport
        progress={{ done: 0, total: 0, title: '' }}
        summary={null}
        continueIn={null}
        listedIn="OpenCode"
        {...handlers}
      />,
    )
    expect(html).toContain('>Continue 2 in OpenCode<')
    expect(html).not.toContain('aria-checked')
    expect(html).toContain(
      'earlier messages when OpenCode can replay them, and OpenCode picks the session up with everything it remembers. Close the session where it is open first.',
    )
    expect(html).not.toContain('opens empty')
    expect(html).not.toContain('stay behind')
  })

  it('speaks of continuing through a listed run, from the button to the summary', () => {
    const footer = (
      phase: 'browse' | 'importing' | 'done',
      summary: ImportSummary | null = null,
    ) =>
      renderToStaticMarkup(
        <ImportFooter
          phase={phase}
          selectedCount={1}
          canImport
          progress={{ done: 0, total: 2, title: 'Fix the parser' }}
          summary={summary}
          continueIn={null}
          listedIn="OpenCode"
          {...handlers}
        />,
      )
    const outcome = (imported: number, failed: number) => ({
      imported,
      messages: 0,
      commands: 0,
      failed,
      lastSessionId: imported ? 'chat-1' : null,
    })
    expect(footer('browse')).toContain('>Continue in OpenCode<')
    expect(footer('importing')).toContain('Continuing 1 of 2')
    expect(footer('done', outcome(2, 0))).toContain('Continued 2 chats')
    expect(footer('done', outcome(2, 0))).toContain('>Open last continued<')
    expect(footer('done', outcome(1, 1))).toContain(
      'Continued 1 chat · 1 failed',
    )
    expect(footer('done', outcome(0, 1))).toContain(
      'Nothing continued · 1 failed',
    )
  })
})

describe('mergePages', () => {
  const row = (id: string) => ({
    id,
    source: 'codex' as const,
    title: id,
    cwd: null,
    created_at: 1,
    updated_at: 1,
  })
  const page = (ids: string[], next: string | null) => ({
    source: 'codex' as const,
    directory: '/home/layon/.codex/sessions',
    warnings: [],
    available: true,
    conversations: ids.map(row),
    next_cursor: next,
  })

  it('keeps a conversation once when a history that is being written shifts onto the next page', () => {
    const merged = mergePages(
      {
        ...page(['a', 'b'], '2'),
        skipped: 1,
        skipped_histories: [{ id: 'x', reason: 'No messages' }],
      },
      {
        ...page(['b', 'c'], null),
        skipped: 2,
        // `x` shifted onto this page, as `b` did.
        skipped_histories: [
          { id: 'x', reason: 'No messages' },
          { id: 'y', reason: 'No messages' },
        ],
      },
    )
    expect(merged.conversations.map((c) => c.id)).toEqual(['a', 'b', 'c'])
    expect(merged.next_cursor).toBeNull()
    expect(merged.skipped).toBe(2)
    expect(merged.skipped_histories?.map((h) => h.id)).toEqual(['x', 'y'])
  })
})
