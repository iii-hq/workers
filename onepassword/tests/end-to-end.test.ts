// The worker behind the real `secrets`, on a real engine. Only 1Password is a stand-in.
import '../src/private.js';
import type { IIIClient } from 'iii-sdk';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { Store } from '../src/store.js';
import { registerOnePassword } from '../src/worker.js';
import { canRun, Live } from './support/live.js';
import { FakeOnePassword } from './support/one-password.js';

const FIRST = 'mAdeUp-first-7Qz9';
const SECOND = 'mAdeUp-second-4Kx2';
const THIRD = 'mAdeUp-third-8Wv5';
const TOKEN = 'mAdeUp-token-3Rb6';

// One story: each step goes on where the one before ended.
describe.skipIf(!canRun)('behind the real secrets worker', { timeout: 60_000 }, () => {
  const op = new FakeOnePassword();
  let live: Live;
  let reader: IIIClient;
  let other: IIIClient;
  let manager_token: string;

  const call = <T>(iii: IIIClient, function_id: string, payload: unknown = {}) =>
    iii.call<unknown, T>({ function_id, payload, timeoutMs: 15_000 });
  const resolve = async (iii: IIIClient) =>
    (await call<{ value: string }>(iii, 'secrets::resolve', { ref: 'secret://TRIAL' })).value;
  const kept = () => [...op.items.values()].map((item) => item.title);

  beforeAll(async () => {
    live = await Live.start();
    reader = live.client('reader');
    other = live.client('other');
    await live.until(() => call(reader, 'secrets::status'));
    op.tokens = new Set([TOKEN]);
    const store = new Store({ signIn: op.signIn, token: () => ({ value: TOKEN, tag: 'made-up' }) });
    await registerOnePassword(live.client('onepassword'), store);
    await call(reader, 'configuration::set', {
      id: 'secrets',
      value: { backend: { provider: 'worker', worker: 'onepassword' } },
    });
    manager_token = await live.until(async () => live.managerToken());
  }, 60_000);

  afterAll(() => live?.stop());

  it('uses a vault as soon as the settings name it', async () => {
    const status = () => call<{ vault: boolean; reason: string }>(reader, 'onepassword::status');
    expect(await status()).toMatchObject({ vault: false });
    await call(reader, 'configuration::set', {
      id: 'onepassword',
      value: { vault: 'iii secrets' },
    });
    await live.until(status, ({ vault }) => vault);
  });

  it('keeps a secret, and secrets answers who may read it', async () => {
    const consumers = ['reader'];
    await live.until(() =>
      call(reader, 'secrets::set', { name: 'TRIAL', value: FIRST, consumers, manager_token }),
    );
    expect(kept()).toEqual(['TRIAL']);
    expect(JSON.stringify(await call(reader, 'secrets::list'))).toContain('onepassword');
    expect(await resolve(reader)).toBe(FIRST);
    await expect(resolve(other)).rejects.toMatchObject({ code: 'SECRET_FORBIDDEN' });
  });

  it('refuses every worker but secrets, and lets nobody observe', async () => {
    const [item] = op.items.values();
    const input = { name: 'TRIAL', value: 'x', reference: `${item?.vaultId}/${item?.id}` };
    const before = op.calls.length;
    for (const verb of ['get', 'put', 'delete']) {
      const id = `onepassword::secrets::${verb}`;
      const refusal = { error: { code: 'SECRET_FORBIDDEN' } };
      expect(await call(other, id, input), id).toMatchObject(refusal);
      const watching = async () => other.observe({ function_id: id }, 'other::sink').ready();
      await expect(watching(), id).rejects.toThrow();
    }
    expect(op.calls).toHaveLength(before);
    expect(await resolve(reader)).toBe(FIRST);
  });

  it('changes the value, and the item before it goes', async () => {
    await call(reader, 'secrets::set', { name: 'TRIAL', value: SECOND, manager_token });
    expect(await resolve(reader)).toBe(SECOND);
    const change = { name: 'TRIAL', expected: SECOND, value: THIRD };
    expect(await call(reader, 'secrets::compare-and-set', change)).toMatchObject({ swapped: true });
    expect(await resolve(reader)).toBe(THIRD);
    await live.until(
      async () => kept(),
      (titles) => titles.length === 1,
    );
  });

  it('deletes it', async () => {
    await call(reader, 'secrets::delete', { name: 'TRIAL', manager_token });
    await expect(resolve(reader)).rejects.toMatchObject({ code: 'SECRET_NOT_FOUND' });
    await live.until(
      async () => kept(),
      (titles) => titles.length === 0,
    );
  });

  it('leaves no value and no token in a trace, a log or a file', async () => {
    const list = () =>
      call(reader, 'engine::traces::list', { limit: 500, include_internal: true }).then((found) =>
        JSON.stringify(found),
      );
    // Traces arrive a little later than the calls they are of.
    await live.until(list, (found) => found.includes('onepassword::secrets::delete'));
    const found = await list();
    const texts = live.files().set('traces', found);
    for (const [, trace_id] of found.matchAll(/"trace_id":"([0-9a-f]{32})"/g)) {
      const trace = await call(reader, 'engine::traces::tree', { trace_id });
      texts.set(`trace ${trace_id}`, JSON.stringify(trace));
    }
    texts.set('logs', JSON.stringify(await call(reader, 'engine::logs::list', { limit: 5_000 })));
    expect(texts.size).toBeGreaterThan(10);
    for (const secret of [FIRST, SECOND, THIRD, TOKEN]) {
      const forms = [secret, Buffer.from(secret).toString('base64').replace(/=+$/, '')];
      const where = [...texts].filter(([, text]) => forms.some((form) => text.includes(form)));
      expect(where.map(([name]) => name)).toEqual([]);
    }
  });
});
