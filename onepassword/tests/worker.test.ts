import type { IIIClient, InvocationContext, RegisterFunctionOptions } from 'iii-sdk';
import { beforeEach, describe, expect, it } from 'vitest';
import { Store } from '../src/store.js';
import { registerOnePassword } from '../src/worker.js';
import { FakeOnePassword } from './support/one-password.js';

type Handler = (input: unknown) => Promise<unknown>;

let op: FakeOnePassword;
let functions: Map<string, { handler: Handler; options: RegisterFunctionOptions }>;
let holder: { id: string; name: string; namespace: string } | undefined;
let settings: { vault: string };
let asked: string[];
let engineDown: boolean;
let invocation: InvocationContext | undefined;
let observed: unknown[];

beforeEach(async () => {
  op = new FakeOnePassword();
  functions = new Map();
  holder = { id: 'c-secrets', name: 'secrets', namespace: 'default' };
  settings = { vault: 'iii secrets' };
  asked = [];
  engineDown = false;
  observed = [];
  const iii = {
    registerFunction: (id: string, handler: Handler, options: RegisterFunctionOptions) =>
      functions.set(id, { handler, options }),
    currentInvocation: () => invocation,
    observe: (source: unknown, target: unknown) => {
      observed.push([source, target]);
      return { ready: async () => {} };
    },
    call: async ({ function_id }: { function_id: string }) => {
      asked.push(function_id);
      if (function_id === 'configuration::get') return { value: settings };
      if (function_id !== 'engine::workers::info') return {};
      if (engineDown) throw Object.assign(new Error('timeout'), { code: 'TIMEOUT' });
      if (!holder) throw Object.assign(new Error('no such worker'), { code: 'NOT_FOUND' });
      return { worker: holder };
    },
  } as unknown as IIIClient;
  const store = new Store({
    signIn: op.signIn,
    token: () => ({ value: 'ops_good', tag: 'good' }),
  });
  await registerOnePassword(iii, store);
});

const invoke = (
  id: string,
  input: unknown,
  worker_id: string | undefined = 'c-secrets',
  more: Partial<InvocationContext> = {},
) => {
  invocation = {
    function_id: id,
    invocation_id: 'i',
    observe_depth: 0,
    caller: worker_id ? { worker_id } : {},
    ...more,
  };
  return functions.get(id)?.handler(input);
};
const refusedWith = (code: string) => ({ error: { code, message: expect.any(String) } });

describe('who is answered', () => {
  it('answers the connection that holds the name `secrets`', async () => {
    const put = await invoke('onepassword::secrets::put', { name: 'A', value: '1' });
    expect(put).toEqual({ reference: 'v1/i1' });
    expect(await invoke('onepassword::secrets::get', { name: 'A', reference: 'v1/i1' })).toEqual({
      value: '1',
    });
    // Remembered: a read of a secret should not cost a question to the engine each time.
    expect(asked.filter((id) => id === 'engine::workers::info')).toHaveLength(1);
    expect(await invoke('onepassword::secrets::delete', { name: 'A', reference: 'v1/i1' })).toEqual(
      { deleted: true },
    );
  });

  it.each(['put', 'get', 'delete'])('refuses everybody else at %s', async (verb) => {
    const input = { name: 'A', value: '1', reference: 'v1/i1' };
    const id = `onepassword::secrets::${verb}`;
    expect(await invoke(id, input, 'c-other')).toEqual(refusedWith('SECRET_FORBIDDEN'));
    expect(await invoke(id, input, '')).toEqual(refusedWith('SECRET_FORBIDDEN'));
    expect(op.calls).toEqual([]);
  });

  it('refuses a call made for an observer', async () => {
    const answer = await invoke(
      'onepassword::secrets::get',
      { name: 'A', reference: 'v1/i1' },
      'c-secrets',
      { activation: { observer_id: 'o' } },
    );
    expect(answer).toEqual(refusedWith('SECRET_FORBIDDEN'));
  });

  it('refuses a `secrets` of another namespace, and when none is connected', async () => {
    holder = { id: 'c-secrets', name: 'secrets', namespace: 'other' };
    const input = { name: 'A', value: '1' };
    expect(await invoke('onepassword::secrets::put', input)).toEqual(
      refusedWith('SECRET_FORBIDDEN'),
    );
    holder = undefined;
    expect(await invoke('onepassword::secrets::put', input)).toEqual(
      refusedWith('SECRET_FORBIDDEN'),
    );
  });

  it('answers `secrets` after it restarted, and its old connection no more', async () => {
    const input = { name: 'A', value: '1' };
    await invoke('onepassword::secrets::put', input);
    holder = { id: 'c-new', name: 'secrets', namespace: 'default' };
    expect(await invoke('onepassword::secrets::put', input, 'c-new')).toHaveProperty('reference');
    expect(await invoke('onepassword::secrets::put', input)).toEqual(
      refusedWith('SECRET_FORBIDDEN'),
    );
  });

  it('says so when the engine cannot tell', async () => {
    engineDown = true;
    expect(await invoke('onepassword::secrets::put', { name: 'A', value: '1' })).toEqual(
      refusedWith('CALLER_LOOKUP_FAILED'),
    );
  });
});

it('refuses a wrong request without repeating it', async () => {
  const answer = await invoke('onepassword::secrets::put', { name: 7, value: 'sk-secret' });
  expect(answer).toEqual(refusedWith('REQUEST_INVALID'));
  expect(JSON.stringify(answer)).not.toContain('sk-secret');
});

it('hides the three functions that carry a value, and lets nobody observe them', () => {
  for (const verb of ['put', 'get', 'delete']) {
    expect(functions.get(`onepassword::secrets::${verb}`)?.options).toMatchObject({
      observable: false,
      metadata: { internal: true },
    });
  }
});

it('keeps payloads out of the traces, whatever the environment says', async () => {
  process.env.III_DISABLE_TRACE_PAYLOADS = '0';
  await import('../src/private.js');
  expect(process.env.III_DISABLE_TRACE_PAYLOADS).toBe('1');
});

it('listens to changes of its own configuration entry only', () => {
  expect(observed).toEqual([
    [
      expect.objectContaining({
        function_id: 'configuration::on-updated',
        filters: { 'input.id': { $eq: 'onepassword' } },
      }),
      'onepassword::on-config-change',
    ],
  ]);
});

it('uses a changed vault without a restart', async () => {
  op.vaults.push({ id: 'v2', title: 'second' });
  settings = { vault: ' second ' };
  await invoke('onepassword::on-config-change', {});
  expect(await invoke('onepassword::secrets::put', { name: 'A', value: '1' })).toEqual({
    reference: 'v2/i1',
  });
});

it('gives every function a description and both schemas', () => {
  for (const [id, { options }] of functions) {
    expect(options.description, id).toBeTruthy();
    expect(options.request_format, id).toMatchObject({ type: 'object' });
    expect(options.response_format, id).toMatchObject({ type: 'object' });
  }
});
