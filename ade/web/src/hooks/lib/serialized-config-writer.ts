/**
 * Any server-held JSON object that is replaced wholesale on write — the
 * `console` configuration entry, the workspace layout document, …
 */
export type SerializedValue = Record<string, unknown>

export type ConfigTransform = (value: SerializedValue) => SerializedValue

/** Writes one queued change may take when `retryOn` keeps saying another
 *  writer got there first. */
const MAX_WRITE_ATTEMPTS = 3

interface PendingConfigWrite {
  revision: number
  transform: ConfigTransform
}

export interface SerializedConfigWriterOptions {
  readRemote: () => Promise<SerializedValue | null>
  /** `base` is the remote value `value` was computed from. */
  writeRemote: (value: SerializedValue, base: SerializedValue) => Promise<void>
  readCached: () => SerializedValue | null | undefined
  publish: (value: SerializedValue) => void
  cancelReads?: () => void
  /** A write failed and the cache still shows its optimistic value. */
  onCommitError?: () => void
  /** The write failed because another writer moved the document after it
   *  was read: read again and re-apply the same change. */
  retryOn?: (error: unknown) => boolean
}

/**
 * Serializes one document's read-modify-write cycle (the console
 * configuration entry, the workspace layout).
 *
 * Each queued transform reads again only after the previous write has
 * settled, so it rebases on the latest remote value. When an older write
 * completes, every newer optimistic transform is replayed before publishing
 * to the cache; an ACK can therefore never roll the UI back to its own older
 * snapshot.
 */
export class SerializedConfigWriter {
  private readonly pending: PendingConfigWrite[] = []
  private tail: Promise<boolean> = Promise.resolve(true)
  private optimistic: SerializedValue | undefined
  private known: SerializedValue | null = null
  private issuedRevision = 0
  private settledRevision = 0

  constructor(private readonly options: SerializedConfigWriterOptions) {}

  enqueue(
    transform: ConfigTransform,
    fallback: SerializedValue = {},
  ): SerializedValue {
    const cached = this.options.readCached()
    const base =
      this.pending.length > 0
        ? (this.optimistic ?? cached ?? fallback)
        : (cached ?? fallback)
    const optimistic = transform(base)
    const entry = {
      revision: ++this.issuedRevision,
      transform,
    }

    this.optimistic = optimistic
    this.pending.push(entry)
    this.options.cancelReads?.()
    this.tail = this.tail.then(() => this.commit(entry))
    return optimistic
  }

  /** Query reads crossing a local write keep the newest optimistic value. */
  async readForQuery(): Promise<SerializedValue | null> {
    const issuedAtStart = this.issuedRevision
    const settledAtStart = this.settledRevision
    const remote = await this.options.readRemote()
    const crossedLocalWrite =
      issuedAtStart !== this.issuedRevision ||
      settledAtStart !== this.settledRevision

    if (crossedLocalWrite || this.pending.length > 0) {
      return this.optimistic ?? this.options.readCached() ?? remote
    }
    this.known = remote
    return remote
  }

  /** The document as it was last read or stored, without any change that is
   *  not stored; `null` before that. */
  lastKnown(): SerializedValue | null {
    return this.known
  }

  /** Makes tests (and future explicit flush callers) wait for the queue. */
  async whenIdle(): Promise<void> {
    await this.tail
  }

  /** Whether the change queued last was stored, once it has been tried. */
  lastStored(): Promise<boolean> {
    return this.tail
  }

  private async commit(entry: PendingConfigWrite): Promise<boolean> {
    try {
      const committed = await this.write(entry.transform)

      this.removePending(entry.revision)
      this.settledRevision = entry.revision
      const visible = this.pending.reduce(
        (value, pending) => pending.transform(value),
        committed,
      )
      this.optimistic = visible

      // Queries from any observer sharing this document's query key may have started
      // while the write was in flight. Cancel them before publishing the
      // rebased optimistic value.
      this.options.cancelReads?.()
      this.options.publish(visible)
      return true
    } catch {
      this.removePending(entry.revision)
      this.settledRevision = entry.revision
      this.options.cancelReads?.()
      // A later queued write still fetches fresh remote state. Otherwise the
      // owner re-reads (`onCommitError`), or its next refresh reconciles the
      // optimistic cache.
      this.options.onCommitError?.()
      return false
    }
  }

  private async write(transform: ConfigTransform): Promise<SerializedValue> {
    for (let attempt = 1; ; attempt++) {
      const current = (await this.options.readRemote()) ?? {}
      this.known = current
      const committed = transform(current)
      try {
        await this.options.writeRemote(committed, current)
        this.known = committed
        return committed
      } catch (error) {
        if (attempt >= MAX_WRITE_ATTEMPTS || !this.options.retryOn?.(error)) {
          throw error
        }
      }
    }
  }

  private removePending(revision: number): void {
    const index = this.pending.findIndex((entry) => entry.revision === revision)
    if (index >= 0) this.pending.splice(index, 1)
  }
}
