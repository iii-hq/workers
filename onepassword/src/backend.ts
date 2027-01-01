// What `secrets` asks of a worker that keeps its values (secrets/README.md,
// "Worker backends"), over a 1Password vault.
import { type Problem, problemOf, Refused } from './problems.js';
import { STUCK_AFTER_MS, type Store, TAG } from './store.js';

/** `<vault id>/<item id>`. 1Password gives no id twice, so a reference is never reused. */
const REFERENCE = /^([A-Za-z0-9]+)\/([A-Za-z0-9]+)$/;

/** How long a vault found by name is remembered, so that a write does not list vaults. */
const VAULT_REMEMBERED_MS = 10 * 60_000;
/** How long "ok" lasts. Any call for a secret that succeeds renews it for free. */
export const OK_LASTS_MS = 10 * 60_000;
/** How soon 1Password is looked at again after it did not work. */
export const LOOK_AGAIN_MS = 60_000;
/** How long a status waits for 1Password. The SDK's calls cannot be cancelled, and some never end. */
export const LOOK_WITHIN_MS = 10_000;
/**
 * Each look for a status is one of the requests 1Password allows the account in
 * a day. A status looks at most this often at once, and one more time every
 * five minutes, about 300 a day.
 */
export const LOOKS_AT_ONCE = 20;
export const ONE_MORE_LOOK_MS = 5 * 60_000;

export type StatusReason = 'ok' | Problem;
export interface Status {
  token: boolean;
  vault: boolean;
  reachable: boolean;
  reason: StatusReason;
  /** When 1Password was last asked; absent when it was not. */
  checked_at?: string;
  /** Set when no look was left: from then on 1Password may be asked again. */
  next_check_at?: string;
}

interface Remembered<T> {
  for: string;
  at: number;
  value: T;
}

export class Backend {
  private vault: Remembered<string> | undefined;
  private status: Remembered<Promise<StatusReason>> | undefined;
  private looks = { left: LOOKS_AT_ONCE, since: 0 };

  constructor(
    private readonly store: Store,
    /** The `vault` setting as it is now. */
    private readonly wanted: () => string,
    private readonly now: () => number = Date.now,
  ) {}

  /** `startBy`: when the caller will have stopped waiting for the answer. */
  async put(
    { name, value }: { name: string; value: string },
    startBy = this.store.startBy(),
  ): Promise<{ reference: string }> {
    const key = this.key();
    const vaultId = await this.vaultId(startBy);
    const itemId = await this.noticing(
      key,
      this.store.create(vaultId, name, value, startBy),
      'vault_not_found',
    );
    return { reference: `${vaultId}/${itemId}` };
  }

  async get(
    { name, reference }: { name: string; reference: string },
    startBy = this.store.startBy(),
  ): Promise<{ value: string }> {
    const { item } = await this.own(name, reference, startBy);
    if (item.value === undefined) throw new Refused('value_missing');
    return { value: item.value };
  }

  async remove(input: { name: string; reference: string }): Promise<{ deleted: boolean }> {
    // `secrets` asks once and waits for no answer, and a late delete does no
    // harm, while one that is given up leaves the old value in the vault.
    const startBy = this.now() + STUCK_AFTER_MS;
    try {
      const key = this.key();
      const { vaultId, itemId } = await this.own(input.name, input.reference, startBy);
      await this.noticing(key, this.store.remove(vaultId, itemId, startBy));
      return { deleted: true };
    } catch (error) {
      if (problemOf(error) === 'not_found') return { deleted: false };
      throw error;
    }
  }

  async check(): Promise<Status> {
    const token = this.store.token();
    const vault = this.wanted() !== '';
    if ('problem' in token) {
      return { token: false, vault, reachable: false, reason: token.problem };
    }
    if (!vault) return { token: true, vault, reachable: false, reason: 'vault_not_set' };
    const key = this.key();
    let known = this.status?.for === key ? this.status : undefined;
    const lasts = known && (await known.value) === 'ok' ? OK_LASTS_MS : LOOK_AGAIN_MS;
    // Somebody who asked at the same moment may have looked meanwhile.
    if (this.status?.for === key) known = this.status;
    let next_check_at: string | undefined;
    if (!known || this.now() - known.at >= lasts) {
      if (this.mayLook()) {
        known = { for: key, at: this.now(), value: this.look() };
        this.status = known;
      } else next_check_at = new Date(this.looks.since + ONE_MORE_LOOK_MS).toISOString();
    }
    // Asked about a new token or vault, and no look is left for it.
    if (!known) {
      return { token: true, vault, reachable: false, reason: 'unreachable', next_check_at };
    }
    const { at, value } = known;
    const reason = await value;
    const checked_at = new Date(at).toISOString();
    return {
      token: true,
      vault,
      reachable: reason === 'ok',
      reason,
      checked_at,
      ...(next_check_at && { next_check_at }),
    };
  }

