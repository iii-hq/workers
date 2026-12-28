import { chmodSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { readToken } from '../src/token.js';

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
  expect(one).not.toEqual(two);
  expect('tag' in one && one.tag).not.toContain('ops');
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
