/**
 * The Chat cards, rendered through `react-dom/server` against a stubbed
 * `@iii-dev/console-ui` (the real package's JS entry throws: it is
 * compile-time only, served at runtime by the console's import map). Each
 * stub renders the props the cards hand it, so a test sees what reached
 * the shared parts.
 */

import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { formatDuration } from '@iii-dev/console-ui/format'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import {
  ANTIGRAVITY_OK,
  ANTIGRAVITY_TEXT,
  CLAUDE_FAILED,
  CLAUDE_OK,
  CLAUDE_REFUSED,
  call,
  errOutput,
  IMAGE_TEXT,
  ODD_CALLS,
  OPENCODE_BATCH,
  OPENCODE_CODE,
  OPENCODE_EDIT,
  OPENCODE_SHELL,
  okOutput,
  PLAN,
} from './fixtures'
import { MAX_FIELD_CHARS, MAX_OUTPUT_CHARS, parsePlan } from './parse'
import { createAgentCallRenderer } from './renderer'

interface MetaItem {
  label: ReactNode
  value: ReactNode
  tone?: string
}

/** The `onClick` of each Button rendered, in order. */
const { clicks } = vi.hoisted(() => ({ clicks: [] as Array<(() => void) | undefined> }))

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ children, onClick }: { children?: ReactNode; onClick?: () => void }) => {
    clicks.push(onClick)
    return <button data-stub="button">{children}</button>
  },
  Badge: ({ children, variant }: { children?: ReactNode; variant?: string }) => (
    <span data-stub="badge" data-variant={variant}>
      {children}
    </span>
  ),
  EmptyState: ({ title, description }: { title: string; description: string }) => (
    <div data-stub="empty-state">
      {title}
      {description}
    </div>
  ),
  Eyebrow: ({ children }: { children?: ReactNode }) => <span data-stub="eyebrow">{children}</span>,
  FileDiff: ({
    oldFile,
    newFile,
  }: {
    oldFile: { name: string; contents: string }
    newFile: { name: string; contents: string }
  }) => (
    <div data-stub="file-diff" data-name={oldFile.name}>
      <pre data-side="old">{oldFile.contents}</pre>
      <pre data-side="new">{newFile.contents}</pre>
    </div>
  ),
  JsonHighlight: ({ code }: { code: string }) => <pre data-stub="json-highlight">{code}</pre>,
  MetaRow: ({ items, children }: { items?: MetaItem[]; children?: ReactNode }) => (
    <div data-stub="meta-row">
      {(items ?? []).map((item, i) => (
        <span key={i} data-stub="meta-item" data-tone={item.tone}>
          <b>{item.label}</b> <i>{item.value}</i>
        </span>
      ))}
      {children}
    </div>
  ),
  TerminalCommandLine: ({ command, copy }: { command: string; copy?: boolean }) => (
    <div data-stub="command-line" data-copy={copy ? 'true' : undefined}>
      {command}
    </div>
  ),
  TerminalStream: ({ label, text, tone, ansi }: { label: string; text: string; tone?: string; ansi?: boolean }) => (
    <pre data-stub="terminal-stream" data-label={label} data-tone={tone} data-ansi={ansi ? 'true' : undefined}>
      {text}
    </pre>
  ),
  uiClasses: { pulse: 'iii-ui-pulse' },
}))

const renderer = createAgentCallRenderer()

const TRUNCATED = '<span data-stub="badge" data-variant="warn">truncated</span>'

/** The settled card's markup, entities decoded so commands read as typed. */
function html(message: FunctionCallMessage): string {
  const node = message.running ? renderer.tryRenderRunning?.(message) : renderer.tryRender(message)
  if (node == null) throw new Error(`no card for ${message.functionId}`)
  return renderToStaticMarkup(<>{node}</>)
    .replaceAll('&quot;', '"')
    .replaceAll('&#x27;', "'")
    .replaceAll('&lt;', '<')
    .replaceAll('&gt;', '>')
    .replaceAll('&amp;', '&')
}

