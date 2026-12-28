// 1Password limits a service account's reads and its writes per hour, and both
// together per day. The SDK does not say when a limit ends, and asking again
// only fails again, so after a refusal calls of that kind are refused here for
// a minute, and twice as long after each further one, up to an hour.

export type Operation = 'read' | 'write';

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;

export class Limits {
  private readonly pauses: Partial<Record<Operation, { until: number; length: number }>> = {};

  constructor(private readonly now: () => number) {}

  blocked(operation: Operation): boolean {
    return this.now() < (this.pauses[operation]?.until ?? 0);
  }

  refused(operation: Operation): void {
    // Several calls under way are refused together: that counts once.
    if (this.blocked(operation)) return;
    const length = Math.min((this.pauses[operation]?.length ?? MINUTE / 2) * 2, HOUR);
    this.pauses[operation] = { until: this.now() + length, length };
  }

  worked(operation: Operation): void {
    if (!this.blocked(operation)) delete this.pauses[operation];
  }
}
