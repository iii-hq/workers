import { type Client, createClient, ItemCategory, ItemFieldType } from '@1password/sdk';
import { Limits, type Operation } from './limits.js';
import { problemOf, Refused } from './problems.js';
import { Slots } from './slots.js';
import { readToken, type Token } from './token.js';

/** On every item this worker makes. It reads and deletes no other. */
export const TAG = 'iii-secret';
const FIELD = 'password';
const NOTES =
  "Kept by iii's secrets worker. Change the value with secrets::set, and leave the title as it is: it is the secret's name.";

const READS_AT_ONCE = 4;
/**
 * `secrets` gives up after 8 s by default. A write that began after that would
 * leave an item nobody was told of, so what waited longer than this is not sent.
 */
export const START_WITHIN_MS = 4_000;
/** The SDK's calls cannot be cancelled. One this old no longer keeps others waiting. */
export const STUCK_AFTER_MS = 60_000;
/** The pauses before a write that met another change to the vault is tried again. */
const CONFLICT_PAUSES_MS = [250, 500];

/** The part of the SDK's client this worker uses. */
export interface OnePasswordClient {
  items: Pick<Client['items'], 'create' | 'delete' | 'get'>;
  vaults: Pick<Client['vaults'], 'list'>;
}
export type SignIn = (token: string) => Promise<OnePasswordClient>;

export const signInWithSdk =
  (version: string): SignIn =>
  (token) =>
    createClient({
      auth: token,
      integrationName: 'iii onepassword worker',
      integrationVersion: version,
    });

export interface StoredItem {
  title: string;
  tags: string[];
  value: string | undefined;
}

export interface StoreOptions {
  signIn: SignIn;
  token?: () => Token;
  now?: () => number;
}

/** One token's client, and what 1Password said about its limits. */
interface Session {
  tag: string;
  limits: Limits;
  client: Promise<OnePasswordClient> | undefined;
}

/** The client a call uses, for whoever has to give up on that call. */
interface InUse {
  session?: Session;
  client?: Promise<OnePasswordClient>;
}

/** The next call signs in again, unless that happened already. */
function forget({ session, client }: InUse): void {
  if (session && session.client === client) session.client = undefined;
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** 1Password as a service account: sign-in, limits, and one write at a time. */
export class Store {
  private readonly signIn: SignIn;
  private readonly now: () => number;
  readonly token: () => Token;
  private session: Session | undefined;
  private readonly slots: Record<Operation, Slots> = {
    read: new Slots(READS_AT_ONCE),
    // 1Password refuses writes to one vault at the same moment.
    write: new Slots(1),
  };

  constructor(options: StoreOptions) {
    this.signIn = options.signIn;
    this.token = options.token ?? readToken;
    this.now = options.now ?? Date.now;
  }

  vaults(startBy = this.startBy()): Promise<{ id: string; title: string }[]> {
    return this.run('read', startBy, async (client) =>
      (await client.vaults.list()).map(({ id, title }) => ({ id, title })),
    );
  }

  read(vaultId: string, itemId: string, startBy = this.startBy()): Promise<StoredItem> {
    return this.run('read', startBy, async (client) => {
      const { title, tags, fields } = await client.items.get(vaultId, itemId);
      return { title, tags, value: fields.find((field) => field.id === FIELD)?.value };
    });
  }

  /** Always a new item. Answers its id. */
  create(vaultId: string, title: string, value: string, startBy = this.startBy()): Promise<string> {
    return this.run('write', startBy, async (client) => {
      const item = await client.items.create({
        category: ItemCategory.Password,
        vaultId,
        title,
        tags: [TAG],
        notes: NOTES,
        fields: [{ id: FIELD, title: FIELD, fieldType: ItemFieldType.Concealed, value }],
      });
      return item.id;
    });
  }

  remove(vaultId: string, itemId: string, startBy = this.startBy()): Promise<void> {
    return this.run('write', startBy, (client) => client.items.delete(vaultId, itemId));
  }

  /** The latest moment a call that comes in now may still begin. */
  startBy(): number {
    return this.now() + START_WITHIN_MS;
  }

  private async run<T>(
    operation: Operation,
    startBy: number,
    work: (client: OnePasswordClient) => Promise<T>,
  ): Promise<T> {
    // Before the wait as well: a call that will be refused takes no place in the line.
    this.usable(operation);
    const release = await this.slots[operation].take(Math.max(0, startBy - this.now()));
    if (!release) throw new Refused('unreachable');
    const inUse: InUse = {};
    const stuck = setTimeout(() => {
      // A sign-in that never ends would hold up every later call too.
      forget(inUse);
      release();
    }, STUCK_AFTER_MS);
    try {
      for (const pause of [...CONFLICT_PAUSES_MS, undefined]) {
        try {
          return await this.attempt(operation, startBy, work, inUse);
        } catch (error) {
          const again = problemOf(error) === 'conflict' && pause !== undefined;
          if (!again || this.now() + pause > startBy) throw new Refused(problemOf(error));
          await sleep(pause);
        }
      }
      throw new Refused('conflict');
    } finally {
      clearTimeout(stuck);
      release();
    }
  }

  private async attempt<T>(
    operation: Operation,
    startBy: number,
    work: (client: OnePasswordClient) => Promise<T>,
    inUse: InUse,
  ): Promise<T> {
    // Read again for every try, so nothing waiting is sent with a token that was replaced.
    const { session, token } = this.usable(operation);
    let signedIn = false;
    try {
      session.client ??= this.signIn(token);
      Object.assign(inUse, { session, client: session.client });
      const client = await session.client;
      signedIn = true;
      if (this.now() > startBy) throw new Refused('unreachable');
      const answer = await work(client);
      session.limits.worked(operation);
      return answer;
    } catch (error) {
      const problem = problemOf(error);
      // The next call signs in again, with whatever token is there by then.
      if (!signedIn || problem === 'auth_failed') forget(inUse);
      if (problem === 'rate_limited') session.limits.refused(operation);
      throw error;
    }
  }

  private usable(operation: Operation): { session: Session; token: string } {
    const token = this.token();
    if ('problem' in token) throw new Refused(token.problem);
    if (this.session?.tag !== token.tag) {
      this.session = { tag: token.tag, limits: new Limits(this.now), client: undefined };
    }
    if (this.session.limits.blocked(operation)) throw new Refused('rate_limited');
    return { session: this.session, token: token.value };
  }
}