/** The text of the stream with this label, or undefined. */
function stream(markup: string, label: string): string | undefined {
  const match = new RegExp(`<pre data-stub="terminal-stream" data-label="${label}"[^>]*>([\\s\\S]*?)</pre>`).exec(
    markup,
  )
  return match?.[1]
}

describe('renderer', () => {
  it('does_not_claim_another_workers_call', () => {
    for (const id of ['shell::exec', 'agent::call']) {
      const message = { ...CLAUDE_OK, functionId: id }
      expect(renderer.tryRender(message)).toBeNull()
      expect(renderer.tryRenderRunning?.({ ...message, running: true })).toBeNull()
    }
  })

  it('falls_through_on_data_it_cannot_read', () => {
    for (const input of [null, 'x', []]) {
      expect(renderer.tryRender({ ...CLAUDE_OK, input })).toBeNull()
      expect(renderer.tryRenderRunning?.({ ...CLAUDE_OK, input, running: true })).toBeNull()
    }
    for (const output of [undefined, { ok: true }, { error: 'x' }]) {
      expect(renderer.tryRender({ ...CLAUDE_OK, output })).toBeNull()
    }
    expect(renderer.tryRender({ ...CLAUDE_OK, pendingApproval: true })).toBeNull()
    expect(renderer.tryRenderRunning?.({ ...CLAUDE_OK, pendingApproval: true, running: true })).toBeNull()
  })

  it('never_throws_on_odd_data', () => {
    for (const message of ODD_CALLS) {
      for (const m of [message, { ...message, running: true }]) {
        const node = m.running ? renderer.tryRenderRunning?.(m) : renderer.tryRender(m)
        expect(() => renderToStaticMarkup(<>{node}</>)).not.toThrow()
      }
    }
  })

  it('an_execute_call_shows_the_command_the_output_and_the_exit_code', () => {
    const markup = html(CLAUDE_FAILED)
    expect(markup).toContain('for i in $(seq 1 60); do iii call compose::operation operation_id=x; sleep 3; done')
    expect(markup).toContain('Poll the add operation until it finishes')
    expect(markup).toContain('<span data-stub="badge" data-variant="alert">exit 1</span>')
    const output = stream(markup, 'output')
    expect(output).toBe('{\n  "completed": 3\n}')
    expect(markup).not.toContain('```')
    expect(markup).not.toContain('Exit code 1')
    expect(markup).toMatch(/data-label="output" data-tone="err"/)
    expect(markup).toContain('<b>sandbox</b> <i>off</i>')
    expect(markup).not.toContain('data-tone="warn"')
  })

  it('an_execute_call_shows_its_timeout', () => {
    const withTimeout = (timeout: unknown, running = false) =>
      call(
        'agent::execute',
        { input: { command: 'make', timeout, dangerouslyDisableSandbox: true }, kind: 'execute', title: 'make' },
        running ? undefined : okOutput('ok'),
        { running },
      )
    const timeout = `<b>timeout</b> <i>${formatDuration(120000)}</i>`
    expect(html(withTimeout(120000))).toContain(timeout)
    for (const odd of [0, -5, '120000', Number.POSITIVE_INFINITY, Number.NaN]) {
      expect(html(withTimeout(odd))).not.toContain('<b>timeout</b>')
    }
    // The running state keeps its metadata strip.
    const running = html(withTimeout(120000, true))
    expect(running).toContain('calling…')
    expect(running).toContain(timeout)
    expect(running).toContain('<b>sandbox</b> <i>off</i>')
  })

  it('a_capped_or_over_bound_result_says_truncated', () => {
    for (const text of ['out\n… [truncated]', 'x'.repeat(MAX_OUTPUT_CHARS + 1)]) {
      for (const message of [CLAUDE_OK, OPENCODE_CODE]) {
        expect(html({ ...message, output: okOutput(text) })).toContain(TRUNCATED)
      }
    }
    expect(html(CLAUDE_OK)).not.toContain('truncated')
    expect(html(OPENCODE_CODE)).not.toContain('truncated')
  })

  it('a_successful_claude_call_claims_no_exit_code', () => {
    const markup = html(CLAUDE_OK)
    expect(markup).not.toContain('exit 0')
    expect(markup).not.toContain('failed')
    const own = html({ ...CLAUDE_OK, output: okOutput('```console\nExit code 2\n```') })
    expect(stream(own, 'output')).toBe('Exit code 2')
    expect(own).not.toContain('exit 2')
  })

  it('a_nonzero_exit_on_a_success_tints_the_output', () => {
    const markup = html({
      ...ANTIGRAVITY_OK,
      output: okOutput(ANTIGRAVITY_TEXT.replace('code 0.', 'code 1.')),
    })
    expect(markup).toContain('<span data-stub="badge" data-variant="alert">exit 1</span>')
    expect(markup).toMatch(/data-label="output" data-tone="err"/)
  })

  it('an_antigravity_call_shows_its_code_and_duration', () => {
    const markup = html(ANTIGRAVITY_OK)
    expect(markup).toContain('<span data-stub="badge" data-variant="accent">exit 0</span>')
    expect(markup).toContain(`>${formatDuration(1000)}</span>`)
    expect(markup).not.toContain('Command output:')
    expect(stream(markup, 'output')).toBe('{\n  "workers": []\n}\n')
    expect(markup).toContain('List connected iii workers')
  })

  it('a_long_command_is_shown_whole_too', () => {
    const long = 'x'.repeat(200)
    const withInput = (command: string) =>
      call('agent::execute', { input: { command }, kind: 'execute', title: command }, okOutput('ok'))
    expect(stream(html(withInput(long)), 'command')).toBe(long)
    expect(stream(html(withInput('echo a\necho b')), 'command')).toBe('echo a\necho b')
    expect(stream(html(withInput('ls')), 'command')).toBeUndefined()
  })

  it('ansi_codes_reach_the_stream_untouched', () => {
    const markup = html({ ...CLAUDE_OK, output: okOutput('```console\n\u001b[1mbold\u001b[0m\n```') })
    expect(markup).toMatch(/data-label="output"[^>]*data-ansi="true"/)
    expect(stream(markup, 'output')).toBe('\u001b[1mbold\u001b[0m')
  })

  it('an_empty_output_says_so', () => {
    for (const text of ['"(Bash completed with no output)"', '(no output)', '```console\n```']) {
      const markup = html({ ...CLAUDE_OK, output: okOutput(text) })
      expect(markup).toContain('No output')
      expect(stream(markup, 'output')).toBeUndefined()
    }
  })

  it('an_image_result_shows_a_note', () => {
    const read = call(
      'agent::read',
      { input: { file_path: '/work/a.png' }, kind: 'read', title: 'Read a.png', locations: [{ path: '/work/a.png' }] },
      okOutput(IMAGE_TEXT),
    )
    for (const message of [{ ...CLAUDE_OK, output: okOutput(IMAGE_TEXT) }, read]) {
      const markup = html(message)
      expect(markup).toContain('The result is an image')
      expect(markup).not.toContain('iVBOR')
    }
  })

  it('an_image_result_with_its_picture_says_so_without_the_raw_pointer', () => {
    const output = {
      content: [
        { type: 'text', text: '[{"source":{"data":"<image>","media_type":"image/png","type":"base64"},"type":"image"}]' },
        { type: 'image', mime: 'image/png', data: '', attachment_id: 'a_1' },
      ],
      details: null,
    }
    const read = call(
      'agent::read',
      { input: { file_path: '/work/a.png' }, kind: 'read', title: 'Read a.png', locations: [{ path: '/work/a.png' }] },
      output,
    )
    for (const message of [{ ...CLAUDE_OK, output }, read]) {
      const markup = html(message)
      expect(markup).toContain('The result is a picture.')
      expect(markup).not.toContain('see the raw response')
    }
  })

  it('a_result_that_is_only_a_picture_says_so_not_that_it_is_empty', () => {
    const output = {
      content: [{ type: 'image', mime: 'image/png', data: '', attachment_id: 'a_1' }],
      details: null,
    }
    const read = call(
      'agent::read',
      { input: { file_path: '/work/a.png' }, kind: 'read', title: 'Read a.png', locations: [{ path: '/work/a.png' }] },
      output,
    )
    for (const message of [{ ...CLAUDE_OK, output }, read]) {
      const markup = html(message)
      expect(markup).toContain('The result is a picture.')
      expect(markup).not.toContain('printed nothing')
      expect(markup).not.toContain('returned nothing')
    }
  })

  it('a_running_execute_call_shows_the_command_only', () => {
    const markup = html({ ...CLAUDE_OK, running: true, output: undefined })
    expect(markup).toContain('iii call engine::workers::list')
    expect(markup).toContain('calling…')
    expect(markup).toContain('iii-ui-pulse')
    expect(markup).not.toContain('data-copy')
    expect(markup).not.toContain('exit')
    // tryRender of a running call draws the same running state.
    const viaTryRender = renderer.tryRender({ ...CLAUDE_OK, running: true, output: undefined })
    expect(renderToStaticMarkup(<>{viaTryRender}</>)).toContain('calling…')
  })

  it('a_huge_input_is_bounded', () => {
    const huge = 'x'.repeat(MAX_FIELD_CHARS * 4)
    const markup = html(
      call('agent::execute', { input: { command: huge }, kind: 'execute', title: '' }, okOutput('ok')),
    )
    expect(markup.length).toBeLessThan(MAX_FIELD_CHARS * 3)
    expect(markup).toContain('truncated')
    expect(markup).not.toContain('data-copy')

    const edit = html(
      call(
        'agent::edit',
        { input: { content: 'y'.repeat(MAX_FIELD_CHARS + 1), path: '/work/big.txt' }, kind: 'edit', title: 'write' },
        okOutput('ok'),
      ),
    )
    expect(edit).not.toContain('data-stub="file-diff"')
    expect(stream(edit, 'content')).toHaveLength(MAX_FIELD_CHARS)
    expect(edit).toContain('truncated')
  })

  it('a_failed_call_with_no_code_says_failed', () => {
    const markup = html(CLAUDE_REFUSED)
    expect(markup).toContain('<span data-stub="badge" data-variant="alert">failed</span>')
    expect(markup).toContain("The user doesn't want to proceed with this tool use.")
  })

  it('a_plan_is_a_checklist_with_its_count', () => {
    const markup = html(PLAN)
    expect(markup).toContain('1 of 4 done')
    const entries = [...markup.matchAll(/<li data-status="(\w+)"><svg[^>]*aria-label="([^"]+)"/g)].map((m) => [
      m[1],
      m[2],
    ])
    expect(entries).toEqual([
      ['done', 'done'],
      ['active', 'in progress'],
      ['pending', 'pending'],
      ['unknown', 'unknown'],
    ])
    expect(markup).toContain('Write the test')
    expect(html({ ...PLAN, output: okOutput('The plan is empty.') })).toContain('The plan is empty')
  })

  it('a_long_plan_says_how_many_more', () => {
    const lines = Array.from({ length: 55 }, (_, i) => `[ ] step ${i}`)
    const text = `Plan: 0 of 55 done\n${lines.join('\n')}`
    expect(parsePlan(text)?.more).toBe(5)
    const markup = html({ ...PLAN, output: okOutput(text) })
    expect(markup.match(/<li/g)).toHaveLength(50)
    expect(markup).toContain('and 5 more')
  })

  it('an_unreadable_plan_keeps_the_generic_card', () => {
    expect(renderer.tryRender({ ...PLAN, output: okOutput('Something else') })).toBeNull()
  })

  it('an_opencode_edit_shows_its_title_and_diff', () => {
    const markup = html(OPENCODE_EDIT)
    expect(markup).toContain('>write</div>')
    expect(markup).toContain('<div data-stub="file-diff" data-name="/work/o/hello.txt">')
    expect(markup).toContain('<pre data-side="old"></pre><pre data-side="new">oi\n</pre>')
    expect(stream(markup, 'content')).toBeUndefined()
    expect(stream(markup, 'result')).toBe('Created file successfully: hello.txt')
  })

  it('a_claude_edit_shows_a_diff_and_its_path_once', () => {
    const markup = html(
      call(
        'agent::edit',
        {
          input: { file_path: '/work/a.ts', old_string: 'a', new_string: 'b', replace_all: false },
          kind: 'edit',
          locations: [{ path: '/work/a.ts' }],
          title: 'Edit a.ts',
        },
        okOutput('Edited /work/a.ts'),
      ),
    )
    expect(markup).toContain('<pre data-side="old">a</pre><pre data-side="new">b</pre>')
    expect(markup).toContain('<b>path</b> <i>/work/a.ts</i>')
    expect(markup).not.toContain('<b>file_path</b>')
    expect(markup).toContain('<b>replace_all</b> <i>false</i>')
  })

  it('opencode_shell_code_gets_the_command_card', () => {
    const markup = html(OPENCODE_SHELL)
    expect(markup).toContain('<div data-stub="command-line" data-copy="true">cat hello.txt && ls -l hello.txt</div>')
    expect(stream(markup, 'output')).toContain('hello.txt')
  })

  it('opencode_code_mode_shows_its_code', () => {
    const markup = html(OPENCODE_CODE)
    expect(stream(markup, 'code')).toBe('const r = await search({ query: "todo" });\nreturn r;')
    expect(markup).not.toContain('exit')
    expect(stream(markup, 'result')).toBe('{"items":[],"remaining":0,"next":null}')
  })

  it('a_string_array_field_is_a_stream_and_any_other_value_is_json', () => {
    const batch = html(OPENCODE_BATCH)
    expect(stream(batch, 'commands')).toBe('iii call engine::workers::list\nx')
    expect(stream(batch, 'queries')).toBe('w')
    const value = { a: [1, 'b'], c: null }
    const markup = html(call('agent::other', { input: { opts: value }, kind: 'other', title: 'x' }, okOutput('ok')))
    expect(markup).toContain(
      `<div class="acp-ui-field"><span data-stub="eyebrow">opts</span><pre data-stub="json-highlight">${JSON.stringify(value, null, 2)}</pre></div>`,
    )
    expect(stream(markup, 'opts')).toBeUndefined()
  })

  it('locations_and_fields_are_bounded', () => {
    const locations = Array.from({ length: 8 }, (_, i) => ({ path: `/work/f${i}` }))
    const input: Record<string, unknown> = { _meta: 'hidden' }
    for (let i = 0; i < 20; i++) input[`k${String(i).padStart(2, '0')}`] = i
    const markup = html(call('agent::read', { input, kind: 'read', title: 'Read', locations }, okOutput('ok')))
    expect(markup.match(/<b>path<\/b>/g)).toHaveLength(5)
    expect(markup).toContain('<b>more</b> <i>+3</i>')
    expect(markup.match(/<b>k\d\d<\/b>/g)).toHaveLength(12)
    expect(markup).toContain('8 more fields in the raw request')
    expect(markup).not.toContain('_meta')
  })

  it('a_tool_call_that_failed_says_failed_and_tints_the_result', () => {
    const markup = html({ ...OPENCODE_CODE, output: errOutput('boom') })
    expect(markup).toContain('<span data-stub="badge" data-variant="alert">failed</span>')
    expect(markup).toMatch(/data-label="result" data-tone="err"/)
  })

  it('matches_only_its_own_ids', () => {
    expect(renderer.isMatch('agent::plan')).toBe(true)
    expect(renderer.isMatch('agent::execute')).toBe(true)
    expect(renderer.isMatch('agent::call')).toBe(false)
    expect(renderer.isMatch('agent::session::get')).toBe(false)
  })

  it('declares_a_function_id_label', () => {
    const Label = renderer.FunctionIdLabel
    expect(Label).toBeDefined()
    if (Label) {
      expect(renderToStaticMarkup(<Label functionId="agent::execute" />)).toBe(
        '<span style="color:var(--color-ink-faint)">agent::</span>' +
          '<span style="color:var(--color-ink);font-weight:500">execute</span>',
      )
    }
  })

  it('declares_a_row_summary_for_what_it_owns', () => {
    expect(renderer.rowSummary?.(CLAUDE_OK)).toEqual({
      title: 'List connected iii workers',
      subtitle: 'iii call engine::workers::list',
    })
    expect(renderer.rowSummary?.({ ...CLAUDE_OK, functionId: 'agent::call' })).toBeNull()
    expect(renderer.rowSummary?.({ ...CLAUDE_OK, pendingApproval: true })).toBeNull()
    expect(renderer.rowSummary?.({ ...CLAUDE_OK, input: 'x' })).toBeNull()
  })

  it('a_running_call_shows_its_progress_in_place_of_calling', () => {
    const fetch = (input: Record<string, unknown>) =>
      call('agent::fetch', { kind: 'fetch', title: 'Fetch', ...input }, undefined, { running: true })
    const markup = html(fetch({ progress: 'half of it' }))
    expect(stream(markup, 'progress')).toBe('half of it')
    expect(markup).not.toContain('calling…')
    expect(html(fetch({ progress: '  ' }))).toContain('calling…')
    const execute = call(
      'agent::execute',
      { kind: 'execute', title: 'make', input: { command: 'make' }, progress: 'building' },
      undefined,
      { running: true },
    )
    expect(stream(html(execute), 'progress')).toBe('building')
  })
})

