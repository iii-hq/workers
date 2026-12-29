import { execFileSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:https';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { type CaseContext, expect, expectEqual, type TestCase } from './cases.ts';

const ON_CHANGED = 'shell::repository::on-changed';

interface CloneStatus {
  id: string;
  url: string;
  login_removed: boolean;
  state: string;
  revision: number;
  ended_at?: number;
  failure?: { reason: string; message: string };
  found?: { renamed_to?: string; over_ssh?: boolean };
}

/** Everything `shell::repository::on-changed` tells an observer with `args`. */
async function observed({ iii }: CaseContext, target: string, args?: { id: string }) {
  const seen: CloneStatus[] = [];
  iii.registerFunction(target, async ({ input }: { input: CloneStatus }) => {
    seen.push(input);
    return null;
  });
  await iii.observe({ function_id: ON_CHANGED, args, capture: ['input'] }, target).ready();
  return seen;
}

async function until<T>({ sleep }: CaseContext, what: string, found: () => T | undefined): Promise<T> {
  for (const end = Date.now() + 20_000; Date.now() < end; await sleep(50)) {
    const now = found();
    if (now !== undefined) return now;
  }
  throw new Error(`${what} did not come within 20 s`);
}

// The Rust tests clone real repositories with the code behind these functions.
// These go through the engine: the calls, and what an observer receives.
// Nothing listens on port 9, so the clone needs no network and always ends the
// same.
export const REPOSITORY_CASES: TestCase[] = [
  {
    name: 'repository_clone_tells_its_observers_how_it_ends',
    async run(ctx) {
      const { call } = ctx;
      const path = join(realpathSync(mkdtempSync(join(tmpdir(), 'iii-shell-clone-'))), 'web');
      const all = await observed(ctx, 'e2e::repository-changed');
      const url = 'https://ada:hunter2@127.0.0.1:9/ada/web.git';
      const started = await call('shell::repository::clone', { url, path, key: 'e2e' });
      expectEqual([started.created, started.clone.login_removed], [true, true], 'answer');
      const id = started.clone.id as string;

      const ended = await until(ctx, 'the end', () => all.find((s) => s.id === id && s.state === 'failed'));
      expectEqual(ended.failure?.reason, 'no_network', 'why');
      expect(!JSON.stringify([started, all]).includes('hunter2'), 'the login is nowhere');
      const { clones } = await call('shell::repository::status', { id });
      expect(isDeepStrictEqual(clones, [ended]), `status ${JSON.stringify(clones)}, told ${JSON.stringify(ended)}`);
      expect(!existsSync(path), 'no folder is left');
      const again = await call('shell::repository::clone', { url, path, key: 'e2e' });
      expectEqual([again.created, again.clone.id], [false, id], 'the same key');

      // It has ended: who observes it only now is told at once how it stands.
      const late = await observed(ctx, 'e2e::one-repository-changed', { id });
      const first = await until(ctx, 'how it stands', () => late[0]);
      expect(isDeepStrictEqual(first, ended), `the first event ${JSON.stringify(first)}`);

      expectEqual(await call('shell::repository::forget', { id }), { forgotten: true }, 'forget');
      const left = await call('shell::repository::status', {});
      expect(!left.clones.some((s: CloneStatus) => s.id === id), 'and it is forgotten');
    },
  },
  {
    name: 'repository_create_makes_one_and_knows_its_key_again',
    async run({ call, expectError }) {
      const parent = realpathSync(mkdtempSync(join(tmpdir(), 'iii-shell-new-')));
      const ask = { name: 'Größe & Büro', parent, key: 'e2e' };
      const made = await call('shell::repository::create', ask);
      expectEqual(made.path, join(parent, 'grosse-buro'), 'its folder');
      expectEqual(readFileSync(join(made.path, 'README.md'), 'utf8'), '# Größe & Büro\n', 'README');
      // Whether git knows a name and address here is the computer's affair.
      expect((made.commit === undefined) !== (made.commit_failure === undefined), JSON.stringify(made));
      const again = await call('shell::repository::create', ask);
      expect(isDeepStrictEqual(again, made), `the same key: ${JSON.stringify(again)}`);
      expectEqual(readdirSync(parent), ['grosse-buro'], 'and no second folder');
      await expectError(() => call('shell::repository::create', { ...ask, name: 'other' }), 'S210');
    },
  },
  {
    name: 'repository_clone_asks_only_the_same_host_when_it_is_led_on',
    async run(ctx) {
      const { call } = ctx;
      const dir = realpathSync(mkdtempSync(join(tmpdir(), 'iii-shell-redirect-')));
      const run = (file: string, ...args: string[]) => execFileSync(file, args, { cwd: dir, stdio: 'pipe' }).toString();
      run('git', 'init', '-q', '-b', 'main', 'source');
      const as = ['-c', 'user.name=t', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false'];
      run('git', '-C', 'source', ...as, 'commit', '-q', '--allow-empty', '-m', 'first');
      run('git', 'clone', '-q', '--bare', 'source', 'www/team/new');
      run('git', '-C', 'www/team/new', 'update-server-info');
      const names = ['-addext', 'subjectAltName=DNS:localhost,IP:127.0.0.1', '-subj', '/CN=localhost'];
      const files = ['-keyout', 'key.pem', '-out', 'cert.pem'];
      run('openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', ...files, ...names);

      const asked: string[] = [];
      const [key, cert] = ['key.pem', 'cert.pem'].map((name) => readFileSync(join(dir, name)));
      const server = createServer({ key, cert }, (request, answer) => {
        const { host = '' } = request.headers;
        const [path, query] = (request.url ?? '').split('?');
        asked.push(`${host.split(':')[0]}${path}`);
        const [, , name, rest] = path.match(/^\/(team)\/([^/]+)(\/.*)$/) ?? [];
        const lead = (to: string) => answer.writeHead(301, { location: `${to}${rest}?${query}` }).end();
        if (name === 'old') return lead('/team/older');
        if (name === 'older') return lead(`https://localhost:${port}/team/new`);
        if (name === 'round') return lead('/team/round');
        if (name === 'away') return lead(`https://127.0.0.1:${port}/team/s3cret`);
        const file = join(dir, 'www', path);
        if (!existsSync(file)) return answer.writeHead(404).end();
        answer.end(readFileSync(file));
      });
      await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
      const { port } = server.address() as AddressInfo;
      const home = `https://localhost:${port}`;
      // The person's own settings: they trust this server, and follow it anywhere.
      const own = `http.${home}/`;
      run('git', 'config', '--global', `${own}.sslCAInfo`, join(dir, 'cert.pem'));
      run('git', 'config', '--global', `${own}.followRedirects`, 'true');
      try {
        const all = await observed(ctx, 'e2e::redirected-changed');
        const clone = async (name: string) => {
          const started = await call('shell::repository::clone', { url: `${home}/team/${name}`, path: join(dir, name) });
          const id = started.clone.id as string;
          return until(ctx, `the end of ${name}`, () => all.find((s) => s.id === id && s.ended_at !== undefined));
        };

        const moved = await clone('old');
        expectEqual([moved.state, moved.found?.renamed_to], ['done', `${home}/team/new`], JSON.stringify(moved));
        const origin = run('git', '-C', 'old', 'config', 'remote.origin.url').trim();
        expectEqual(origin, `${home}/team/old`, 'the address that was asked for');

        const away = await clone('away');
        expectEqual([away.state, away.failure?.reason], ['failed', 'address_refused'], JSON.stringify(away));
        expect(away.failure?.message.includes(`on 127.0.0.1:${port} now`) ?? false, `names it: ${away.failure?.message}`);
        expect(!JSON.stringify(away).includes('s3cret'), 'and not the path');
        expect(!asked.some((what) => what.startsWith('127.0.0.1')), `nobody went there: ${asked.join(', ')}`);

        const before = asked.length;
        const round = await clone('round');
        expectEqual([round.state, round.failure?.reason], ['failed', 'address_refused'], JSON.stringify(round));
        expectEqual(asked.length - before, 12, 'asked six times, each time with a look');
        expect(!existsSync(join(dir, 'round')), 'no folder is left');
      } finally {
        run('git', 'config', '--global', '--remove-section', own);
        server.close();
      }
    },
  },
  {
    name: 'repository_clone_tries_the_persons_ssh_key_when_https_cannot_see_it',
    async run(ctx) {
      const { call } = ctx;
      const dir = realpathSync(mkdtempSync(join(tmpdir(), 'iii-shell-ssh-')));
      const run = (file: string, ...args: string[]) => execFileSync(file, args, { cwd: dir, stdio: 'pipe' }).toString();
      run('git', 'init', '-q', '-b', 'main', 'source');
      const as = ['-c', 'user.name=t', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false'];
      run('git', '-C', 'source', ...as, 'commit', '-q', '--allow-empty', '-m', 'first');
      const names = ['-addext', 'subjectAltName=DNS:localhost', '-subj', '/CN=localhost'];
      const files = ['-keyout', 'key.pem', '-out', 'cert.pem'];
      run('openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', ...files, ...names);
      // Whoever asks this server for anything is to sign in.
      const [key, cert] = ['key.pem', 'cert.pem'].map((name) => readFileSync(join(dir, name)));
      const closed = { 'www-authenticate': 'Basic realm="closed"' };
      const server = createServer({ key, cert }, (_, answer) => answer.writeHead(401, closed).end());
      await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
      const home = `https://localhost:${(server.address() as AddressInfo).port}/`;
      // A program called ssh that writes down what it is told, and has the one key.
      const ssh = join(dir, 'ssh');
      const script = `#!/bin/sh\necho "$*" >> '${dir}/told'\nfor last; do :; done\ncase "$last" in *acme/open*) exec git-upload-pack '${dir}/source';; esac\nexit 255\n`;
      writeFileSync(ssh, script, { mode: 0o755 });
      const settings = [
        [`url.${home}.insteadOf`, 'https://github.com/'],
        [`http.${home}.sslCAInfo`, join(dir, 'cert.pem')],
        ['core.sshCommand', ssh],
      ];
      for (const [name, value] of settings) run('git', 'config', '--global', name, value);
      try {
        const all = await observed(ctx, 'e2e::over-ssh-changed');
        const clone = async (name: string) => {
          const url = `https://github.com/acme/${name}`;
          const started = await call('shell::repository::clone', { url, path: join(dir, name) });
          const id = started.clone.id as string;
          return until(ctx, `the end of ${name}`, () => all.find((s) => s.id === id && s.ended_at !== undefined));
        };
        const open = await clone('open');
        expectEqual([open.state, open.found?.over_ssh], ['done', true], JSON.stringify(open));
        const origin = run('git', '-C', 'open', 'config', 'remote.origin.url').trim();
        expectEqual(origin, 'git@github.com:acme/open', 'the address that works from now on');
        const told = readFileSync(join(dir, 'told'), 'utf8');
        for (const option of ['BatchMode=yes', 'StrictHostKeyChecking=yes', ' -a ', ' -k '])
          expect(told.includes(option), `${option} in ${told}`);

        const shut = await clone('shut');
        expectEqual([shut.state, shut.failure?.reason], ['failed', 'not_found'], JSON.stringify(shut));
        expect(!existsSync(join(dir, 'shut')), 'no folder is left');
      } finally {
        for (const [name] of settings) run('git', 'config', '--global', '--unset', name);
        server.close();
      }
    },
  },
];
