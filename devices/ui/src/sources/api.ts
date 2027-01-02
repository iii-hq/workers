import type { ExtensionIii } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import type { Offer, SourceKind } from '@iii-workers/device-ui'
import type { Entry } from './settings'

export interface Checked {
  ok: boolean
  why?: string
  platforms?: Offer[]
}

export interface Account {
  signed_in_as: string
  accounts: { name: string; projects: { id: string; name: string }[] }[]
}

/** What only the settings ask: connections as they are in the window, not saved yet. */
export class SettingsApi {
  constructor(private readonly iii: ExtensionIii) {}

  private call = async <T>(name: string, payload: Record<string, unknown>) =>
    unwrapEnvelope(await this.iii.call<unknown>(`devices::${name}`, payload, { timeoutMs: 120_000 })) as T

  /** Whether a machine can be reached, and what it has. Installs nothing there. */
  check = (kind: SourceKind, entry: Entry) => this.call<Checked>('sources::test', { [kind]: entry })
  /** A saved source. */
  test = (source: string) => this.call<Checked>('sources::test', { source })
  account = (entry: Entry) => this.call<Account>('expo::account', { token: entry.token })
}