  private mayLook(): boolean {
    const now = this.now();
    const more = Math.floor((now - this.looks.since) / ONE_MORE_LOOK_MS);
    if (this.looks.left + more >= LOOKS_AT_ONCE) this.looks = { left: LOOKS_AT_ONCE, since: now };
    else {
      this.looks.left += more;
      this.looks.since += more * ONE_MORE_LOOK_MS;
    }
    if (this.looks.left === 0) return false;
    this.looks.left -= 1;
    return true;
  }

  private async look(): Promise<StatusReason> {
    let timer: NodeJS.Timeout | undefined;
    const tooLate = new Promise<StatusReason>((resolve) => {
      timer = setTimeout(() => resolve('unreachable'), LOOK_WITHIN_MS);
    });
    const found = this.findVault(this.store.startBy()).then((): StatusReason => 'ok', problemOf);
    try {
      return await Promise.race([found, tooLate]);
    } finally {
      clearTimeout(timer);
    }
  }

  /** The item at `reference`, if it is in the configured vault and was made for `name`. */
  private async own(name: string, reference: string, startBy: number) {
    const [, vaultId, itemId] = REFERENCE.exec(reference) ?? [];
    if (!vaultId || !itemId) throw new Refused('reference_invalid');
    const key = this.key();
    // Without this, a reference could reach any vault the service account sees.
    if (vaultId !== (await this.vaultId(startBy))) throw new Refused('reference_invalid');
    const item = await this.noticing(key, this.store.read(vaultId, itemId, startBy));
    if (!item.tags.includes(TAG) || item.title !== name) throw new Refused('other_item');
    return { vaultId, itemId, item };
  }

  private async vaultId(startBy: number): Promise<string> {
    const wanted = this.wanted();
    if (wanted === '') throw new Refused('vault_not_set');
    const key = this.key();
    if (this.vault?.for === key && this.now() - this.vault.at < VAULT_REMEMBERED_MS) {
      return this.vault.value;
    }
    return this.noticing(key, this.findVault(startBy), 'vault_not_found');
  }

  private async findVault(startBy: number): Promise<string> {
    const wanted = this.wanted();
    const key = this.key();
    this.vault = undefined;
    const vaults = await this.store.vaults(startBy);
    const named = vaults.filter(({ title }) => title === wanted);
    const found = vaults.find(({ id }) => id === wanted) ?? named[0];
    if (!found) throw new Refused('vault_not_found');
    if (found.id !== wanted && named.length > 1) throw new Refused('vault_ambiguous');
    this.vault = { for: key, at: this.now(), value: found.id };
    return found.id;
  }

  /**
   * What a call for a secret says about 1Password is the status, for free. A
   * refusal also makes the remembered vault wrong. `missing` is what "not
   * found" means for this call. `key` is the token and vault it began with: it
   * says nothing about others that were set meanwhile.
   */
  private async noticing<T>(
    key: string,
    answer: Promise<T>,
    missing: Problem = 'not_found',
  ): Promise<T> {
    const forgetVault = () => {
      if (this.vault?.for === key) this.vault = undefined;
    };
    try {
      const found = await answer;
      this.learned(key, 'ok');
      return found;
    } catch (error) {
      const problem = problemOf(error);
      if (['auth_failed', 'permission_denied', 'rate_limited'].includes(problem)) {
        forgetVault();
        this.learned(key, problem);
      }
      if (problem === 'not_found' && missing === 'vault_not_found') forgetVault();
      throw new Refused(problem === 'not_found' ? missing : problem);
    }
  }

  private learned(key: string, reason: StatusReason): void {
    if (key !== this.key()) return;
    this.status = { for: key, at: this.now(), value: Promise.resolve(reason) };
  }

  private key(): string {
    const token = this.store.token();
    return JSON.stringify(['tag' in token ? token.tag : '', this.wanted()]);
  }
}
