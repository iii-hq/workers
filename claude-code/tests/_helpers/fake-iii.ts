import { vi } from 'vitest';
import type {
  AddedHook,
  Call,
  IIIClient,
  MatchHook,
  Observed,
  Observer,
  RemovedHook,
} from 'iii-sdk';

export type CallRecord = {
  function_id: string;
  namespace?: string;
  payload: Record<string, unknown>;
  action?: { type: string };
  metadata?: unknown;
};

/** One call iii's delivery made to an observer's target. */
export type Delivery = {
  observer_id: string;
  function_id: string;
  target: string;
  /** The `Observed` envelope; a feed frame is its `output`. */
  payload: Observed;
};

type Hooks = { added?: AddedHook; removed?: RemovedHook; match?: MatchHook };

type Hosted = {
  handler: (payload: unknown) => unknown;
  options: Record<string, unknown>;
};

export type ObserveOptions = {
  id?: string;
  /** The observer's target; defaults to `feedTarget(functionId)`. */
  target?: string;
  /** Raw args; defaults to `{ session_id }`. */
  args?: Record<string, unknown>;
  /** The call fields the target receives; defaults to `['output']`, what a feed consumer asks for. */
  capture?: Observer['capture'];
};

export type FakeIii = {
  iii: IIIClient;
  /** Every call the worker made, in order (its own feed calls included). */
  calls: CallRecord[];
  state: Map<string, unknown>;
  registered: Map<string, (payload: unknown) => Promise<unknown>>;
  /** Functions the worker registered, with their options. */
  functions: Map<string, Hosted>;
  /** What the worker observed: `iii.observe(source, target, options)`. */
  observed: Array<{ source: unknown; target: unknown; options?: unknown }>;
  /** Ids of the observers the worker disposed (`handle.dispose()`). */
  disposed: string[];
  /** Add an observer of one of the worker's functions the way the engine would; rejects with the hook's error. */
  observeFeed: (functionId: string, session_id: string, opts?: ObserveOptions) => Promise<string>;
  /** Remove an observer the way `dispose()` would. */
  unobserve: (id: string) => Promise<void>;
  /** The active observers of one of the worker's functions. */
  observersOf: (functionId: string) => Observer[];
  /** The target `observeFeed` uses when none is given. */
  feedTarget: (functionId: string) => string;
  /** Every delivery iii made, in order. */
  deliveries: Delivery[];
  /** Frames one feed delivered to its default observer target, in order. */
  feedFrames: (functionId: string) => Array<Record<string, unknown>>;
  /** A session's transcript as session-manager holds it now (appends + updates applied). */
  sessionMessages: (sessionId?: string) => Array<Record<string, unknown>>;
};

/**
 * In-memory stand-in for the engine bus: `state::get/set/list` backed by a
 * Map keyed `${scope}/${key}`, every call recorded (with its action and
 * metadata), `registerFunction` captured so tests can invoke handlers at the
 * same unknown boundary the engine uses, and observers of the worker's own
 * functions modelled as iii does: `onObserverAdded` runs before an observer is
 * active, `onObservationMatch` picks the observers of each call, and iii's
 * delivery hands each matched target the `Observed` envelope of the call,
 * carrying the fields the observer's `capture` names (the handler's return
 * value at `output`), as the 0.26 engine does.
 */
