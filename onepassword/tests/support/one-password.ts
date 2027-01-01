// 1Password for tests: vaults and items in memory, behind the SDK's own calls.
import type { Item, ItemCreateParams, VaultOverview } from '@1password/sdk';
import type { OnePasswordClient, SignIn } from '../../src/store.js';

export class FakeOnePassword {
  vaults = [{ id: 'v1', title: 'iii secrets' }];
  readonly items = new Map<string, Item>();
  readonly calls: string[] = [];
  /** Tokens 1Password accepts. */
  tokens = new Set(['ops_good']);
  /** Thrown by the next calls of that name, one each. */
  readonly failures: Record<string, Error[]> = {};
  /** Awaited inside every call of that name. */
  readonly holds: Record<string, Promise<void>> = {};
  underWay = 0;
  mostAtOnce = 0;
  private made = 0;

  readonly signIn: SignIn = async (token) => {
    await this.happen('signIn');
    if (!this.tokens.has(token)) throw new Error('invalid service account token');
    return this.client(token);
  };

  fail(call: string, ...errors: Error[]): void {
    this.failures[call] = [...(this.failures[call] ?? []), ...errors];
  }

  add(id: string, vaultId: string, item: Partial<ItemCreateParams>): void {
    this.items.set(`${vaultId}/${id}`, {
      id,
      vaultId,
      title: 'mine',
      tags: [],
      fields: [],
      ...item,
    } as unknown as Item);
  }

  private client(token: string): OnePasswordClient {
    const as = async (call: string) => {
      if (!this.tokens.has(token)) throw new Error('you are not authenticated');
      await this.happen(call);
    };
    const at = (vaultId: string, itemId: string) => {
      const item = this.items.get(`${vaultId}/${itemId}`);
      if (!item) throw new Error('resource not found');
      return item;
    };
    return {
      items: {
        create: async (params) => {
          await as('create');
          this.made += 1;
          const id = `i${this.made}`;
          this.add(id, params.vaultId, params);
          return at(params.vaultId, id);
        },
        get: async (vaultId, itemId) => {
          await as('get');
          return at(vaultId, itemId);
        },
        delete: async (vaultId, itemId) => {
          await as('delete');
          at(vaultId, itemId);
          this.items.delete(`${vaultId}/${itemId}`);
        },
      },
      vaults: {
        list: async () => {
          await as('vaults');
          return this.vaults as unknown as VaultOverview[];
        },
      },
    };
  }

  private async happen(call: string): Promise<void> {
    this.calls.push(call);
    this.underWay += 1;
    this.mostAtOnce = Math.max(this.mostAtOnce, this.underWay);
    try {
      await (this.holds[call] ?? Promise.resolve());
      const failure = this.failures[call]?.shift();
      if (failure) throw failure;
    } finally {
      this.underWay -= 1;
    }
  }
}
