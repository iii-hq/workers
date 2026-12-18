/**
 * The engine's mcp-server, attached to a Claude session by the worker itself
 * (`src/iii-mcp.ts`). No Claude Code plugin is installed, fetched or needed:
 * a headless turn gets an `mcpServers` entry, a terminal session gets
 * `--mcp-config` and `--settings`, and both get the default profile appended.
 */

import { describe, expect, it } from 'vitest';
import {
  ACTIVITY_TARGET,
  DEFAULT_MCP_URL,
  headlessTools,
  MCP_SERVER,
  mcpEnv,
  mcpServers,
  normalizeMcpUrl,
  READ_ONLY_TOOLS,
  readDefaultProfile,
  resolveWorkerMcp,
  TOOL_PREFIX,
  terminalArgs,
} from '../src/iii-mcp.js';

describe('the MCP server the worker attaches', () => {
  it('is mcp-server over HTTP, named iii, so its tools are mcp__iii__*', () => {
    expect(MCP_SERVER).toBe('iii');
    expect(TOOL_PREFIX).toBe('mcp__iii__');
    expect(mcpServers('http://127.0.0.1:3211/mcp')).toEqual({
      iii: { type: 'http', url: 'http://127.0.0.1:3211/mcp' },
    });
  });

  it('normalizes a port, host:port or bare URL to an /mcp address', () => {
    expect(normalizeMcpUrl('3211')).toBe('http://127.0.0.1:3211/mcp');
    expect(normalizeMcpUrl(':3211')).toBe('http://127.0.0.1:3211/mcp');
    expect(normalizeMcpUrl('http://127.0.0.1:3211')).toBe('http://127.0.0.1:3211/mcp');
    expect(normalizeMcpUrl('http://h:1/team/mcp')).toBe('http://h:1/team/mcp');
    expect(() => normalizeMcpUrl('ws://127.0.0.1:49134')).toThrow(/WebSocket/);
    expect(DEFAULT_MCP_URL).toBe('http://127.0.0.1:3111/mcp');
  });
});

describe('headlessTools', () => {
  it('allows the read-only tools plus calling and observing', () => {
    const tools = headlessTools(false);
    for (const t of [...READ_ONLY_TOOLS, 'iii_call', 'iii_observe'])
      expect(tools).toContain(`mcp__iii__${t}`);
    expect(tools).not.toContain('mcp__iii__iii_secret_store');
  });

  it('with the approval gate on, leaves calling and observing to the gate', () => {
    const tools = headlessTools(true);
    expect(tools).not.toContain('mcp__iii__iii_call');
    expect(tools).not.toContain('mcp__iii__iii_observe');
    expect(tools).toContain('mcp__iii__iii_status');
  });
});

describe('terminalArgs', () => {
  const flag = (args: string[], name: string) => {
    const i = args.indexOf(name);
    return i < 0 ? undefined : JSON.parse(args[i + 1] as string);
  };

  it('attaches mcp-server with --mcp-config and pre-approves its read-only tools', () => {
    const args = terminalArgs('http://127.0.0.1:4111/mcp');
    expect(flag(args, '--mcp-config')).toEqual({
      mcpServers: { iii: { type: 'http', url: 'http://127.0.0.1:4111/mcp' } },
    });
    const settings = flag(args, '--settings');
    expect(settings.permissions.allow).toEqual(READ_ONLY_TOOLS.map((t) => `mcp__iii__${t}`));
    expect(settings.permissions.allow).not.toContain('mcp__iii__iii_call');
  });

  it('without mcp-server, attaches no MCP server but keeps the activity hooks', () => {
    const args = terminalArgs(null);
    expect(args).not.toContain('--mcp-config');
    const settings = flag(args, '--settings');
    expect(settings.permissions).toBeUndefined();
    expect(Object.keys(settings.hooks)).toEqual(
      expect.arrayContaining(['SessionStart', 'UserPromptSubmit', 'PreToolUse', 'PostToolUse']),
    );
  });

  it('reports every lifecycle event to claude::terminal::activity through the iii CLI', () => {
    const settings = flag(terminalArgs(null), '--settings');
    for (const event of [
      'SessionStart',
      'SessionEnd',
      'UserPromptSubmit',
      'Stop',
      'PreToolUse',
      'PostToolUse',
    ]) {
      const [entry] = settings.hooks[event];
      const command = entry.hooks[0].command as string;
      expect(command).toContain(`call ${ACTIVITY_TARGET} --json "$(cat)"`);
      // biome-ignore lint/suspicious/noTemplateCurlyInString: the hook's shell expands it
      expect(command).toContain('${III_CLI:-iii}');
      // Best effort: a report never fails or prints into the session.
      expect(command.endsWith('>/dev/null 2>&1 || true')).toBe(true);
      if (event.endsWith('ToolUse')) expect(entry.matcher).toBe('*');
    }
  });

  it('ends with a flag value, so the variadic --mcp-config never takes a later argument', () => {
    const args = terminalArgs('http://127.0.0.1:3111/mcp');
    expect(args.indexOf('--mcp-config')).toBeLessThan(args.indexOf('--settings'));
    expect(args.at(-2)).toBe('--settings');
  });

  it('never names a plugin, a marketplace or agent-plugins-claude', () => {
    const text = terminalArgs('http://127.0.0.1:3111/mcp').join(' ');
    expect(text).not.toMatch(/plugin|marketplace|agent-plugins-claude/);
  });
});

