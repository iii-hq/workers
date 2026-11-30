/**
 * The published `iii` plugin, installed with Claude Code's own commands in
 * the folder a session runs in (`src/iii-plugin/install.ts`). No copy of the
 * plugin is written anywhere: the worker only asks Claude Code whether
 * `iii@iii` already covers the folder, and installs it (scope local) when not.
 */

import { afterEach, describe, expect, it, vi } from 'vitest';
import { loadConfig } from '../src/config.js';
import { headlessPlugin } from '../src/iii-plugin/headless.js';
import { localRun } from '../src/iii-plugin/local-run.js';
import type { HostPrepared } from '../src/terminal/workspace.js';
import {
  ensurePlugin,
  MARKETPLACE_NAME,
  MARKETPLACE_SOURCE,
  PLUGIN_ID,
  pluginCoverage,
  mcpEnv,
  pluginSourceLine,
  readDefaultMcp,
  resolveWorkerMcp,
} from '../src/iii-plugin/install.js';
import { CLAUDE, fakeClaude } from './_helpers/fake-claude.js';

describe('the plugin the worker installs', () => {
  it('is iii@iii from the iii marketplace, iii-hq/agent-plugins-claude', () => {
    expect(PLUGIN_ID).toBe('iii@iii');
    expect(MARKETPLACE_NAME).toBe('iii');
    expect(MARKETPLACE_SOURCE).toBe('iii-hq/agent-plugins-claude');
  });

  it('names the plugin source of the shared modules in one line at worker start', () => {
    expect(
      pluginSourceLine({ repo: 'https://github.com/iii-hq/agent-plugins-claude', commit: 'abc' }),
    ).toBe(
      'claude-code: iii plugin modules from https://github.com/iii-hq/agent-plugins-claude at abc',
    );
  });
});

describe('pluginCoverage', () => {
  const entry = (over: Record<string, unknown>) => ({
    id: 'iii@iii',
    scope: 'local',
    enabled: true,
    projectPath: '/p/a',
    ...over,
  });

  it('counts a local or project install for this folder, enabled', () => {
    expect(pluginCoverage([entry({})], '/p/a')).toBe('enabled');
    expect(pluginCoverage([entry({ scope: 'project' })], '/p/a')).toBe('enabled');
  });

  it('counts a user install for every folder', () => {
    expect(pluginCoverage([entry({ scope: 'user', projectPath: undefined })], '/p/z')).toBe(
      'enabled',
    );
  });

  it("does not count another folder's install", () => {
    expect(pluginCoverage([entry({ projectPath: '/p/b' })], '/p/a')).toBe('absent');
  });

  it('does not count another plugin, or a disabled one', () => {
    expect(pluginCoverage([entry({ id: 'iii@other' })], '/p/a')).toBe('absent');
    expect(pluginCoverage([entry({ enabled: false })], '/p/a')).toBe('disabled');
    expect(pluginCoverage([entry({ scope: 'user', enabled: false })], '/p/a')).toBe('absent');
  });

  it('reads anything that is not a list as nothing installed', () => {
    expect(pluginCoverage({ plugins: [] }, '/p/a')).toBe('absent');
    expect(pluginCoverage(null, '/p/a')).toBe('absent');
  });
});

