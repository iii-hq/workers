/**
 * The Agent SDK's `spawnClaudeCodeProcess` hook over the `ide` worker: the
 * turn's Claude Code process runs on the host as a streamed `shell::exec_bg`
 * job, and this side holds the two ends of its stdin and stdout.
 */

import { randomUUID } from 'node:crypto';
import { EventEmitter } from 'node:events';
import { PassThrough, type Writable } from 'node:stream';
import type { SpawnedProcess, SpawnOptions } from '@anthropic-ai/claude-agent-sdk';
import type { IIIClient, StreamFrame } from 'iii-sdk';

/** How a bridged job is told apart in `shell::list`, which shows no argv. */
export const HOST_BRIDGE_JOB_PREFIX = 'claude-bridge-';

const SPAWN_TIMEOUT_MS = 30_000;
const KILL_TIMEOUT_MS = 10_000;
const STATUS_TIMEOUT_MS = 5_000;

/**
 * `ide` kills a streamed job that no `shell::status` refreshed for this long,
 * so a host `claude` never outlives this worker by more than it.
 */
const KEEP_ALIVE_S = 30;
/** How often a live job is refreshed: three chances inside `KEEP_ALIVE_S`. */
const KEEP_ALIVE_EVERY_MS = 10_000;

/** The turn's error when `ide` answers a streamed spawn without its pipes. */
export const IDE_TOO_OLD = 'ide must be updated to support stream';

/** The turn's error when the job's stdout stops before `ide`'s exit message. */
export const HOST_STREAM_ENDED =
  'the host claude stream ended without an exit code: ide stopped or lost its connection';

/**
 * The exact names `ide` refuses in a per-call env (its `DANGEROUS_ENV_KEYS`);
 * the `LD_*` and `DYLD_*` families are matched by prefix. One such key fails
 * the whole `shell::exec_bg` call.
 */
const REFUSED_ENV_KEYS = new Set([
  'PATH',
  'IFS',
  'HOME',
  'GCONV_PATH',
  'GETCONF_DIR',
  'HOSTALIASES',
  'NIS_PATH',
  'MALLOC_TRACE',
  'RES_OPTIONS',
  'LOCALDOMAIN',
  'BASH_ENV',
  'ENV',
  'PYTHONSTARTUP',
  'PERL5OPT',
  'RUBYOPT',
  'NODE_OPTIONS',
]);

/**
 * `ide` would pass these on, but this worker's identity is not the host
 * child's. `III_URL` is this worker's address of the engine: left out, the
 * host child inherits `ide`'s own, which is the host's address of it.
 */
const IDENTITY_ENV_KEYS = new Set(['III_WORKER_NAME', 'III_NAMESPACE', 'III_URL']);

/**
 * Credentials of this worker's container. A bridged turn runs on the host's
 * own login: a key or token set here would take precedence over it.
 */
const CREDENTIAL_ENV_KEYS = new Set([
  'ANTHROPIC_API_KEY',
  'ANTHROPIC_AUTH_TOKEN',
  'CLAUDE_CODE_OAUTH_TOKEN',
  'CLAUDE_CODE_OAUTH_REFRESH_TOKEN',
  'CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR',
  'CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR',
]);

/** The only shape of name `ide` accepts. */
const ENV_NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** The part of the SDK's env that `ide` accepts and the host child may see. */
export function hostEnv(env: SpawnOptions['env']): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(env)) {
    if (value === undefined) continue;
    if (!ENV_NAME.test(key)) continue;
    if (key.startsWith('LD_') || key.startsWith('DYLD_')) continue;
    if (REFUSED_ENV_KEYS.has(key) || IDENTITY_ENV_KEYS.has(key)) continue;
    if (CREDENTIAL_ENV_KEYS.has(key)) continue;
    out[key] = value;
  }
  return out;
}

type WriteEnd = { toWritable(): Writable };
type ReadEnd = { frames(): AsyncIterable<StreamFrame> };

const isWriteEnd = (value: unknown): value is WriteEnd =>
  typeof (value as WriteEnd | undefined)?.toWritable === 'function';
const isReadEnd = (value: unknown): value is ReadEnd =>
  typeof (value as ReadEnd | undefined)?.frames === 'function';

/** The exit message `ide` sends last, or null for any other text frame. */
function exitCodeOf(text: string): { code: number | null } | null {
  let message: unknown;
  try {
    message = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof message !== 'object' || message === null || !('exit_code' in message)) return null;
  const code = message.exit_code;
  return code === null || typeof code === 'number' ? { code } : null;
}

/** Resolves when `stream` takes more, or is gone. */
function drained(stream: PassThrough): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      stream.off('drain', done);
      stream.off('close', done);
      resolve();
    };
    stream.once('drain', done);
    stream.once('close', done);
  });
}

