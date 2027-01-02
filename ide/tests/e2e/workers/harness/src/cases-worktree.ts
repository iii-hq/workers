import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, expectEqual, type TestCase } from './cases.ts';

function newWorkdir(): string {
  return realpathSync(mkdtempSync(join(tmpdir(), 'iii-shell-worktree-')));
}

function git(cwd: string, ...args: string[]): string {
  const who = ['-c', 'user.name=t', '-c', 'user.email=t@example.com'];
  // Not the repository of whoever started this.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_')));
  return execFileSync('git', [...who, ...args], { cwd, env, encoding: 'utf8' }).trim();
}

function commit(cwd: string, file: string): string {
  writeFileSync(join(cwd, file), file);
  git(cwd, 'add', file);
  git(cwd, 'commit', '-q', '-m', file);
  return git(cwd, 'rev-parse', 'HEAD');
}

// The Rust tests call the code behind `shell::worktree::create`. These two go
// through the engine: the registered function, its payload, answer and codes.
export const WORKTREE_CASES: TestCase[] = [
  {
    name: "worktree_create_starts_from_the_remote's_newest_commit",
    async run({ call }) {
      const dir = newWorkdir();
      git(dir, 'init', '-q', '-b', 'main', 'remote');
      commit(join(dir, 'remote'), 'first.txt');
      git(dir, 'clone', '-q', 'remote', 'repo');
      const newest = commit(join(dir, 'remote'), 'second.txt');

      const path = join(dir, 'repo');
      const made = await call('shell::worktree::create', { path, branch: 'feat/a' });
      const folder = join(dir, 'repo.feat-a');
      expectEqual(
        [made.path, made.folder, made.branch, made.created, made.base, made.commit],
        [folder, folder, 'feat/a', true, 'origin/main', newest],
        'answer',
      );
      expectEqual(made.note, undefined, 'nothing to say about it');
      expectEqual(git(folder, 'rev-parse', 'HEAD'), newest, 'HEAD of the worktree');
      expect(existsSync(join(folder, 'second.txt')), 'its files are there');
    },
  },
  {
    name: 'worktree_create_outside_a_repository_rejects_s223',
    async run({ call, expectError }) {
      const path = newWorkdir();
      await expectError(() => call('shell::worktree::create', { path, branch: 'a' }), 'S223');
      expectEqual(readdirSync(path), [], 'nothing left behind');
    },
  },
  {
    name: 'worktree_remove_refuses_what_would_be_lost_and_takes_the_rest',
    async run({ call, expectError }) {
      const dir = newWorkdir();
      git(dir, 'init', '-q', '-b', 'main', 'repo');
      const repo = join(dir, 'repo');
      commit(repo, 'first.txt');
      const made = await call('shell::worktree::create', { path: repo, branch: 'a', from_remote: false });
      const path = made.path as string;
      writeFileSync(join(path, 'notes.txt'), 'only here');
      await expectError(() => call('shell::worktree::remove', { path, nobody_there: true }), 'S224');
      expect(existsSync(join(path, 'notes.txt')), 'the file is still there');

      git(path, 'clean', '-fq');
      const removed = await call('shell::worktree::remove', { path, nobody_there: true });
      expectEqual([removed.path, removed.branch], [path, 'a'], 'answer');
      expect(!existsSync(path), 'the folder is gone');
      expectEqual(git(repo, 'branch', '--format=%(refname:short)'), 'main', 'and its branch');
    },
  },
  {
    name: 'worktree_sweep_keeps_one_that_was_just_used',
    async run({ call }) {
      const dir = newWorkdir();
      git(dir, 'init', '-q', '-b', 'main', 'repo');
      const repo = join(dir, 'repo');
      commit(repo, 'first.txt');
      const made = await call('shell::worktree::create', { path: repo, branch: 'a', from_remote: false });
      const swept = await call('shell::worktree::sweep', { path: repo, unused_days: 1, in_use: [] });
      const kept = swept.kept as { path: string; why: string }[];
      expectEqual(swept.removed, [], 'nothing went');
      expectEqual(kept.map((one) => one.path), [made.path], 'what stayed');
      expect(existsSync(made.path as string), 'the folder is there');
    },
  },
];
