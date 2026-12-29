import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  Backend,
  LOOK_AGAIN_MS,
  LOOK_WITHIN_MS,
  LOOKS_AT_ONCE,
  OK_LASTS_MS,
  ONE_MORE_LOOK_MS,
} from '../src/backend.js';
import { Store, TAG } from '../src/store.js';
import type { Token } from '../src/token.js';
import { FakeOnePassword } from './support/one-password.js';

let op: FakeOnePassword;
let token: Token;
let wanted: string;
let now: number;
let backend: Backend;

beforeEach(() => {
  op = new FakeOnePassword();
  token = { value: 'ops_good', tag: 'good' };
  wanted = 'iii secrets';
  now = 1_000_000;
  const store = new Store({ signIn: op.signIn, token: () => token, now: () => now });
  backend = new Backend(
    store,
    () => wanted,
    () => now,
  );
});

const problem = (name: string) => expect.objectContaining({ problem: name });

describe('put', () => {
  it('makes one tagged password item titled with the name', async () => {
    const { reference } = await backend.put({ name: 'OPENAI_API_KEY', value: 'sk-1' });
    expect(reference).toBe('v1/i1');
    const item = op.items.get('v1/i1');
    expect(item?.title).toBe('OPENAI_API_KEY');
    expect(item?.tags).toEqual([TAG]);
    expect(item?.fields).toEqual([expect.objectContaining({ id: 'password', value: 'sk-1' })]);
  });

  it('makes a new item for a rotated value and leaves the old one', async () => {
    const first = await backend.put({ name: 'A', value: 'one' });
    const second = await backend.put({ name: 'A', value: 'two' });
    expect(second.reference).not.toBe(first.reference);
    expect(await backend.get({ name: 'A', ...first })).toEqual({ value: 'one' });
  });

  it('looks the vault up once', async () => {
    await backend.put({ name: 'A', value: '1' });
    await backend.put({ name: 'B', value: '2' });
    expect(op.calls.filter((call) => call === 'vaults')).toHaveLength(1);
  });

  it('takes the vault by id, and refuses a name two vaults have', async () => {
    op.vaults = [
      { id: 'v1', title: 'same' },
      { id: 'v2', title: 'same' },
    ];
    wanted = 'same';
    await expect(backend.put({ name: 'A', value: '1' })).rejects.toEqual(
      problem('vault_ambiguous'),
    );
    wanted = 'v2';
    expect((await backend.put({ name: 'A', value: '1' })).reference).toMatch(/^v2\//);
  });

  it('says that the vault is missing or not set', async () => {
    wanted = 'other';
    await expect(backend.put({ name: 'A', value: '1' })).rejects.toEqual(
      problem('vault_not_found'),
    );
    wanted = '';
    await expect(backend.put({ name: 'A', value: '1' })).rejects.toEqual(problem('vault_not_set'));
  });

  it('looks for the vault again after it was deleted', async () => {
    await backend.put({ name: 'A', value: '1' });
    op.fail('create', new Error('resource not found'));
    await expect(backend.put({ name: 'A', value: '1' })).rejects.toEqual(
      problem('vault_not_found'),
    );
    await backend.put({ name: 'A', value: '1' });
    expect(op.calls.filter((call) => call === 'vaults')).toHaveLength(2);
  });
});

describe('get', () => {
  it('refuses an item this worker did not make, and one made for another secret', async () => {
    op.add('mine', 'v1', { title: 'A', tags: [] });
    await expect(backend.get({ name: 'A', reference: 'v1/mine' })).rejects.toEqual(
      problem('other_item'),
    );
    const { reference } = await backend.put({ name: 'B', value: '1' });
    await expect(backend.get({ name: 'A', reference })).rejects.toEqual(problem('other_item'));
  });

  it('refuses a reference into another vault without reading there', async () => {
    op.vaults.push({ id: 'v2', title: 'private' });
    op.add('x', 'v2', { title: 'A', tags: [TAG] });
    await expect(backend.get({ name: 'A', reference: 'v2/x' })).rejects.toEqual(
      problem('reference_invalid'),
    );
    expect(op.calls).not.toContain('get');
  });

  it.each([
    '',
    'v1',
    'v1/',
    'v1/a/b',
    'v1/../v2',
  ])('refuses the reference %j', async (reference) => {
    await expect(backend.get({ name: 'A', reference })).rejects.toEqual(
      problem('reference_invalid'),
    );
  });

  it('tells a missing item from an item without a value', async () => {
    await expect(backend.get({ name: 'A', reference: 'v1/gone' })).rejects.toEqual(
      problem('not_found'),
    );
    op.add('empty', 'v1', { title: 'A', tags: [TAG] });
    await expect(backend.get({ name: 'A', reference: 'v1/empty' })).rejects.toEqual(
      problem('value_missing'),
    );
  });
});

describe('remove', () => {
  it('deletes the item, and says when it was gone already', async () => {
    const { reference } = await backend.put({ name: 'A', value: '1' });
    expect(await backend.remove({ name: 'A', reference })).toEqual({ deleted: true });
    expect(await backend.remove({ name: 'A', reference })).toEqual({ deleted: false });
  });

  it('never deletes an item that is not its own', async () => {
    op.add('mine', 'v1', { title: 'A', tags: ['important'] });
    await expect(backend.remove({ name: 'A', reference: 'v1/mine' })).rejects.toEqual(
      problem('other_item'),
    );
    expect(op.items.has('v1/mine')).toBe(true);
  });

  it('does not call an item gone when its title was changed', async () => {
    const { reference } = await backend.put({ name: 'A', value: '1' });
    const item = op.items.get(reference);
    if (item) item.title = 'renamed';
    await expect(backend.remove({ name: 'A', reference })).rejects.toEqual(problem('other_item'));
  });

  it('waits longer than any other call, since nobody asks again', async () => {
    const { reference } = await backend.put({ name: 'A', value: '1' });
    op.holds.get = Promise.resolve().then(() => {
      now += 30_000;
    });
    expect(await backend.remove({ name: 'A', reference })).toEqual({ deleted: true });
  });
});

describe('check', () => {
  it('says what is missing without asking 1Password', async () => {
    wanted = '';
    expect(await backend.check()).toEqual({
      token: true,
      vault: false,
      reachable: false,
      reason: 'vault_not_set',
    });
    token = { problem: 'token_missing' };
    expect(await backend.check()).toMatchObject({
      token: false,
      reason: 'token_missing',
    });
    expect(op.calls).toEqual([]);
  });

  it('asks 1Password once for many who ask', async () => {
    await Promise.all([backend.check(), backend.check(), backend.check()]);
    now += OK_LASTS_MS - 1;
    expect(await backend.check()).toMatchObject({ reachable: true, reason: 'ok' });
    expect(op.calls.filter((call) => call === 'vaults')).toHaveLength(1);
    now += 1;
    await Promise.all([backend.check(), backend.check(), backend.check()]);
    expect(op.calls.filter((call) => call === 'vaults')).toHaveLength(2);
  });

  it('is not "ok" any more once 1Password refused the token', async () => {
    const { reference } = await backend.put({ name: 'A', value: '1' });
    expect(await backend.check()).toMatchObject({ reason: 'ok' });
    op.tokens.clear();
    await expect(backend.get({ name: 'A', reference })).rejects.toEqual(problem('auth_failed'));
    expect(await backend.check()).toMatchObject({
      reachable: false,
      reason: 'auth_failed',
    });
  });

  it('does not ask again and again while the token is refused', async () => {
    op.tokens.clear();
    for (let i = 0; i < 3; i += 1) {
      expect(await backend.check()).toMatchObject({ reason: 'auth_failed' });
    }
    expect(op.calls).toEqual(['signIn']);
  });

  it('asks 1Password at most seven times for a thousand questions in an hour', async () => {
    for (let i = 0; i < 1_000; i += 1) {
      await backend.check();
      now += 3_600;
    }
    expect(op.calls.filter((call) => call === 'vaults').length).toBeLessThanOrEqual(7);
  });

  it('looks again a minute after it did not work', async () => {
    op.fail('signIn', new Error('network'));
    expect(await backend.check()).toMatchObject({ reason: 'unreachable' });
    now += LOOK_AGAIN_MS - 1;
    expect(await backend.check()).toMatchObject({ reason: 'unreachable' });
    now += 1;
    expect(await backend.check()).toMatchObject({ reason: 'ok' });
  });

  it('has 20 looks and one more every five minutes, for as long as it does not work', async () => {
    op.tokens.clear();
    const day = 24 * 60 * 60_000;
    for (const end = now + day; now < end; now += 10_000) await backend.check();
    expect(op.calls.length).toBeLessThanOrEqual(LOOKS_AT_ONCE + day / ONE_MORE_LOOK_MS);
    expect(op.calls.length).toBeGreaterThan(day / ONE_MORE_LOOK_MS);
  });

  it('gives no new looks for another token or vault, and says when it has none', async () => {
    for (let i = 0; i < 100; i += 1) {
      token = { value: `ops_${i}`, tag: `${i}` };
      await backend.check();
    }
    expect(op.calls).toHaveLength(LOOKS_AT_ONCE);
    const answer = await backend.check();
    expect(answer).toMatchObject({ reachable: false, reason: 'unreachable' });
    expect(answer).not.toHaveProperty('checked_at');
    expect(answer.next_check_at).toBe(new Date(1_000_000 + ONE_MORE_LOOK_MS).toISOString());
  });

  it('repeats an old answer with its real time, and says when it asks again', async () => {
    op.tokens.clear();
    for (let i = 0; i < LOOKS_AT_ONCE; i += 1) {
      await backend.check();
      now += LOOK_AGAIN_MS;
    }
    // One look came back every five minutes meanwhile: use those up as well.
    let answer = await backend.check();
    while (!answer.next_check_at) {
      now += LOOK_AGAIN_MS;
      answer = await backend.check();
    }
    const asked = op.calls.length;
    expect(Date.parse(answer.checked_at ?? '')).toBeLessThanOrEqual(now - LOOK_AGAIN_MS);
    expect(Date.parse(answer.next_check_at)).toBeGreaterThan(now);
    now = Date.parse(answer.next_check_at);
    expect(await backend.check()).not.toHaveProperty('next_check_at');
    expect(op.calls.length).toBe(asked + 1);
  });

  it('never holds up a secret when the looks are used up', async () => {
    for (let i = 0; i < LOOKS_AT_ONCE; i += 1) {
      token = { value: `ops_${i}`, tag: `${i}` };
      await backend.check();
    }
    token = { value: 'ops_good', tag: 'good' };
    const { reference } = await backend.put({ name: 'A', value: '1' });
    expect(await backend.get({ name: 'A', reference })).toEqual({ value: '1' });
    expect(await backend.check()).toMatchObject({ reason: 'ok' });
  });

  it('knows from a secret that was read that 1Password answers, and asks nothing', async () => {
    op.fail('signIn', new Error('network'));
    expect(await backend.check()).toMatchObject({ reason: 'unreachable' });
    await backend.put({ name: 'A', value: '1' });
    const before = op.calls.length;
    expect(await backend.check()).toMatchObject({ reason: 'ok' });
    expect(op.calls).toHaveLength(before);
  });

  it('answers everybody when 1Password never does, and looks again later', async () => {
    vi.useFakeTimers();
    try {
      op.holds.vaults = new Promise(() => {});
      const asked = [backend.check(), backend.check()];
      await vi.advanceTimersByTimeAsync(LOOK_WITHIN_MS);
      for (const status of await Promise.all(asked)) {
        expect(status).toMatchObject({ reachable: false, reason: 'unreachable' });
      }
      expect(op.calls.filter((call) => call === 'vaults')).toHaveLength(1);
      delete op.holds.vaults;
      now += LOOK_AGAIN_MS;
      expect(await backend.check()).toMatchObject({ reachable: true, reason: 'ok' });
    } finally {
      vi.useRealTimers();
    }
  });

  it('says nothing of a new vault from a write into the one before', async () => {
    await backend.put({ name: 'A', value: '1' });
    let goOn = () => {};
    op.holds.create = new Promise((resolve) => {
      goOn = resolve;
    });
    const writing = backend.put({ name: 'B', value: '2' });
    await vi.waitFor(() => expect(op.calls.filter((call) => call === 'create')).toHaveLength(2));
    wanted = 'no such vault';
    goOn();
    await writing;
    expect(await backend.check()).toMatchObject({ reachable: false, reason: 'vault_not_found' });
  });

  it('looks again for a new token or another vault', async () => {
    await backend.check();
    wanted = 'other';
    expect(await backend.check()).toMatchObject({ reason: 'vault_not_found' });
    op.tokens.add('ops_new');
    token = { value: 'ops_new', tag: 'new' };
    wanted = 'iii secrets';
    expect(await backend.check()).toMatchObject({ reason: 'ok' });
  });
});

it('never repeats a value or what 1Password said', async () => {
  const log = vi.spyOn(console, 'error');
  op.fail('create', new Error('could not store sk-secret'));
  const error = await backend.put({ name: 'A', value: 'sk-secret' }).catch((thrown) => thrown);
  expect(`${error.message} ${error.stack} ${JSON.stringify(error)}`).not.toContain('sk-secret');
  expect(log).not.toHaveBeenCalled();
});