describe('a sub-agent card', () => {
  const input = { title: 'Explore', description: 'Find the bug', session_id: 's_child' }
  const subagent = (output: unknown, extra: Record<string, unknown> = {}) =>
    call('agent::subagent', { ...input, ...extra }, output)

  it('runs_until_its_result_comes_whatever_the_turn_says', () => {
    for (const message of [subagent(undefined), { ...subagent(undefined), running: true }]) {
      const markup = html(message)
      expect(markup).toContain('Explore')
      expect(markup).toContain('Find the bug')
      expect(markup).toContain('<span data-stub="badge" data-variant="accent">working</span>')
      expect(markup).toContain('iii-ui-pulse')
    }
    expect(renderer.rowSummary?.(subagent(undefined))).toEqual({ title: 'Explore', subtitle: 'sub-agent · working' })
  })

  it('shows_the_reply_or_how_it_ended', () => {
    const done = html(subagent(okOutput('The bug is in a.rs')))
    expect(done).toContain('<p class="acp-ui-reply" dir="auto">The bug is in a.rs</p>')
    expect(done).toContain('<span data-stub="badge">finished</span>')
    expect(done).not.toContain('iii-ui-pulse')
    const failed = html(subagent(errOutput('The sub-agent failed: boom')))
    expect(failed).toContain('The sub-agent failed: boom')
    expect(failed).toContain('<span data-stub="badge" data-variant="alert">failed</span>')
    expect(renderer.rowSummary?.(subagent(errOutput('x')))?.subtitle).toBe('sub-agent · failed')
    expect(renderer.tryRender(subagent({ ok: true }))).toBeNull()
  })

  it('hides_a_description_equal_to_its_title', () => {
    const markup = html(subagent(undefined, { description: ' Explore ' }))
    expect(markup).not.toContain('acp-ui-desc')
    expect(markup).toContain('calling…')
  })

  it('opens_its_session_when_the_console_can', () => {
    expect(html(subagent(undefined))).not.toContain('data-stub="button"')
    const opened: string[] = []
    const linked = createAgentCallRenderer((id) => opened.push(id))
    clicks.length = 0
    const node = linked.tryRender(subagent(okOutput('ok')))
    expect(renderToStaticMarkup(<>{node}</>)).toContain('<button data-stub="button">Open</button>')
    clicks[0]?.()
    expect(opened).toEqual(['s_child'])
    // A card without a session has nothing to open.
    const bare = linked.tryRender(subagent(undefined, { session_id: undefined }))
    expect(renderToStaticMarkup(<>{bare}</>)).not.toContain('data-stub="button"')
  })
})
