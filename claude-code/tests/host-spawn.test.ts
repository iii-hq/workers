import { once } from 'node:events';
import { PassThrough, Writable } from 'node:stream';
import type { SpawnOptions } from '@anthropic-ai/claude-agent-sdk';
import type { IIIClient, StreamFrame } from 'iii-sdk';
import { describe, expect, it, vi } from 'vitest';
import { hostSpawner } from '../src/host-spawn.js';

type Request = { function_id: string; payload: Record<string, unknown> };

/** The read end of the job's stdout: frames pushed by the test; `null` ends it. */
function frameQueue() {
  const items: Array<StreamFrame | null> = [];
  let wake: (() => void) | undefined;
  return {
    push(frame: StreamFrame | null) {
      items.push(frame);
      wake?.();
    },
    async *frames(): AsyncGenerator<StreamFrame> {
      for (;;) {
        while (items.length === 0) {
          await new Promise<void>((resolve) => {
            wake = resolve;
          });
        }
        const next = items.shift();
        if (!next) return;
        yield next;
      }
    },
  };
}

/**
 * A stand-in for the bus with `ide` on it. `spawnAnswer` replaces what
 * `shell::exec_bg` answers; by default it is a streamed job.
 */
function fakeHost(spawnAnswer?: () => Promise<unknown>) {
  const calls: Request[] = [];
  const written: Buffer[] = [];
  const queue = frameQueue();
  const remoteStdin = new Writable({
    write(chunk: Buffer, _encoding, done) {
      written.push(chunk);
      done();
    },
  });
  const job = {
    argv: ['claude'],
    stdin: { toWritable: () => remoteStdin },
    stdout: { frames: () => queue.frames() },
  };
  const iii = {
    call: async (request: Request) => {
      calls.push(request);
      if (request.function_id === 'shell::exec_bg') {
        return spawnAnswer ? spawnAnswer() : { ...job, job_id: request.payload.job_id };
      }
      return { killed: true };
    },
  } as unknown as IIIClient;
  const of = (id: string) => calls.filter((call) => call.function_id === id);
  return { iii, calls, written, queue, job, remoteStdin, of };
}

function spawnOptions(over: Partial<SpawnOptions> = {}): SpawnOptions {
  return {
    command: '/opt/claude-code/node_modules/.bin/claude',
    args: ['--output-format', 'stream-json'],
    cwd: '/work/repo',
    env: { ANTHROPIC_MODEL: 'opus' },
    signal: new AbortController().signal,
    ...over,
  };
}

const binary = (text: string): StreamFrame => ({ type: 'binary', value: Buffer.from(text) });
const text = (value: string): StreamFrame => ({ type: 'text', value });

function nextError(process: ReturnType<ReturnType<typeof hostSpawner>>): Promise<Error> {
  return new Promise((resolve) => process.once('error', resolve));
}

