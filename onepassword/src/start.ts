import { registerWorker } from 'iii-sdk';
import { type SignIn, Store } from './store.js';
import { registerOnePassword } from './worker.js';

export async function start(signIn: SignIn): Promise<void> {
  const iii = registerWorker(process.env.III_URL ?? process.env.III_ENGINE_URL, {
    workerName: 'onepassword',
    workerDescription: 'Keeps the values of the secrets worker in a 1Password vault.',
    // 1Password's SDK uses fetch: without this, each of its requests would be a
    // span with the full address, and would carry iii's trace headers to 1Password.
    otel: { fetchInstrumentationEnabled: false },
  });
  const stop = () => {
    void iii.shutdown().finally(() => process.exit(0));
  };
  process.once('SIGINT', stop);
  process.once('SIGTERM', stop);
  await registerOnePassword(iii, new Store({ signIn }));
  console.log('onepassword worker connected');
}
