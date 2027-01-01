import type { IIIClient } from 'iii-sdk';
import { z } from 'zod';
import { Backend } from './backend.js';
import { OnlyWorker } from './callers.js';
import { type Config, configSchema } from './config.js';
import { type ErrorReply, errorReply, problemOf, Refused } from './problems.js';
import type { Store } from './store.js';

const reference = z.string().describe("This worker's own id for the item.");
const secretName = z.string().min(1).describe("The secret's name.");
const refusal = z.object({ error: z.object({ code: z.string(), message: z.string() }) });

const putInput = z.object({ name: secretName, value: z.string() });
const itemInput = z.object({ name: secretName, reference });
const statusOutput = z.object({
  token: z.boolean().describe('A service account token is there and may be used.'),
  vault: z.boolean().describe('A vault is configured.'),
  reachable: z
    .boolean()
    .describe(
      '1Password answered, and the token sees that vault. Whether it may write there shows with the first secret.',
    ),
  reason: z.string().describe('"ok", or why it does not work.'),
  checked_at: z.string().optional().describe('When 1Password was last asked.'),
  next_check_at: z
    .string()
    .optional()
    .describe('Set when the answer is an old one: from then on 1Password may be asked again.'),
});

const jsonSchema = (schema: z.ZodType) => ({ ...z.toJSONSchema(schema), type: 'object' as const });

export async function registerOnePassword(iii: IIIClient, store: Store): Promise<void> {
  const namespace = process.env.III_NAMESPACE?.trim() || 'default';
  const configurationId = process.env.III_CONFIG_NAME?.trim() || 'onepassword';
  const call = <T>(function_id: string, payload: unknown) =>
    iii.call<unknown, T>({ function_id, payload, timeoutMs: 5_000 });

  let config: Config = configSchema.parse({});
  let reading: Promise<void> = Promise.resolve();
  /** One read at a time, so that of two quick changes the later one stays. */
  const readConfig = () => {
    const read = reading.then(async () => {
      const entry = await call<{ value: unknown }>('configuration::get', { id: configurationId });
      config = configSchema.parse(entry.value ?? {});
    });
    reading = read.catch(() => {});
    return read;
  };

  const backend = new Backend(store, () => config.vault);
  const secrets = new OnlyWorker(call, 'secrets', namespace);

  /** Answers `secrets` alone, and answers a failure as the reply it reads. */
  const forSecrets =
    <T, R>(schema: z.ZodType<T>, handle: (input: T, startBy: number) => Promise<R>) =>
    async (input: unknown): Promise<R | ErrorReply> => {
      const startBy = store.startBy();
      const invocation = iii.currentInvocation();
      try {
        // An observer's activation is a call of the engine's, made for whoever observes.
        if (invocation?.activation) throw new Refused('forbidden');
        await secrets.admit(invocation?.caller?.worker_id);
        const parsed = schema.safeParse(input);
        // zod's own error quotes the input, which holds the value.
        if (!parsed.success) throw new Refused('request_invalid');
        return await handle(parsed.data, startBy);
      } catch (error) {
        return errorReply(problemOf(error));
      }
    };
  const hidden = { observable: false, metadata: { internal: true } };

  // The settings first: a call that came in before them would find no vault.
  iii.registerFunction(
    'onepassword::on-config-change',
    async () => {
      await readConfig();
      return {};
    },
    {
      description: 'Read the settings again after a change.',
      metadata: { internal: true },
      request_format: { type: 'object', description: 'The change of a configuration entry.' },
      response_format: jsonSchema(z.object({})),
    },
  );

  const changes = iii.observe(
    {
      function_id: 'configuration::on-updated',
      filters: { 'input.id': { $eq: configurationId } },
      capture: ['input'],
    },
    'onepassword::on-config-change',
  );
  await changes.ready();
  await call('configuration::ensure', {
    id: configurationId,
    name: '1Password',
    description: 'The 1Password vault that keeps the values of the secrets worker.',
    schema: z.toJSONSchema(configSchema, { io: 'input' }),
    initial_value: configSchema.parse({}),
    metadata: { ui_form: 'onepassword' },
  });
  await readConfig();

  iii.registerFunction(
    'onepassword::secrets::put',
    forSecrets(putInput, (input, startBy) => backend.put(input, startBy)),
    {
      ...hidden,
      description: 'Keep a value as a new item. For the secrets worker alone.',
      request_format: jsonSchema(putInput),
      response_format: jsonSchema(z.union([z.object({ reference }), refusal])),
    },
  );
  iii.registerFunction(
    'onepassword::secrets::get',
    forSecrets(itemInput, (input, startBy) => backend.get(input, startBy)),
    {
      ...hidden,
      description: 'Read the value of an item. For the secrets worker alone.',
      request_format: jsonSchema(itemInput),
      response_format: jsonSchema(z.union([z.object({ value: z.string() }), refusal])),
    },
  );
  iii.registerFunction(
    'onepassword::secrets::delete',
    forSecrets(itemInput, (input) => backend.remove(input)),
    {
      ...hidden,
      description: 'Delete an item. For the secrets worker alone.',
      request_format: jsonSchema(itemInput),
      response_format: jsonSchema(z.union([z.object({ deleted: z.boolean() }), refusal])),
    },
  );
  iii.registerFunction('onepassword::status', () => backend.check(), {
    description:
      'Say whether this worker reaches its 1Password vault, and if not, why. Names no item and no value. checked_at says how old the answer is.',
    metadata: { title: 'Check 1Password' },
    request_format: jsonSchema(z.object({})),
    response_format: jsonSchema(statusOutput),
  });
}
