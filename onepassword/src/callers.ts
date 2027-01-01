// These functions hand out secrets, so they answer the secrets worker alone.
// The engine stamps each call with the connection it came from, and says which
// connection holds a worker's name in this namespace.
import { Refused } from './problems.js';

export type EngineCall = <T>(functionId: string, payload: unknown) => Promise<T>;

/** A worker that restarts takes its name while the engine still removes its old connection. */
const ASK_AGAIN_AFTER_MS = 50;

interface WorkerInfo {
  worker?: { id?: string; name?: string; namespace?: string | null };
}

export class OnlyWorker {
  private known: string | undefined;

  constructor(
    private readonly call: EngineCall,
    private readonly name: string,
    private readonly namespace: string,
  ) {}

  /** Refuses every connection but the named worker's. */
  async admit(connection: string | undefined): Promise<void> {
    if (!connection) throw new Refused('forbidden');
    if (connection === this.known) return;
    let holder = await this.holder();
    if (holder !== undefined && holder !== connection) {
      await new Promise((resolve) => setTimeout(resolve, ASK_AGAIN_AFTER_MS));
      holder = await this.holder();
    }
    this.known = holder;
    if (holder !== connection) throw new Refused('forbidden');
  }

  private async holder(): Promise<string | undefined> {
    try {
      const { worker } = await this.call<WorkerInfo>('engine::workers::info', {
        name: this.name,
        namespace: this.namespace,
      });
      const here = (worker?.namespace ?? this.namespace) === this.namespace;
      return here && worker?.name === this.name ? worker.id : undefined;
    } catch (error) {
      const code = (error as { code?: unknown } | null)?.code;
      if (typeof code === 'string' && code.toUpperCase() === 'NOT_FOUND') return undefined;
      throw new Refused('caller_unknown');
    }
  }
}