describe('ensurePlugin', () => {
  it('installs iii@iii with scope local in the folder, and nothing else', async () => {
    const claude = fakeClaude();
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status).toMatchObject({ state: 'installed', folder: '/p/a' });
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace update iii',
      'plugin list --json',
      `plugin install iii@iii --scope local --json`,
    ]);
    // Every command runs IN the folder: local scope is that folder's.
    for (const run of claude.runs) expect(run.cwd).toBe('/p/a');
    expect(claude.installs).toEqual([
      { id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/p/a', version: '0.4.0' },
    ]);
  });

  it('does not reinstall where iii@iii is installed and enabled: it updates it in place', async () => {
    const claude = fakeClaude({
      installs: [{ id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/p/a' }],
    });
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('present');
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace update iii',
      'plugin list --json',
      'plugin update iii@iii --scope local --json',
    ]);
    expect(claude.installs).toHaveLength(1);
  });

  it('updates a user-scope install at user scope, without installing locally', async () => {
    const claude = fakeClaude({ installs: [{ id: 'iii@iii', scope: 'user', enabled: true }] });
    expect((await ensurePlugin(claude.run, CLAUDE, '/p/a')).state).toBe('present');
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace update iii',
      'plugin list --json',
      'plugin update iii@iii --scope user --json',
    ]);
    expect(claude.installs).toHaveLength(1);
    expect(claude.installs[0].version).toBe('0.4.0');
  });

  it('brings a stale install up to the published release: the local marketplace copy is refreshed first', async () => {
    // The published plugin is 0.4.0, the local marketplace copy still offers
    // 0.3.0 and the folder has 0.3.0: without the refresh, update finds
    // nothing new.
    const claude = fakeClaude({
      catalog: '0.3.0',
      latest: '0.4.0',
      installs: [
        { id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/p/a', version: '0.3.0' },
      ],
    });
    await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(claude.installs[0].version).toBe('0.4.0');
  });

  it('installs the published release, not a stale marketplace copy', async () => {
    const claude = fakeClaude({ catalog: '0.3.0', latest: '0.4.0' });
    expect((await ensurePlugin(claude.run, CLAUDE, '/p/a')).state).toBe('installed');
    expect(claude.installs[0].version).toBe('0.4.0');
  });

  it('still checks and installs when the marketplace refresh fails, saying so', async () => {
    const claude = fakeClaude({ catalog: '0.3.0', latest: '0.4.0' });
    claude.fail.add('plugin marketplace update');
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('installed');
    expect(status.detail).toContain('could not be refreshed');
    expect(claude.installs[0].version).toBe('0.3.0');
  });

  it('keeps an installed plugin when its update fails, saying so', async () => {
    const claude = fakeClaude({
      installs: [{ id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/p/a' }],
    });
    claude.fail.add('plugin update');
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('present');
    expect(status.detail).toContain('claude plugin update');
  });

  it('installs in a folder even when another folder has it', async () => {
    const claude = fakeClaude({
      installs: [{ id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/p/b' }],
    });
    expect((await ensurePlugin(claude.run, CLAUDE, '/p/a')).state).toBe('installed');
    expect(claude.installs.map((i) => i.projectPath)).toEqual(['/p/b', '/p/a']);
  });

  it('adds the marketplace first, only when it is missing', async () => {
    const claude = fakeClaude({ marketplaces: [] });
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('installed');
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace add iii-hq/agent-plugins-claude --json',
      'plugin list --json',
      `plugin install iii@iii --scope local --json`,
    ]);
  });

  it('enables a local install that was disabled in this folder, instead of reinstalling', async () => {
    const claude = fakeClaude({
      installs: [{ id: 'iii@iii', scope: 'local', enabled: false, projectPath: '/p/a' }],
    });
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('enabled');
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace update iii',
      'plugin list --json',
      'plugin update iii@iii --scope local --json',
      'plugin enable iii@iii --scope local --json',
    ]);
    expect(claude.installs[0].enabled).toBe(true);
    expect(claude.installs[0].version).toBe('0.4.0');
  });

  it('installs nothing when the list cannot be read, and says why', async () => {
    const claude = fakeClaude();
    claude.fail.add('plugin list');
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('failed');
    expect(status.detail).toContain('claude plugin list');
    expect(status.detail).toContain('plugin list failed');
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace update iii',
      'plugin list --json',
    ]);
  });

  it('installs nothing when the list is not JSON (an older claude)', async () => {
    const claude = fakeClaude();
    claude.garbledList = true;
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('failed');
    expect(status.detail).toContain('not JSON');
    expect(claude.installs).toEqual([]);
  });

  it('reports a failed install with what Claude Code said', async () => {
    const claude = fakeClaude();
    claude.fail.add('plugin install');
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('failed');
    expect(status.detail).toContain('plugin install failed');
    expect(status.detail).toContain('/p/a');
  });

  it('reports a failed marketplace add and does not try to install', async () => {
    const claude = fakeClaude({ marketplaces: [] });
    claude.fail.add('plugin marketplace add');
    const status = await ensurePlugin(claude.run, CLAUDE, '/p/a');
    expect(status.state).toBe('failed');
    expect(status.detail).toContain('marketplace');
    expect(claude.claudeCalls().some((c) => c.startsWith('plugin install'))).toBe(false);
  });

  it('never throws when the runner itself throws', async () => {
    const status = await ensurePlugin(
      async () => {
        throw new Error('S216 host exec error');
      },
      CLAUDE,
      '/p/a',
    );
    expect(status.state).toBe('failed');
    expect(status.detail).toContain('S216');
  });

  it('runs one check at a time per folder: two sessions starting together install once', async () => {
    const claude = fakeClaude();
    const slow = async (program: string, args: string[], cwd: string) => {
      await new Promise((r) => setTimeout(r, 5));
      return claude.run(program, args, cwd);
    };
    const [a, b] = await Promise.all([
      ensurePlugin(slow, CLAUDE, '/p/a'),
      ensurePlugin(slow, CLAUDE, '/p/a'),
    ]);
    expect([a.state, b.state].sort()).toEqual(['installed', 'present']);
    expect(claude.installs).toHaveLength(1);
  });
});

