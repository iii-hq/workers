// An engine and the real `secrets`, as programs of their own on a free port.
//
// The engine is III_ENGINE_BIN, the worker III_SECRETS_BIN, else this repository's own build
// (`cargo build --manifest-path secrets/Cargo.toml`). Without one of them a test skips, and with
// III_E2E_REQUIRE it fails.
import { type ChildProcess, spawn } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { type IIIClient, registerWorker } from 'iii-sdk';

const built = fileURLToPath(new URL('../../../secrets/target/debug/secrets', import.meta.url));
const engine = process.env.III_ENGINE_BIN;
const secrets = process.env.III_SECRETS_BIN ?? (existsSync(built) ? built : undefined);

/** Whether both programs are here. */
export const canRun = Boolean(engine && secrets);
if (!canRun && process.env.III_E2E_REQUIRE) {
  throw new Error('set III_ENGINE_BIN and III_SECRETS_BIN');
}

const freePort = () =>
  new Promise<number>((resolve) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const address = server.address();
      server.close(() => resolve(typeof address === 'object' && address ? address.port : 0));
    });
  });

export class Live {
  private readonly root = mkdtempSync(join(tmpdir(), 'onepassword-e2e-'));
  private readonly log = join(this.root, 'programs.log');
  private readonly running: ChildProcess[] = [];
  private readonly clients: IIIClient[] = [];

  private constructor(private readonly url: string) {
    for (const folder of ['home', 'project']) mkdirSync(join(this.root, folder));
  }

  static async start(): Promise<Live> {
    const port = await freePort();
    const live = new Live(`ws://127.0.0.1:${port}`);
    const manager = { name: 'iii-worker-manager', config: { host: '127.0.0.1', port } };
    // JSON is YAML too.
    const config = join(live.root, 'engine.yaml');
    writeFileSync(config, JSON.stringify({ workers: [manager] }));
    live.run(engine ?? '', ['--no-update-check', '--config', config]);
    live.run(secrets ?? '', ['--url', live.url]);
    return live;
  }

  /** A connection with this worker's name. */
  client(workerName: string): IIIClient {
    const iii = registerWorker(this.url, {
      workerName,
      otel: { fetchInstrumentationEnabled: false },
    });
    this.clients.push(iii);
    return iii;
  }

  /** What proves to `secrets` that a call is the person's. */
  managerToken(): string {
    return readFileSync(join(this.root, 'home/.config/iii/secrets/manager.token'), 'utf8').trim();
  }

  /** Asks until the answer is a good one. Says what the programs wrote when it never is. */
  async until<T>(ask: () => Promise<T>, isGood: (answer: T) => boolean = () => true): Promise<T> {
    const end = Date.now() + 30_000;
    let last: unknown;
    while (Date.now() < end) {
      try {
        const answer = await ask();
        if (isGood(answer)) return answer;
        last = answer;
      } catch (error) {
        last = error;
      }
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    throw new Error(`never happened, last: ${last}\n${readFileSync(this.log, 'utf8')}`);
  }

  /** Every file the programs wrote, by its path. */
  files(): Map<string, string> {
    const all = readdirSync(this.root, { recursive: true, withFileTypes: true });
    const paths = all.filter((one) => one.isFile()).map((one) => join(one.parentPath, one.name));
    return new Map(paths.map((path) => [path, readFileSync(path, 'latin1')]));
  }

  async stop(): Promise<void> {
    await Promise.allSettled(this.clients.map((iii) => iii.shutdown()));
    // The engine last.
    for (const program of this.running.reverse()) {
      const gone = new Promise((resolve) => program.once('exit', resolve));
      if (program.exitCode === null && program.kill('SIGKILL')) await gone;
    }
    rmSync(this.root, { recursive: true, force: true });
  }

  private run(program: string, args: string[]): void {
    const log = openSync(this.log, 'a');
    // Only what it needs: no proxy, and no address of another engine.
    const env = {
      PATH: process.env.PATH,
      HOME: join(this.root, 'home'),
      III_URL: this.url,
      III_TELEMETRY_ENABLED: 'false',
      // The engine keeps its traces, for a test to read.
      OTEL_ENABLED: 'true',
      OTEL_EXPORTER_TYPE: 'memory',
    };
    const cwd = join(this.root, 'project');
    this.running.push(spawn(program, args, { cwd, env, stdio: ['ignore', log, log] }));
  }
}
