import { describe, expect, it } from 'vitest';
import { CALLER_OPTIONS, extractPrompt, jsonSchema, RunPayloadSchema } from '../src/run.js';

describe('RunPayloadSchema', () => {
  it('accepts a bare prompt', () => {
    const p = RunPayloadSchema.parse({ prompt: 'hi' });
    expect(p.prompt).toBe('hi');
  });

  it('accepts the messages array shape', () => {
    const p = RunPayloadSchema.parse({
      session_id: 's1',
      messages: [{ role: 'user', content: [{ type: 'text', text: 'hello' }] }],
    });
    expect(p.messages).toHaveLength(1);
  });

  it('rejects an invalid permission mode', () => {
    expect(() => RunPayloadSchema.parse({ prompt: 'x', permission_mode: 'yolo' })).toThrow();
  });
});

describe('options a caller may set', () => {
  it.each([
    'additionalDirectories',
    'agent',
    'agents',
    'allowDangerouslySkipPermissions',
    'allowedTools',
    'canUseTool',
    'continue',
    'cwd',
    'debugFile',
    'disallowedTools',
    'env',
    'executable',
    'executableArgs',
    'extraArgs',
    'hooks',
    'managedSettings',
    'mcpServers',
    'pathToClaudeCodeExecutable',
    'permissionMode',
    'permissionPromptToolName',
    'plugins',
    'resume',
    'sandbox',
    'sessionId',
    'settingSources',
    'settings',
    'systemPrompt',
    'tools',
    'addedByALaterSdk',
  ])('refuses %s, by name', (name) => {
    const parsed = RunPayloadSchema.safeParse({ prompt: 'x', options: { [name]: 'x' } });
    expect(parsed.success).toBe(false);
    expect(parsed.error?.issues).toMatchObject([{ path: ['options'], keys: [name] }]);
    expect(parsed.error?.message).toContain(name);
  });

  it('takes every listed option as it is, and publishes the names', () => {
    const options = Object.fromEntries(CALLER_OPTIONS.map((name) => [name, { any: name }]));
    expect(RunPayloadSchema.parse({ prompt: 'x', options }).options).toStrictEqual(options);
    // An option left out stays out: `undefined` would undo what the worker sets.
    expect(RunPayloadSchema.parse({ prompt: 'x', options: {} }).options).toStrictEqual({});

    const published = jsonSchema(RunPayloadSchema) as {
      properties: { options: { properties: object; additionalProperties: unknown } };
    };
    expect(Object.keys(published.properties.options.properties)).toEqual([...CALLER_OPTIONS]);
    expect(published.properties.options.additionalProperties).toBe(false);
  });
});

describe('extractPrompt', () => {
  it('prefers the prompt field', () => {
    expect(extractPrompt(RunPayloadSchema.parse({ prompt: 'direct' }))).toBe('direct');
  });

  it('joins text blocks from the last user message', () => {
    const p = RunPayloadSchema.parse({
      messages: [
        { role: 'user', content: [{ type: 'text', text: 'first' }] },
        { role: 'assistant', content: [{ type: 'text', text: 'reply' }] },
        {
          role: 'user',
          content: [
            { type: 'text', text: 'line one' },
            { type: 'text', text: 'line two' },
          ],
        },
      ],
    });
    expect(extractPrompt(p)).toBe('line one\nline two');
  });

  it('accepts plain-string message content', () => {
    const p = RunPayloadSchema.parse({ messages: [{ role: 'user', content: 'plain' }] });
    expect(extractPrompt(p)).toBe('plain');
  });

  it('throws when no user message exists', () => {
    const p = RunPayloadSchema.parse({ messages: [{ role: 'assistant', content: 'x' }] });
    expect(() => extractPrompt(p)).toThrow();
  });
});