export function fakeIii(): FakeIii {
  const calls: CallRecord[] = [];
  const state = new Map<string, unknown>();
  const registered = new Map<string, (payload: unknown) => Promise<unknown>>();
  const functions = new Map<string, Hosted>();
  const hooks = new Map<string, Hooks>();
  const active = new Map<string, Observer[]>();
  const observed: FakeIii['observed'] = [];
  const disposed: string[] = [];
  const deliveries: Delivery[] = [];
  let nextObserver = 0;
  let nextEntry = 0;
  const transcripts = new Map<
    string,
    Array<{ entry_id: string; revision: number; message: Record<string, unknown> }>
  >();
  let nextActivation = 0;

  // The envelope iii delivers: the call's fields the observer's capture names;
  // a field the call does not have is omitted, never `null`.
  const observedEnvelope = (
    obs: Observer,
    functionId: string,
    input: unknown,
    output: unknown,
  ): Observed => {
    const n = ++nextActivation;
    const envelope: Observed = {
      observer_id: obs.id,
      activation_id: `activation-${n}`,
      function_id: functionId,
      namespace: 'default',
      invocation_id: `invocation-${n}`,
      status: 'success',
      started_at_ms: 0,
      duration_ms: 0,
    };
    if (obs.capture.includes('input')) envelope.input = structuredClone(input);
    if (obs.capture.includes('output') && output !== undefined)
      envelope.output = structuredClone(output);
    return envelope;
  };

  const hooksOf = (functionId: string): Hooks => {
    let entry = hooks.get(functionId);
    if (!entry) {
      entry = {};
      hooks.set(functionId, entry);
    }
    return entry;
  };
  const observersOf = (functionId: string) => active.get(functionId) ?? [];
  const asKeys = (key: string | readonly string[]) => (typeof key === 'string' ? [key] : [...key]);

  const matching = (functionId: string, call: Partial<Call>): Observer[] => {
    const match = hooks.get(functionId)?.match;
    const all = observersOf(functionId);
    if (!match) return all;
    if (typeof match === 'function') return all.filter((obs) => match(obs, call as Call));
    const keys = new Set(asKeys(match.call(call as Call)));
    return all.filter((obs) => asKeys(match.observer(obs)).some((k) => keys.has(k)));
  };

  const ref = (functionId: string) => {
    const fn = {
      id: functionId,
      onObserverAdded: (hook: AddedHook | null) => {
        hooksOf(functionId).added = hook ?? undefined;
        return fn;
      },
      onObserverRemoved: (hook: RemovedHook | null) => {
        hooksOf(functionId).removed = hook ?? undefined;
        return fn;
      },
      onObservationMatch: (hook: MatchHook | null) => {
        hooksOf(functionId).match = hook ?? undefined;
        return fn;
      },
      onObservationDeliver: () => fn,
      observers: () => observersOf(functionId),
      isObserved: (call?: Partial<Call>) =>
        call === undefined
          ? observersOf(functionId).length > 0
          : matching(functionId, call).length > 0,
      unregister: () => {
        functions.delete(functionId);
      },
    };
    return fn;
  };

  const iii = {
    call: async (req: {
      function_id: string;
      namespace?: string;
      payload: Record<string, unknown>;
      action?: { type: string };
      metadata?: unknown;
    }) => {
      // Clone like the wire would: the live bus serializes payloads, so
      // later caller-side mutation must not rewrite recorded calls.
      const payload = structuredClone(req.payload);
      const call: CallRecord = { function_id: req.function_id, payload };
      if (req.namespace !== undefined) call.namespace = req.namespace;
      if (req.action !== undefined) call.action = req.action;
      if (req.metadata !== undefined) call.metadata = structuredClone(req.metadata);
      calls.push(call);
      const hosted = functions.get(req.function_id);
      if (hosted?.options.private) {
        // The worker's own private function: run it, then iii delivers its
        // return value to the observers that match the call.
        const output = (await hosted.handler(payload)) as Record<string, unknown>;
        const delivered: Partial<Call> = { function_id: req.function_id, input: payload, output };
        for (const obs of matching(req.function_id, delivered)) {
          deliveries.push({
            observer_id: obs.id,
            function_id: req.function_id,
            target: obs.target,
            payload: observedEnvelope(obs, req.function_id, payload, output),
          });
        }
        return req.action?.type === 'void' ? undefined : output;
      }
      const { scope, key, value } = payload as { scope?: string; key?: string; value?: unknown };
      if (req.function_id === 'configuration::ensure') {
        const entryKey = `configuration/${String(payload.id)}`;
        const prior = state.get(entryKey);
        const next = prior == null ? structuredClone(payload.initial_value) : prior;
        state.set(entryKey, next);
        return {
          action: prior == null ? 'seeded' : 'preserved',
          entry: { ...payload, value: next },
        };
      }
      if (req.function_id === 'configuration::get')
        return { value: state.get(`configuration/${String(payload.id)}`) ?? null };
      if (req.function_id === 'configuration::register')
        throw new Error('unexpected legacy configuration registration');
      if (req.function_id === 'state::set') {
        state.set(`${scope}/${key}`, value);
        return null;
      }
      if (req.function_id === 'state::get') return state.get(`${scope}/${key}`) ?? null;
      // session-manager, as far as a child session needs it: `ensure` creates
      // once and keeps the creation metadata, `get` answers `{ meta }` or null,
      // the live worker's response shapes.
      if (req.function_id === 'session::ensure') {
        const sessionKey = `session-manager/${String(payload.session_id)}`;
        const created = !state.has(sessionKey);
        if (created) {
          state.set(sessionKey, {
            session_id: payload.session_id,
            title: payload.title ?? '',
            metadata: payload.metadata ?? {},
          });
        }
        return { created, meta: state.get(sessionKey), session_id: payload.session_id };
      }
      // The transcript: `append` returns the entry id, `update-message`
      // replaces an entry's content (usage and time too), as session-manager does.
      if (req.function_id === 'session::append') {
        const sid = String(payload.session_id);
        const list = transcripts.get(sid) ?? [];
        // A caller-supplied id makes the append idempotent: a retry of a
        // write that already committed returns the existing entry.
        const supplied = typeof payload.entry_id === 'string' ? payload.entry_id : undefined;
        if (supplied && list.some((e) => e.entry_id === supplied)) {
          return { entry_id: supplied, timestamp: 0 };
        }
        const entry_id = supplied ?? `e-${++nextEntry}`;
        list.push({ entry_id, revision: 0, message: structuredClone(payload.message) as never });
        transcripts.set(sid, list);
        return { entry_id, timestamp: 0 };
      }
      if (req.function_id === 'session::update-message') {
        const entry = transcripts
          .get(String(payload.session_id))
          ?.find((e) => e.entry_id === payload.entry_id);
        if (!entry) throw new Error(`unknown entry ${String(payload.entry_id)}`);
        entry.message = {
          ...entry.message,
          content: structuredClone(payload.content),
          ...(payload.usage !== undefined ? { usage: structuredClone(payload.usage) } : {}),
          ...(payload.timestamp !== undefined ? { timestamp: payload.timestamp } : {}),
        };
        entry.revision += 1;
        return { updated: true, revision: entry.revision };
      }
      // Status lives on the session record; `list` filters on status and on
      // metadata equality, paged by an opaque cursor, as session-manager does.
      if (req.function_id === 'session::set-status') {
        const sessionKey = `session-manager/${String(payload.session_id)}`;
        const meta = state.get(sessionKey) as Record<string, unknown> | undefined;
        if (meta) {
          state.set(sessionKey, {
            ...meta,
            status: payload.status,
            ...(payload.reason ? { status_reason: payload.reason } : {}),
          });
        }
        return null;
      }
      if (req.function_id === 'session::list') {
        const wanted = (payload.metadata ?? {}) as Record<string, unknown>;
        const all = [...state.entries()]
          .filter(([k]) => k.startsWith('session-manager/'))
          .map(([, v]) => v as Record<string, unknown>)
          .filter((m) => payload.status == null || (m.status ?? 'idle') === payload.status)
          .filter((m) => {
            const md = (m.metadata ?? {}) as Record<string, unknown>;
            return Object.entries(wanted).every(([k, v]) => md[k] === v);
          });
        const start = typeof payload.cursor === 'string' ? Number(payload.cursor) : 0;
        const limit = typeof payload.limit === 'number' ? payload.limit : 50;
        const page = all.slice(start, start + limit);
        const next = start + limit < all.length ? String(start + limit) : null;
        return { sessions: page, next_cursor: next };
      }
      if (req.function_id === 'session::get') {
        const meta = state.get(`session-manager/${String(payload.session_id)}`);
        return meta ? { meta } : null;
      }
      // The iii context lives in the `iii-directory` worker, so a turn that
      // wants it asks the bus for it — these are the two calls it makes.
      if (req.function_id === 'directory::system-prompts::get') {
        return { name: payload.name, body: '# iii runtime\n\niii call engine::functions::list' };
      }
      if (req.function_id === 'directory::agents::get') {
        return {
          id: payload.id,
          system_prompt: 'You are an iii agent. Call the engine with iii_call.',
        };
      }
      if (req.function_id === 'directory::skills::index') {
        return { body: '# Skills index\n\n## shell\n\nRun commands.', workers_count: 1 };
      }
      if (req.function_id === 'state::list') {
        return [...state.entries()].filter(([k]) => k.startsWith(`${scope}/`)).map(([, v]) => v);
      }
      return null;
    },
    registerFunction: vi.fn(
      (
        fnId: string,
        handler: (payload: unknown) => Promise<unknown>,
        options: Record<string, unknown> = {},
      ) => {
        registered.set(fnId, handler);
        functions.set(fnId, { handler, options });
        return ref(fnId);
      },
    ),
    onObserverAdded: (functionId: string, hook: AddedHook | null) => {
      hooksOf(functionId).added = hook ?? undefined;
      return iii;
    },
    onObserverRemoved: (functionId: string, hook: RemovedHook | null) => {
      hooksOf(functionId).removed = hook ?? undefined;
      return iii;
    },
    onObservationMatch: (functionId: string, hook: MatchHook | null) => {
      hooksOf(functionId).match = hook ?? undefined;
      return iii;
    },
    observers: (functionId: string) => observersOf(functionId),
    isObserved: (functionId: string, call?: Partial<Call>) => ref(functionId).isObserved(call),
    observe: vi.fn((source: unknown, target: unknown, options?: unknown) => {
      observed.push(options === undefined ? { source, target } : { source, target, options });
      const id = `observer-${observed.length}`;
      return {
        id,
        state: 'pending',
        ready: async () => {},
        onStateChange: () => () => {},
        dispose: async () => {
          disposed.push(id);
        },
      };
    }),
  } as unknown as IIIClient;

  const feedTarget = (functionId: string) => `test::on::${functionId}`;

  const observeFeed = async (functionId: string, session_id: string, opts: ObserveOptions = {}) => {
    if (!functions.has(functionId)) throw new Error(`${functionId} is not registered`);
    const id = opts.id ?? `observer-${++nextObserver}`;
    const obs: Observer = {
      id,
      function_id: functionId,
      args: opts.args ?? { session_id },
      filters: {},
      target: opts.target ?? feedTarget(functionId),
      on: 'success',
      capture: opts.capture ?? ['output'],
      matches: () => true,
      accepted: async () => {},
      reject: () => {},
    };
    await hooks.get(functionId)?.added?.(obs);
    active.set(functionId, [...observersOf(functionId), obs]);
    return id;
  };

  const unobserve = async (id: string) => {
    for (const [functionId, list] of active) {
      const obs = list.find((o) => o.id === id);
      if (!obs) continue;
      active.set(
        functionId,
        list.filter((o) => o.id !== id),
      );
      await hooks.get(functionId)?.removed?.(obs);
    }
  };

  // A feed consumer reads the frame from the envelope's `output`.
  const feedFrames = (functionId: string) =>
    deliveries
      .filter((d) => d.target === feedTarget(functionId))
      .map((d) => d.payload.output as Record<string, unknown>);

  return {
    iii,
    calls,
    state,
    registered,
    functions,
    observed,
    disposed,
    observeFeed,
    unobserve,
    observersOf,
    feedTarget,
    deliveries,
    feedFrames,
    sessionMessages: (sessionId?: string) =>
      (sessionId === undefined
        ? [...transcripts.values()].flat()
        : (transcripts.get(sessionId) ?? [])
      ).map((e) => e.message),
  };
}
