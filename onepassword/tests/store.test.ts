import { RateLimitExceededError } from '@1password/sdk';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { START_WITHIN_MS, STUCK_AFTER_MS, Store } from '../src/store.js';
import type { Token } from '../src/token.js';
import { FakeOnePassword } from './support/one-password.js';

let op: FakeOnePassword;
let token: Token;
let store: Store;

beforeEach(() => {
  vi.useFakeTimers();
  op = new FakeOnePassword();
  op.add('a', 'v1', { title: 'A' });
  token = { value: 'ops_good', tag: 'good' };
  store = new Store({ signIn: op.signIn, token: () => token });
});
afterEach(() => vi.useRealTimers());

const count = (call: string) => op.calls.filter((each) => each === call).length;
const problem = (name: string) => expect.objectContaining({ problem: name });
/** Settled, so that a rejection before the clock moves is no unhandled one. */
const settled = <T>(work: Promise<T>) =>
  work.then(
    (value) => ({ value }),
    (error) => ({ error }),
  );

describe('signing in', () => {
  it('signs in once for calls at the same time', async () => {
    await Promise.all([store.read('v1', 'a'), store.read('v1', 'a')]);
    expect(count('signIn')).toBe(1);
  });

  it('signs in again after a refused token, with the one that is there then', async () => {
    await store.read('v1', 'a');
    op.tokens = new Set(['ops_new']);
    await expect(store.read('v1', 'a')).rejects.toEqual(problem('auth_failed'));
    token = { value: 'ops_new', tag: 'new' };
    await store.read('v1', 'a');
    expect(count('signIn')).toBe(2);
  });

  it('signs in again after a sign-in that failed', async () => {
    op.fail('signIn', new Error('network'));
    await expect(store.read('v1', 'a')).rejects.toEqual(problem('unreachable'));
    await store.read('v1', 'a');
    expect(count('signIn')).toBe(2);
  });
});

describe('writes', () => {
  it('sends one at a time', async () => {
    await Promise.all(['A', 'B', 'C'].map((name) => store.create('v1', name, 'x')));
    expect(op.mostAtOnce).toBe(1);
  });

  it('tries a write that met another change again, twice', async () => {
    const conflict = () => new Error('data conflict occurred on the server');
    op.fail('create', conflict(), conflict());
    const made = settled(store.create('v1', 'A', 'x'));
    await vi.runAllTimersAsync();
    expect(await made).toHaveProperty('value');
    expect(count('create')).toBe(3);

    op.fail('create', conflict(), conflict(), conflict());
    const refused = settled(store.create('v1', 'A', 'x'));
    await vi.runAllTimersAsync();
    expect(await refused).toEqual({ error: problem('conflict') });
    expect(count('create')).toBe(6);
  });

  it('never repeats a write that failed in another way', async () => {
    op.fail('create', new Error('connection reset'));
    await expect(store.create('v1', 'A', 'x')).rejects.toEqual(problem('unreachable'));
    expect(count('create')).toBe(1);
  });

  it('does not send a write that waited too long', async () => {
    op.holds.create = new Promise(() => {});
    void settled(store.create('v1', 'A', 'x'));
    // The slot is taken, and then free again only after the time is over.
    const second = settled(store.create('v1', 'B', 'x'));
    await vi.advanceTimersByTimeAsync(START_WITHIN_MS);
    expect(await second).toEqual({ error: problem('unreachable') });
    expect(count('create')).toBe(1);
  });

  it('does not send a write whose sign-in took too long', async () => {
    op.holds.signIn = new Promise((resolve) => setTimeout(resolve, START_WITHIN_MS + 1));
    const late = settled(store.create('v1', 'A', 'x'));
    await vi.advanceTimersByTimeAsync(START_WITHIN_MS + 1);
    expect(await late).toEqual({ error: problem('unreachable') });
    expect(count('create')).toBe(0);
  });

  it('goes on after a call that never ended', async () => {
    op.holds.create = new Promise(() => {});
    void settled(store.create('v1', 'A', 'x'));
    await vi.advanceTimersByTimeAsync(STUCK_AFTER_MS);
    delete op.holds.create;
    await expect(store.create('v1', 'B', 'x')).resolves.toBe('i1');
  });
});

it('goes on after a sign-in that never ended', async () => {
  op.holds.signIn = new Promise(() => {});
  void settled(store.read('v1', 'a'));
  await vi.advanceTimersByTimeAsync(0);
  delete op.holds.signIn;
  await vi.advanceTimersByTimeAsync(STUCK_AFTER_MS);
  await expect(store.read('v1', 'a')).resolves.toMatchObject({ title: 'A' });
});

it('leaves a newer client alone when an old call never ended', async () => {
  op.holds.get = new Promise(() => {});
  void settled(store.read('v1', 'a'));
  await vi.advanceTimersByTimeAsync(0);
  delete op.holds.get;
  op.tokens.add('ops_new');
  token = { value: 'ops_new', tag: 'new' };
  await store.read('v1', 'a');
  await vi.advanceTimersByTimeAsync(STUCK_AFTER_MS);
  await store.read('v1', 'a');
  expect(count('signIn')).toBe(2);
});

describe('limits', () => {
  it('stops asking for a minute, and only for that kind of call', async () => {
    op.fail('get', new RateLimitExceededError('any words'));
    await expect(store.read('v1', 'a')).rejects.toEqual(problem('rate_limited'));
    await vi.advanceTimersByTimeAsync(59_000);
    await expect(store.read('v1', 'a')).rejects.toEqual(problem('rate_limited'));
    expect(count('get')).toBe(1);
    await expect(store.create('v1', 'B', 'x')).resolves.toBe('i1');
    await vi.advanceTimersByTimeAsync(1_000);
    await expect(store.read('v1', 'a')).resolves.toBeDefined();
  });

  it('counts refusals at the same time once', async () => {
    op.fail('get', ...[1, 2, 3].map(() => new RateLimitExceededError('any words')));
    await Promise.all([1, 2, 3].map(() => settled(store.read('v1', 'a'))));
    await vi.advanceTimersByTimeAsync(60_000);
    await expect(store.read('v1', 'a')).resolves.toBeDefined();
  });

  it('waits twice as long after each refusal, and forgets that after an answer', async () => {
    const refuse = () => op.fail('get', new Error('too many requests'));
    refuse();
    await expect(store.read('v1', 'a')).rejects.toBeDefined();
    await vi.advanceTimersByTimeAsync(60_000);
    refuse();
    await expect(store.read('v1', 'a')).rejects.toBeDefined();
    await vi.advanceTimersByTimeAsync(119_000);
    await expect(store.read('v1', 'a')).rejects.toEqual(problem('rate_limited'));
    expect(count('get')).toBe(2);
    await vi.advanceTimersByTimeAsync(1_000);
    await store.read('v1', 'a');
    refuse();
    await expect(store.read('v1', 'a')).rejects.toBeDefined();
    await vi.advanceTimersByTimeAsync(60_000);
    await expect(store.read('v1', 'a')).resolves.toBeDefined();
  });

  it('starts afresh with another token', async () => {
    op.fail('get', new Error('too many requests'));
    await expect(store.read('v1', 'a')).rejects.toBeDefined();
    op.tokens.add('ops_new');
    token = { value: 'ops_new', tag: 'new' };
    await expect(store.read('v1', 'a')).resolves.toBeDefined();
  });
});
