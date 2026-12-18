/**
 * The terminal host's programs, as far as the worker runs them through
 * `shell::exec` with argv: `pwd -P` for the real folder. Any `claude` call is
 * recorded (`claudeCalls`) so a test can check the worker runs none: it
 * attaches mcp-server itself and installs no plugin.
 */

export type ClaudeRun = { program: string; args: string[]; cwd: string };

export type FakeClaude = {
  runs: ClaudeRun[];
  /** Symlinked folders: what `pwd -P` answers for them. */
  realpaths: Record<string, string>;
  /** Folders that do not exist on the host. */
  missing: Set<string>;
  run: (
    program: string,
    args: string[],
    cwd: string,
  ) => Promise<{
    stdout: string;
    stderr: string;
    exit_code: number;
  }>;
  /** The argv of every claude call. */
  claudeCalls: () => string[];
};

export const CLAUDE = '/opt/claude/bin/claude';

/** The terminal host resolves a path; a headless turn may run plain `claude`. */
const isClaude = (program: string) => program === 'claude' || program.endsWith('/claude');

export function fakeClaude(): FakeClaude {
  const fake: FakeClaude = {
    runs: [],
    realpaths: {},
    missing: new Set(),
    claudeCalls: () => fake.runs.filter((r) => isClaude(r.program)).map((r) => r.args.join(' ')),
    run: async (program, args, cwd) => {
      fake.runs.push({ program, args: [...args], cwd });
      if (fake.missing.has(cwd)) {
        return { stdout: '', stderr: `cd: ${cwd}: No such file or directory`, exit_code: 2 };
      }
      if (program === 'pwd') {
        return { stdout: `${fake.realpaths[cwd] ?? cwd}\n`, stderr: '', exit_code: 0 };
      }
      return { stdout: '', stderr: `${program}: not found`, exit_code: 127 };
    },
  };
  return fake;
}