describe('mcpEnv', () => {
  it('sets III_MCP_URL and III_CLI, and no plugin variable', () => {
    expect(mcpEnv('http://127.0.0.1:4111/mcp', '/usr/local/bin/iii')).toEqual({
      III_MCP_URL: 'http://127.0.0.1:4111/mcp',
      III_CLI: '/usr/local/bin/iii',
    });
  });

  it('leaves III_CLI out when there is no iii CLI, so the hooks fall back to PATH', () => {
    expect(mcpEnv('http://127.0.0.1:3111/mcp', '')).not.toHaveProperty('III_CLI');
  });
});

describe('readDefaultProfile', () => {
  const iiiWith = (answer: () => unknown) => ({ call: async () => answer() }) as never;

  it("is the engine guide, the default profile's prompt, and its skills to read", async () => {
    const r = await readDefaultProfile(
      iiiWith(() => ({
        id: 'default',
        system_prompt: 'You are an iii agent.',
        skills: ['iii'],
      })),
    );
    expect(r.text).toContain('You are outside the iii harness');
    expect(r.text).toContain('You are an iii agent.');
    expect(r.text).toContain('`iii`, `iii-directory/for-mcp-agents`');
    expect(r.detail).toBe('');
  });

  it('is empty, saying why, when iii-directory does not answer', async () => {
    const r = await readDefaultProfile(
      iiiWith(() => {
        throw new Error('function_not_found');
      }),
    );
    expect(r.text).toBe('');
    expect(r.detail).toContain('function_not_found');
  });

  it('is empty when the profile has no prompt', async () => {
    const r = await readDefaultProfile(iiiWith(() => ({ id: 'default' })));
    expect(r.text).toBe('');
    expect(r.detail).toContain('no prompt');
  });
});

describe('resolveWorkerMcp', () => {
  type Calls = Record<string, (payload: Record<string, unknown>) => unknown>;
  const fakeIii = (calls: Calls) =>
    ({
      call: async ({
        function_id,
        payload,
      }: {
        function_id: string;
        payload: Record<string, unknown>;
      }) => {
        const fn = calls[function_id];
        if (!fn) throw new Error(`function_not_found: ${function_id}`);
        return fn(payload);
      },
    }) as never;
  const running = {
    'http::status': () => ({ host: '127.0.0.1', port: 3211, url: 'http://127.0.0.1:3211' }),
    'engine::functions::list': (p: Record<string, unknown>) =>
      p.prefix === 'mcp-server::'
        ? { functions: [{ function_id: 'mcp-server::handler' }] }
        : { functions: [] },
  };

  it("uses the http worker's address plus /mcp when mcp-server is on the engine", async () => {
    expect(await resolveWorkerMcp(fakeIii(running), {})).toEqual({
      url: 'http://127.0.0.1:3211/mcp',
      detail: '',
      available: true,
    });
  });

  it('asks http::status every time: a new port shows on the next call', async () => {
    let port = 3211;
    const iii = fakeIii({
      ...running,
      'http::status': () => ({ url: `http://127.0.0.1:${port}` }),
    });
    expect((await resolveWorkerMcp(iii, {})).url).toBe('http://127.0.0.1:3211/mcp');
    port = 4311;
    expect((await resolveWorkerMcp(iii, {})).url).toBe('http://127.0.0.1:4311/mcp');
  });

  it('lets III_MCP_URL override the address (a custom api_path)', async () => {
    const r = await resolveWorkerMcp(fakeIii(running), {
      III_MCP_URL: 'http://127.0.0.1:3211/team/mcp',
    });
    expect(r.url).toBe('http://127.0.0.1:3211/team/mcp');
  });

  it('still reads the older III_PLUGIN_MCP_URL override', async () => {
    const r = await resolveWorkerMcp(fakeIii(running), {
      III_PLUGIN_MCP_URL: 'http://127.0.0.1:3211/old/mcp',
    });
    expect(r.url).toBe('http://127.0.0.1:3211/old/mcp');
  });

  it('says clearly when mcp-server is not running, and how to add it', async () => {
    const r = await resolveWorkerMcp(
      fakeIii({ ...running, 'engine::functions::list': () => ({ functions: [] }) }),
      {},
    );
    expect(r.url).toBe('http://127.0.0.1:3211/mcp');
    expect(r.available).toBe(false);
    expect(r.detail).toContain('mcp-server is not running on this engine');
    expect(r.detail).toContain('rbac-proxy');
  });

  it('falls back to the default address when the http worker does not answer', async () => {
    const r = await resolveWorkerMcp(
      fakeIii({ 'engine::functions::list': running['engine::functions::list'] }),
      {},
    );
    expect(r.url).toBe('http://127.0.0.1:3111/mcp');
    expect(r.detail).toContain('http::status');
  });
});