describe('mcpEnv: where one Claude process finds mcp-server', () => {
  // The plugin's `.mcp.json` reads III_MCP_URL from the process environment;
  // nothing is stored, so each process carries its own engine's address.
  it('sets III_MCP_URL (and the released CLI hooks name) and III_CLI', () => {
    expect(mcpEnv('http://127.0.0.1:4111/mcp', '/usr/local/bin/iii')).toEqual({
      III_MCP_URL: 'http://127.0.0.1:4111/mcp',
      III_PLUGIN_MCP_URL: 'http://127.0.0.1:4111/mcp',
      III_CLI: '/usr/local/bin/iii',
    });
  });

  it('leaves III_CLI out when there is no iii CLI, so the hooks fall back to PATH', () => {
    expect(mcpEnv('http://127.0.0.1:3111/mcp', '')).not.toHaveProperty('III_CLI');
  });

  it('never configures the plugin: the install carries no --config', async () => {
    const claude = fakeClaude();
    await ensurePlugin(claude.run, CLAUDE, '/p/a');
    await ensurePlugin(claude.run, CLAUDE, '/p/b');
    for (const call of claude.claudeCalls()) expect(call).not.toContain('--config');
    expect(claude.claudeCalls().some((c) => c.startsWith('plugin configure'))).toBe(false);
  });
});