describe('hostSpawner', () => {
  it('returns synchronously, before shell::exec_bg has answered', () => {
    let answered = false;
    const host = fakeHost(() => new Promise(() => {}).then(() => (answered = true)));
    const process = hostSpawner(host.iii)(spawnOptions());
    expect(answered).toBe(false);
    expect(host.of('shell::exec_bg')).toHaveLength(1);
    expect(process.stdin).toBeInstanceOf(PassThrough);
    expect(process.stdout).toBeInstanceOf(PassThrough);
    expect(process.killed).toBe(false);
    expect(process.exitCode).toBeNull();
    for (const method of ['kill', 'on', 'once', 'off'] as const) {
      expect(process[method]).toBeTypeOf('function');
    }
  });

  it('ignores options.command: the host resolves `claude` itself', () => {
    const host = fakeHost();
    hostSpawner(host.iii)(spawnOptions({ command: '/vm/only/path/cli.js' }));
    expect(host.of('shell::exec_bg')[0]?.payload).toMatchObject({
      command: 'claude',
      args: ['--output-format', 'stream-json'],
      cwd: '/work/repo',
      stream: true,
    });
  });

  it('names the job claude-bridge-<uuid>, a new one on each spawn', () => {
    const host = fakeHost();
    const spawn = hostSpawner(host.iii);
    spawn(spawnOptions());
    spawn(spawnOptions());
    const ids = host.of('shell::exec_bg').map((call) => call.payload.job_id as string);
    expect(ids).toHaveLength(2);
    for (const id of ids) {
      expect(id).toMatch(
        /^claude-bridge-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/,
      );
    }
    expect(ids[0]).not.toBe(ids[1]);
  });

  it('drops refused env keys and the worker identity before the spawn', () => {
    const host = fakeHost();
    hostSpawner(host.iii)(
      spawnOptions({
        env: {
          PATH: '/vm/bin',
          HOME: '/vm/home',
          IFS: ' ',
          BASH_ENV: '/vm/rc',
          NODE_OPTIONS: '--inspect',
          LD_PRELOAD: '/vm/lib.so',
          DYLD_INSERT_LIBRARIES: '/vm/lib.dylib',
          III_WORKER_NAME: 'claude-code',
          III_NAMESPACE: 'vm',
          'NOT-A-NAME': 'x',
          UNSET: undefined,
          III_MCP_URL: 'http://127.0.0.1:3111/mcp',
          ANTHROPIC_MODEL: 'opus',
        },
      }),
    );
    expect(host.of('shell::exec_bg')[0]?.payload.env).toEqual({
      III_MCP_URL: 'http://127.0.0.1:3111/mcp',
      ANTHROPIC_MODEL: 'opus',
    });
  });

  it('missing stream refs fail the spawn with an error event', async () => {
    const host = fakeHost(async () => ({ job_id: 'job-1', argv: ['claude'] }));
    const process = hostSpawner(host.iii)(spawnOptions());
    const error = await nextError(process);
    expect(error.message).toBe('ide does not support stream');
    expect(process.exitCode).toBeNull();
  });

  it("a rejected spawn emits an error with ide's message", async () => {
    const host = fakeHost(async () => {
      throw new Error('spawn: No such file or directory (os error 2)');
    });
    const error = await nextError(hostSpawner(host.iii)(spawnOptions()));
    expect(error.message).toBe('spawn: No such file or directory (os error 2)');
  });

  it('exit message ends the process: binary frames reach stdout first', async () => {
    const host = fakeHost();
    const process = hostSpawner(host.iii)(spawnOptions());
    const chunks: Buffer[] = [];
    process.stdout.on('data', (chunk: Buffer) => chunks.push(chunk));
    const exited = once(process as never, 'exit');
    const ended = once(process.stdout, 'end');

    host.queue.push(binary('{"type":"system"}\n'));
    host.queue.push(binary('{"type":"result"}\n'));
    host.queue.push(text('{"exit_code":0}'));

    expect(await exited).toEqual([0, null]);
    await ended;
    expect(Buffer.concat(chunks).toString()).toBe('{"type":"system"}\n{"type":"result"}\n');
    expect(process.exitCode).toBe(0);
    expect(process.kill('SIGTERM')).toBe(false);
    expect(host.of('shell::kill')).toHaveLength(0);
  });

  it('an exit message without a code is a kill: exit(null, SIGKILL)', async () => {
    const host = fakeHost();
    const process = hostSpawner(host.iii)(spawnOptions());
    process.stdout.resume();
    const exited = once(process as never, 'exit');
    host.queue.push(text('{"exit_code":null}'));
    expect(await exited).toEqual([null, 'SIGKILL']);
    expect(process.exitCode).toBeNull();
    expect(process.signalCode).toBe('SIGKILL');
  });

  it('a stream that ends without an exit message is an error', async () => {
    const host = fakeHost();
    const process = hostSpawner(host.iii)(spawnOptions());
    process.stdout.resume();
    const failed = nextError(process);
    host.queue.push(binary('partial'));
    host.queue.push(null);
    expect((await failed).message).toBe('host process ended without an exit code');
  });

  it('what is written to stdin reaches the host process, and its end closes it', async () => {
    const host = fakeHost();
    const process = hostSpawner(host.iii)(spawnOptions());
    const closed = once(host.remoteStdin, 'finish');
    process.stdin.write('{"type":"user"}\n');
    process.stdin.end();
    await closed;
    expect(Buffer.concat(host.written).toString()).toBe('{"type":"user"}\n');
  });

  it('kill calls shell::kill with the job id, and so does an abort', async () => {
    const host = fakeHost();
    const spawn = hostSpawner(host.iii);
    const abort = new AbortController();
    const killed = spawn(spawnOptions());
    const aborted = spawn(spawnOptions({ signal: abort.signal }));
    const [first, second] = host.of('shell::exec_bg').map((call) => call.payload.job_id);
    // Both jobs have started once the bus answered.
    await vi.waitFor(() => expect(host.remoteStdin.listenerCount('unpipe')).toBe(2));

    expect(killed.kill('SIGTERM')).toBe(true);
    expect(killed.killed).toBe(true);
    expect(host.of('shell::kill').map((call) => call.payload)).toEqual([{ job_id: first }]);

    abort.abort();
    expect(aborted.killed).toBe(true);
    expect(host.of('shell::kill').map((call) => call.payload)).toEqual([
      { job_id: first },
      { job_id: second },
    ]);
  });

  it('kill before spawn answers is sent once the answer arrives', async () => {
    let answer: (value: unknown) => void = () => {};
    const host = fakeHost(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const process = hostSpawner(host.iii)(spawnOptions());
    const job_id = host.of('shell::exec_bg')[0]?.payload.job_id;

    expect(process.kill('SIGTERM')).toBe(true);
    expect(process.killed).toBe(true);
    expect(host.of('shell::kill')).toHaveLength(0);

    answer({ ...host.job, job_id });
    await vi.waitFor(() =>
      expect(host.of('shell::kill').map((call) => call.payload)).toEqual([{ job_id }]),
    );
  });
});
