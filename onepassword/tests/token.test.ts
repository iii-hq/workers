import { chmodSync, mkdtempSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { readToken } from '../src/token.js';

/** Runs once, right after the worker looked at the file. */
let afterLook: (() => void) | undefined;
vi.mock('node:fs', async (original) => {
  const fs = await original<typeof import('node:fs')>();
  const fstatSync = (open: number) => {
    const seen = fs.fstatSync(open);
    afterLook?.();
    afterLook = undefined;
    return seen;
  };
  return { ...fs, fstatSync };
});

let folder: string;
let file: string;

beforeEach(() => {
  folder = mkdtempSync(join(tmpdir(), 'onepassword-token-'));
  file = join(folder, 'token');
  writeFileSync(file, 'ops_file\nsecond line\n', { mode: 0o600 });
});
afterEach(() => rmSync(folder, { recursive: true, force: true }));

const fromFile = () => readToken({ OP_SERVICE_ACCOUNT_TOKEN_FILE: file });

it('takes the variable first, then the first line of the file', () => {
  expect(
    readToken({ OP_SERVICE_ACCOUNT_TOKEN: ' ops_env ', OP_SERVICE_ACCOUNT_TOKEN_FILE: file }),
  ).toMatchObject({ value: 'ops_env' });
  expect(
    readToken({ OP_SERVICE_ACCOUNT_TOKEN: ' ', OP_SERVICE_ACCOUNT_TOKEN_FILE: file }),
  ).toMatchObject({ value: 'ops_file' });
});

it('has a tag that changes with the token and does not hold it', () => {
  const one = readToken({ OP_SERVICE_ACCOUNT_TOKEN: 'ops_one' });
  const two = readToken({ OP_SERVICE_ACCOUNT_TOKEN: 'ops_two' });
  if (!('tag' in one && 'tag' in two)) throw new Error('a token is missing');
  expect(one.tag).not.toBe(two.tag);
  expect(one.tag).not.toContain('ops');
});

it('is missing without either, and with an empty or absent file', () => {
  expect(readToken({})).toEqual({ problem: 'token_missing' });
  writeFileSync(file, '\n');
  expect(fromFile()).toEqual({ problem: 'token_missing' });
  rmSync(file);
  expect(fromFile()).toEqual({ problem: 'token_missing' });
});

it.skipIf(process.platform === 'win32')('refuses a file others could read or replace', () => {
  chmodSync(file, 0o640);
  expect(fromFile()).toEqual({ problem: 'token_file_exposed' });
  chmodSync(file, 0o600);
  chmodSync(folder, 0o777);
  expect(fromFile()).toEqual({ problem: 'token_file_exposed' });
  chmodSync(folder, 0o700);
  expect(fromFile()).toMatchObject({ value: 'ops_file' });

  const link = join(folder, 'link');
  symlinkSync(file, link);
  expect(readToken({ OP_SERVICE_ACCOUNT_TOKEN_FILE: link })).toEqual({
    problem: 'token_file_exposed',
  });
});

it.skipIf(process.platform === 'win32')('reads the file it looked at, and no other', () => {
  const other = join(folder, 'other');
  writeFileSync(other, 'ops_somebody_elses\n');
  afterLook = () => renameSync(other, file);
  expect(fromFile()).toMatchObject({ value: 'ops_file' });
  expect(afterLook).toBeUndefined();
});

it.skipIf(!process.getuid?.())('says when it may not open the file', () => {
  chmodSync(file, 0o000);
  expect(fromFile()).toEqual({ problem: 'token_file_exposed' });
});