describe('readDefaultMcp', () => {
  const iiiWith = (answer: () => unknown) => ({ call: async () => answer() }) as never;

  it("is default-mcp's prompt, with its skills to read", async () => {
    const r = await readDefaultMcp(
      iiiWith(() => ({
        id: 'default-mcp',
        system_prompt: 'You are an iii agent.',
        skills: ['iii'],
      })),
    );
    expect(r.text).toContain('You are an iii agent.');
    expect(r.text).toContain('`iii`');
    expect(r.detail).toBe('');
  });

  it('is empty, saying why, when iii-directory does not answer', async () => {
    const r = await readDefaultMcp(
      iiiWith(() => {
        throw new Error('function_not_found');
      }),
    );
    expect(r.text).toBe('');
    expect(r.detail).toContain('function_not_found');
  });

  it('is empty when the profile has no prompt', async () => {
    const r = await readDefaultMcp(iiiWith(() => ({ id: 'default-mcp' })));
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

  it('lets III_PLUGIN_MCP_URL override the address (a custom api_path)', async () => {
    const r = await resolveWorkerMcp(fakeIii(running), {
      III_PLUGIN_MCP_URL: 'http://127.0.0.1:3211/team/mcp',
    });
    expect(r.url).toBe('http://127.0.0.1:3211/team/mcp');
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

describe('headlessPlugin with host_bridge on', () => {
  /** Where `ide` runs a command that names no folder. */
  const IDE_DEFAULT = '/ide/default';
  const HOST_CLAUDE = '/Users/op/.local/bin/claude';
  const host: HostPrepared = {
    home: '/ide/default/claude-code',
    executable: HOST_CLAUDE,
    env: {
      III_URL: 'ws://100.96.0.1:49334',
      COLORFGBG: '15;0',
      USER: 'host-op',
      LOGNAME: 'host-op',
    },
    bridge: '/Users/op/.local/bin/iii',
    detail: '',
  };

  /** The bus with `ide` on it: `shell::exec` runs on a fake host Claude CLI. */
  function hostBus() {
    const claude = fakeClaude();
    const execs: Array<Record<string, unknown>> = [];
    const iii = {
      call: async ({
        function_id,
        payload,
      }: {
        function_id: string;
        payload: Record<string, unknown>;
      }) => {
        if (function_id === 'shell::exec') {
          execs.push(payload);
          return claude.run(
            String(payload.command),
            (payload.args as string[]) ?? [],
            typeof payload.cwd === 'string' ? payload.cwd : IDE_DEFAULT,
          );
        }
        if (function_id === 'http::status') return { url: 'http://127.0.0.1:3111' };
        if (function_id === 'engine::functions::list') return { functions: [] };
        throw new Error(`function_not_found: ${function_id}`);
      },
    } as never;
    return { iii, claude, execs };
  }

  async function bridgedConfig() {
    return { ...(await loadConfig('/nonexistent/config.yaml')), host_bridge: true };
  }

  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it('bridged env has no VM keys: only the prepared host and the MCP address', async () => {
    vi.stubEnv('VM_ONLY_KEY', 'vm');
    vi.stubEnv('III_URL', 'ws://100.96.0.1:49334');
    vi.stubEnv('III_CLI', '/vm/bin/iii');
    vi.stubEnv('ANTHROPIC_API_KEY', 'sk-ant-container');
    const bus = hostBus();
    const plugin = await headlessPlugin(bus.iii, await bridgedConfig(), '/repo', true, host);
    expect(plugin.env).toEqual({
      COLORFGBG: '15;0',
      USER: 'host-op',
      LOGNAME: 'host-op',
      III_MCP_URL: 'http://127.0.0.1:3111/mcp',
      III_PLUGIN_MCP_URL: 'http://127.0.0.1:3111/mcp',
      III_CLI: '/Users/op/.local/bin/iii',
    });
    // No key of this worker's own environment, whatever its value.
    const vmKeys = Object.keys(process.env).filter((key) => !(key in host.env));
    expect(vmKeys).toEqual(expect.arrayContaining(['VM_ONLY_KEY', 'ANTHROPIC_API_KEY', 'PATH']));
    for (const key of vmKeys) {
      if (key === 'III_CLI') continue;
      expect(plugin.env).not.toHaveProperty(key);
    }
    expect(plugin.env).not.toHaveProperty('III_URL');
    expect(plugin.env.III_CLI).not.toBe(process.env.III_CLI);
  });

  it('bridged plugin on host: pwd -P and the plugin check run through ide with the host claude', async () => {
    const bus = hostBus();
    const plugin = await headlessPlugin(bus.iii, await bridgedConfig(), '/repo', true, host);
    expect(vi.mocked(localRun)).not.toHaveBeenCalled();
    expect(bus.execs[0]).toMatchObject({ command: 'pwd', args: ['-P'], cwd: '/repo' });
    const programs = new Set(bus.claude.runs.map((r) => r.program));
    expect(programs).toEqual(new Set(['pwd', HOST_CLAUDE]));
    expect(bus.claude.claudeCalls()).toContain('plugin install iii@iii --scope local --json');
    expect(bus.claude.installs[0]).toMatchObject({ scope: 'local', projectPath: '/repo' });
    expect(plugin.status).toMatchObject({ folder: '/repo' });
  });

  it("bridged plugin empty cwd: ide's default directory, never the worker's own folder", async () => {
    const bus = hostBus();
    await headlessPlugin(bus.iii, await bridgedConfig(), '', true, host);
    expect(vi.mocked(localRun)).not.toHaveBeenCalled();
    expect(bus.execs.length).toBeGreaterThan(1);
    // `pwd -P` names no folder, so `ide` runs it in its own default one; the
    // plugin commands then run in the folder that answered.
    expect(bus.execs[0]).toMatchObject({ command: 'pwd', args: ['-P'] });
    expect(bus.execs[0]).not.toHaveProperty('cwd');
    for (const exec of bus.execs.slice(1)) expect(exec.cwd).toBe(IDE_DEFAULT);
    expect(bus.claude.runs.every((r) => r.cwd === IDE_DEFAULT)).toBe(true);
    expect(bus.claude.installs[0]).toMatchObject({ projectPath: IDE_DEFAULT });
  });

  it("host bridge off: the worker's own runner and environment, as before", async () => {
    vi.stubEnv('VM_ONLY_KEY', 'vm');
    const bus = hostBus();
    const cfg = { ...(await bridgedConfig()), host_bridge: false };
    const plugin = await headlessPlugin(bus.iii, cfg, '/repo', true, host);
    expect(bus.execs).toHaveLength(0);
    expect(vi.mocked(localRun)).toHaveBeenCalled();
    expect(plugin.env.VM_ONLY_KEY).toBe('vm');
  });
});
