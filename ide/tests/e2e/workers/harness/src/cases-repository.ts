import { existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync } from 'node:fs';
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
  failure?: { reason: string; message: string };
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
];
