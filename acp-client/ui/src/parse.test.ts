import { describe, expect, it } from 'vitest'
import { ANTIGRAVITY_TEXT, IMAGE_TEXT, PLAN_TEXT } from './fixtures'
import {
  argsOf,
  type CallArgs,
  cleanText,
  commandOf,
  cutText,
  descriptionOf,
  editDiffOf,
  isAgentToolCall,
  isExecuteCall,
  isImageResult,
  KINDS,
  MAX_FIELD_CHARS,
  MAX_OUTPUT_CHARS,
  oneLine,
  parseExecute,
  parsePlan,
  resultOf,
} from './parse'

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/

function args(input: Record<string, unknown>, kind = 'execute', title = ''): CallArgs {
  const parsed = argsOf({ input, kind, title })
  if (!parsed) throw new Error('argsOf refused a plain object')
  return parsed
}

describe('parse', () => {
  it('claims_the_acp_kinds_and_nothing_else', () => {
    for (const kind of KINDS) expect(isAgentToolCall(`agent::${kind}`)).toBe(true)
    for (const id of [
      'agent::call',
      'agent::session::get',
      'agent::events',
      'agent::',
      'agent::Execute',
      'shell::exec',
      'harness::ask',
    ]) {
      expect(isAgentToolCall(id)).toBe(false)
    }
  })

  it('reads_the_command_each_agent_sends', () => {
    expect(
      commandOf(args({ command: 'iii call engine::workers::list', description: 'List connected iii workers' })),
    ).toBe('iii call engine::workers::list')
    expect(
      commandOf(args({ CommandLine: 'iii call engine::workers::list', toolSummary: 'List connected iii workers' })),
    ).toBe('iii call engine::workers::list')
    expect(commandOf(args({ command: ['ls', '-la'] }))).toBe('ls -la')
    expect(commandOf(args({ command: ['bash', '-lc', 'cargo test -- --nocapture'] }))).toBe('cargo test -- --nocapture')
    expect(commandOf(args({ code: 'cat hello.txt', language: 'shell' }, 'other'))).toBe('cat hello.txt')
    expect(commandOf(args({ code: 'return 1' }, 'other'))).toBeUndefined()
    expect(commandOf(args({}, 'execute', 'make test'))).toBe('make test')
    expect(commandOf(args({}, 'execute', 'Terminal'))).toBeUndefined()
    expect(commandOf(args({}, 'other'))).toBeUndefined()
    expect(commandOf(args({ command: '   ' }, 'execute', 'x'))).toBe('x')

    expect(isExecuteCall('agent::other', args({ code: 'ls', language: 'shell' }, 'other'))).toBe(true)
    expect(isExecuteCall('agent::other', args({ code: 'ls' }, 'other'))).toBe(false)
  })

  // As Codex writes them: its adapter leaves the shell on a line that does several things.
  it.each([
    ["/bin/zsh -lc 'cat a.txt && rg todo src'", 'cat a.txt && rg todo src'],
    ["/usr/bin/bash -c 'cat a\nrg b'", 'cat a\nrg b'],
    ["/opt/homebrew/bin/bash -lc 'a; b'", 'a; b'],
    ['/bin/bash -lc ls', 'ls'],
    ["/bin/bash -lc 'ls' \t\n", 'ls'],
    ['/bin/bash -lc ls\\ ', 'ls '],
    [`/bin/zsh -lc "echo 'one' && echo \\"\\$HOME\\""`, `echo 'one' && echo "$HOME"`],
    [`/bin/zsh -lc 'echo it'"'"'s; ls'`, "echo it's; ls"],
    ["/bin/zsh -lc 'echo it'\\''s; ls'", "echo it's; ls"],
  ])('shows_the_script_without_its_shell: %s', (command, shown) => {
    expect(commandOf(args({ command }))).toBe(shown)
  })

  it.each([
    // Something else runs, or runs too.
    "sudo /bin/sh -c 'ls'",
    "/work/project/bash -lc 'ls'",
    "/bin/sh -c 'a' 'b'",
    "/bin/zsh -lc 'a' && b",
    "/bin/zsh -lc 'a' > out.txt",
    "/bin/zsh -lc \n'a'",
    // Not a space to the shell: it belongs to the name.
    "/bin/bash -c 'cat report'\u00a0",
    // The outer shell fills this in first.
    '/bin/bash -c "echo $HOME"',
    '/bin/bash -c $SCRIPT',
    // Nothing to run is left, or it isn't a script.
    "/bin/zsh -lc ''",
    "/bin/zsh -lc 'unfinished",
    '/bin/zsh -l script.sh',
    'bash script.sh',
    'git commit -c x',
  ])('keeps_a_command_that_is_more_than_a_shell_and_its_script: %s', (command) => {
    expect(commandOf(args({ command }))).toBe(command)
  })

  it('reads_the_description_from_any_key', () => {
    expect(descriptionOf(args({ description: 'List\n  files' }))).toBe('List files')
    expect(descriptionOf(args({ command_description: 'List files' }))).toBe('List files')
    expect(descriptionOf(args({ toolSummary: 'List files' }))).toBe('List files')
    expect(descriptionOf(args({ description: 'a', command_description: 'b' }))).toBe('a')
    const long = descriptionOf(args({ description: 'x'.repeat(400) }))
    expect(long).toHaveLength(300)
    expect(long?.endsWith('…')).toBe(true)
    expect(descriptionOf(args({ description: '  ' }))).toBeUndefined()
  })

  it('reads_the_result_from_both_output_shapes', () => {
    expect(
      resultOf({
        content: [{ type: 'text', text: 'a' }, { type: 'image' }, { type: 'text', text: 'b' }],
        details: null,
      }),
    ).toEqual({ text: 'ab', failed: false, pictures: 1 })
    expect(
      resultOf({
        error: { kind: 'function_error', message: 'x y', details: null, content: [{ type: 'text', text: 'x\ny' }] },
      }),
    ).toEqual({ text: 'x\ny', failed: true, pictures: 0 })
    for (const odd of [undefined, null, 'x', [], { content: 'x' }, { error: 'x' }, { error: { message: 'x' } }]) {
      expect(resultOf(odd)).toBeNull()
    }
  })

  it('strips_claudes_console_fence', () => {
    expect(cleanText('```console\n{\n  "a": 1\n}\n```').text).toBe('{\n  "a": 1\n}')
  })

  it('strips_a_longer_fence', () => {
    expect(cleanText('````\n   1→# Title\n   2→```sh\n   3→ls\n   4→```\n````').text).toBe(
      '   1→# Title\n   2→```sh\n   3→ls\n   4→```',
    )
  })

  it('keeps_a_text_that_does_not_open_with_a_fence', () => {
    expect(cleanText('x\n```')).toEqual({ text: 'x\n```', truncated: false })
  })

  it('a_fence_cut_by_the_cap_loses_its_opening_line_only', () => {
    expect(cleanText('```console\nabc\n… [truncated]')).toEqual({ text: 'abc', truncated: true })
  })

  it('unquotes_a_json_string_result', () => {
    expect(cleanText('"(Bash completed with no output)"').text).toBe('(Bash completed with no output)')
    expect(cleanText('"a" and "b"').text).toBe('"a" and "b"')
  })

  it('turns_crlf_into_lf', () => {
    expect(cleanText('a\r\nb\rc').text).toBe('a\nb\nc')
  })

  it('cuts_text_over_the_bound', () => {
    const { text, truncated } = cleanText('a'.repeat(MAX_OUTPUT_CHARS) + 'z'.repeat(10))
    expect(truncated).toBe(true)
    expect(text.startsWith('a'.repeat(MAX_OUTPUT_CHARS / 2))).toBe(true)
    expect(text.endsWith('z'.repeat(10))).toBe(true)
    expect(text).toContain('\n… 10 characters cut …\n')
  })

  it('cuts_never_split_a_surrogate_pair', () => {
    expect(oneLine(`${'a'.repeat(8)}😀b`, 10)).toBe('aaaaaaaa…')
    expect(cutText(`${'a'.repeat(8)}😀`, 9)).toEqual({ text: 'a'.repeat(8), cut: true })
    const half = MAX_OUTPUT_CHARS / 2
    // An emoji across the head's end: the head ends before it.
    const atHead = cleanText(`${'a'.repeat(half - 1)}😀${'b'.repeat(half + 10)}`).text
    expect(atHead).not.toMatch(LONE_SURROGATE)
    expect(atHead.startsWith(`${'a'.repeat(half - 1)}\n… `)).toBe(true)
    // An emoji across the tail's start: the tail starts after it.
    const atTail = cleanText(`${'a'.repeat(half + 10)}😀${'b'.repeat(half - 1)}`).text
    expect(atTail).not.toMatch(LONE_SURROGATE)
    expect(atTail.endsWith(`…\n${'b'.repeat(half - 1)}`)).toBe(true)
  })

  it('spots_an_image_result', () => {
    expect(isImageResult(IMAGE_TEXT)).toBe(true)
    expect(isImageResult('```console\n"type": "image"\n```')).toBe(false)
    expect(isImageResult('plain')).toBe(false)
  })

  it('reads_an_edit_diff', () => {
    expect(editDiffOf(args({ file_path: '/work/a.ts', old_string: 'a', new_string: 'b' }, 'edit'))).toEqual({
      name: '/work/a.ts',
      oldText: 'a',
      newText: 'b',
      keys: ['old_string', 'new_string'],
    })
    expect(editDiffOf(args({ content: 'oi\n', path: '/work/o/hello.txt' }, 'edit'))).toEqual({
      name: '/work/o/hello.txt',
      oldText: '',
      newText: 'oi\n',
      keys: ['content'],
    })
    expect(editDiffOf(args({ content: 'oi\n', path: '/work/o/hello.txt' }, 'other'))).toBeNull()
    expect(editDiffOf(args({ content: 'x'.repeat(MAX_FIELD_CHARS + 1), path: 'p' }, 'edit'))).toBeNull()
    expect(editDiffOf(args({ path: 'x' }, 'edit'))).toBeNull()
  })

  it('reads_claudes_exit_code_line', () => {
    const failed = parseExecute('```\nExit code 1\n{\n  "completed": 3\n}\n```', true)
    expect(failed.exitCode).toBe(1)
    expect(failed.output).toBe('{\n  "completed": 3\n}')
    const ownOutput = parseExecute('```console\nExit code 2\n```', false)
    expect(ownOutput.exitCode).toBeUndefined()
    expect(ownOutput.output).toBe('Exit code 2')
    expect(parseExecute('```console\n{}\n```', false).exitCode).toBeUndefined()
    const refused = parseExecute("```\nThe user doesn't want to proceed with this tool use.\n```", true)
    expect(refused.exitCode).toBeUndefined()
    expect(refused.output).toBe("The user doesn't want to proceed with this tool use.")
  })

  it('reads_antigravitys_header', () => {
    const ok = parseExecute(ANTIGRAVITY_TEXT, false)
    expect(ok).toEqual({ exitCode: 0, durationMs: 1000, output: '{\n  "workers": []\n}\n', truncated: false })
    const backwards = parseExecute(
      'Created At: 2026-12-04T12:56:55-03:00\nCompleted At: 2026-12-04T12:56:54-03:00\nCommand exited with code 0.\n\nCommand output:\nx',
      false,
    )
    expect(backwards.durationMs).toBeUndefined()
    expect(backwards.exitCode).toBe(0)
    const soon = parseExecute(
      'Created At: soon\nCompleted At: 2026-12-04T12:56:54-03:00\nCommand exited with code 2\n\nCommand output:\nx',
      false,
    )
    expect(soon.durationMs).toBeUndefined()
    expect(soon.exitCode).toBe(2)
    expect(soon.output).toBe('x')
    // No `Command output:` line: the text past the recognised lines.
    expect(parseExecute('Created At: a\nCompleted At: b\nCommand exited with code 1.\nboom', false)).toEqual({
      exitCode: 1,
      output: 'boom',
      truncated: false,
    })
  })

  it('reads_the_plan_checklist', () => {
    const plan = parsePlan(PLAN_TEXT)
    expect(plan?.done).toBe(1)
    expect(plan?.total).toBe(4)
    expect(plan?.entries.map((e) => e.status)).toEqual(['done', 'active', 'pending', 'unknown'])
    expect(plan?.entries[1]?.text).toBe('Write the test')

    const lines = Array.from({ length: 50 }, (_, i) => `[x] step ${i}`)
    const long = parsePlan(`Plan: 50 of 60 done\n${lines.join('\n')}\n… and 10 more`)
    expect(long?.entries).toHaveLength(50)
    expect(long?.more).toBe(10)
    const over = Array.from({ length: 55 }, (_, i) => `[ ] step ${i}`)
    const capped = parsePlan(`Plan: 0 of 55 done\n${over.join('\n')}`)
    expect(capped?.entries).toHaveLength(50)
    expect(capped?.more).toBe(5)

    expect(parsePlan('The plan is empty.')).toEqual({ done: 0, total: 0, entries: [], more: 0 })
    expect(parsePlan('Something else')).toBeNull()
    expect(parsePlan('Plan: 0 of 1 done\nnote')?.entries).toEqual([{ status: 'unknown', text: 'note' }])
  })

  it('reads_the_call_arguments_totally', () => {
    expect(argsOf(null)).toBeNull()
    expect(argsOf([])).toBeNull()
    expect(argsOf({ title: 7, kind: [], locations: [null, { path: 3 }, { path: 'a', line: 'x' }], input: 5 })).toEqual({
      title: '',
      kind: '',
      locations: [{ path: 'a' }],
      input: {},
    })
  })
})