class HostProcess extends EventEmitter implements SpawnedProcess {
  readonly stdin = new PassThrough();
  readonly stdout = new PassThrough();
  killed = false;
  exitCode: number | null = null;
  signalCode: NodeJS.Signals | null = null;
  private readonly iii: IIIClient;
  private readonly jobId: string;
  private readonly executable: string;
  /** `shell::exec_bg` answered with a job: only then is there one to kill. */
  private started = false;
  private ended = false;
  private killSent = false;
  private keepAlive: NodeJS.Timeout | undefined;

  constructor(iii: IIIClient, jobId: string, executable: string) {
    super();
    this.iii = iii;
    this.jobId = jobId;
    this.executable = executable;
    // An `error` nobody listens for would throw out of the background task.
    this.on('error', () => {});
  }

  start(options: SpawnOptions): void {
    const signal = options.signal;
    if (signal?.aborted) this.kill('SIGKILL');
    else signal?.addEventListener('abort', () => this.kill('SIGKILL'), { once: true });
    this.run(options).catch((error) => this.fail(error));
  }

  /** `ide` kills the job's whole process group, whatever the signal asked for. */
  kill(_signal: NodeJS.Signals): boolean {
    if (this.ended) return false;
    this.killed = true;
    if (this.started) this.sendKill();
    return true;
  }

  private async run(options: SpawnOptions): Promise<void> {
    const job = await this.iii.call<unknown, { stdin?: unknown; stdout?: unknown }>({
      function_id: 'shell::exec_bg',
      payload: {
        // `options.command` is a path in this worker's own filesystem.
        command: this.executable,
        args: options.args,
        ...(options.cwd ? { cwd: options.cwd } : {}),
        env: hostEnv(options.env),
        stream: true,
        keep_alive_s: KEEP_ALIVE_S,
        job_id: this.jobId,
      },
      timeoutMs: SPAWN_TIMEOUT_MS,
    });
    const remoteStdin = job?.stdin;
    const remoteStdout = job?.stdout;
    if (!isWriteEnd(remoteStdin) || !isReadEnd(remoteStdout)) {
      // An `ide` from before stream mode started the job anyway, with no way
      // in or out of it: end it before saying so. Its answer changes nothing.
      await this.iii
        .call({
          function_id: 'shell::kill',
          payload: { job_id: this.jobId },
          timeoutMs: KILL_TIMEOUT_MS,
        })
        .catch(() => {});
      throw new Error(IDE_TOO_OLD);
    }
    this.started = true;
    if (this.killed) this.sendKill();
    this.keepAlive = setInterval(() => this.refresh(), KEEP_ALIVE_EVERY_MS);
    this.keepAlive.unref?.();

    const sink = remoteStdin.toWritable();
    // A child that exited first fails this end; its exit message says so.
    sink.on('error', () => {});
    this.stdin.pipe(sink);

    // One reader for bytes and for the exit message: a stream has one.
    try {
      for await (const frame of remoteStdout.frames()) {
        if (frame.type === 'binary') {
          if (!this.stdout.write(frame.value)) await drained(this.stdout);
          continue;
        }
        const exit = exitCodeOf(frame.value);
        if (!exit) continue;
        this.finish(exit.code);
        return;
      }
    } catch {
      // A read that broke is a stream that ended: neither says how the child did.
    }
    throw new Error(HOST_STREAM_ENDED);
  }

  /** Tells `ide` this job's reader is still here. A missed answer changes nothing. */
  private refresh(): void {
    this.iii
      .call({
        function_id: 'shell::status',
        payload: { job_id: this.jobId },
        timeoutMs: STATUS_TIMEOUT_MS,
      })
      .catch(() => {});
  }

  private sendKill(): void {
    if (this.killSent) return;
    this.killSent = true;
    this.iii
      .call({
        function_id: 'shell::kill',
        payload: { job_id: this.jobId },
        timeoutMs: KILL_TIMEOUT_MS,
      })
      .catch(() => {
        // Not delivered, or the child is already gone (`S211`, a timeout): the
        // turn keeps its own outcome, and the next kill() tries again.
        this.killSent = false;
      });
  }

  private end(): void {
    this.ended = true;
    clearInterval(this.keepAlive);
  }

  private finish(code: number | null): void {
    this.end();
    this.stdout.end();
    this.exitCode = code;
    // No exit code means the job was killed.
    if (code === null) this.signalCode = 'SIGKILL';
    this.emit('exit', code, this.signalCode);
  }

  private fail(error: unknown): void {
    this.end();
    this.stdout.end();
    this.emit('error', error instanceof Error ? error : new Error(String(error)));
  }
}

/**
 * A `spawnClaudeCodeProcess` that starts `executable` (the host's `claude`)
 * on the host through `ide`. It returns at once; the job starts in the
 * background, and a failure to start it arrives as the process's `error` event.
 */
export function hostSpawner(
  iii: IIIClient,
  executable = 'claude',
): (options: SpawnOptions) => SpawnedProcess {
  return (options) => {
    // A new id per spawn: `ide` refuses one a retained job still holds.
    const process = new HostProcess(
      iii,
      `${HOST_BRIDGE_JOB_PREFIX}${randomUUID()}`,
      executable || 'claude',
    );
    process.start(options);
    return process;
  };
}
