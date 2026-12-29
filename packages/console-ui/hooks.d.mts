import type * as React from 'react'
import type { ExtensionIii, JsonValue, ObserveSource } from './index.js'

/**
 * Container-driven narrow state: attach `ref` to the pane root; `narrow`
 * is true while its width is below `below` (default 720). Measures
 * synchronously on attach, observes resizes, ignores zero widths.
 */
export declare function useContainerNarrow(options?: { below?: number }): {
  ref: (el: HTMLElement | null) => void
  narrow: boolean
}

/** `value`, settled: updates only after `ms` without a change (default 200). */
export declare function useDebounce<T>(value: T, ms?: number): T

export interface SplitDragOptions<S> {
  /** The separator moves along the horizontal axis (else vertical). */
  horizontal: boolean
  /** Capture the drag origin from the pointer-down; `null` refuses the drag. */
  begin(event: React.PointerEvent<HTMLElement>): S | null
  /** The pointer moved `delta` px along the axis since `begin`. */
  move(origin: S, delta: number): void
  /** An arrow key along the axis: -1 towards start, +1 towards end. */
  step(direction: -1 | 1, event: React.KeyboardEvent<HTMLElement>): void
}
export interface SplitDragHandlers {
  onPointerDown: React.PointerEventHandler<HTMLElement>
  onPointerMove: React.PointerEventHandler<HTMLElement>
  onPointerUp: React.PointerEventHandler<HTMLElement>
  onPointerCancel: React.PointerEventHandler<HTMLElement>
  onLostPointerCapture: React.PointerEventHandler<HTMLElement>
  onKeyDown: React.KeyboardEventHandler<HTMLElement>
}
/**
 * Pointer + keyboard resizer for a `role="separator"`: spread the handlers
 * on the handle, keep `aria-value*` yourself. Pointer capture makes the
 * drag survive leaving the handle; arrows step -1/+1 along the axis.
 */
export declare function useSplitDrag<S>(options: SplitDragOptions<S>): SplitDragHandlers

/** `useState` mirrored to localStorage as JSON, best effort. */
export declare function usePaneState<T>(
  key: string,
  initial: T,
): [T, (next: T | ((prev: T) => T)) => void]

export type CopyFlashState = 'idle' | 'copied' | 'failed'
/** Click-to-copy with a flash; `ms` is how long `copied`/`failed` stays up (default 1400). */
export declare function useCopyFlash(
  text: string,
  ms?: number,
): { state: CopyFlashState; copy: () => void }

export interface WorkerLiveOptions<T> {
  iii: ExtensionIii
  /**
   * Functions whose calls re-run `fetch` (calls during a read are remembered,
   * and one read follows it), each observed with the target
   * `${handlerId}::${browserId}`. An object form carries `args` (for a
   * function that takes them) and `filters`:
   * `{ function_id: 'state::on-changed', filters: { 'input.scope': { $eq: 'orders' } } }`.
   */
  sources: readonly (string | ObserveSource)[]
  fetch: () => Promise<T>
  /** @deprecated Ignored: without observers the data is re-read on tab focus, never on a timer. */
  pollMs?: number
  /** Tab-scoped handler id, e.g. `iii::<worker>-ui::events`; the host appends `::<browserId>`. */
  handlerId: string
  /**
   * Keeps the last answer in this tab's memory, so the next visit shows it at
   * once (`fresh: false`) while it reads again. Name the read and everything
   * its answer depends on: `['orders::list', { shop, status }]`. Reads with
   * the same key share an answer; a changed key reads again by itself.
   *
   * Leave it out for secrets, sign-in links and codes, and a running
   * sign-in's state: nothing is kept then. With it, disable what acts on the
   * data until `fresh`.
   */
  remember?: readonly JsonValue[]
  /**
   * Puts what an event tells into `data` without a read, for events that carry
   * the changed row. Return the new data, never `data` changed in place, or
   * undefined whenever you are not sure (a filter, a page of a longer list,
   * counts beside it): it is read again then. An event can be given twice and
   * out of order (also to the answer of a read that was on its way): compare
   * the row's own number or time.
   */
  onEvent?: (data: T, event: unknown) => T | undefined
}
export interface WorkerLive<T> {
  data: T | null
  loading: boolean
  error: string | null
  /** True while updates arrive through the observers. */
  live: boolean
  refresh: () => void
  /**
   * True once this page has read `data` itself, under the key it has now. It
   * stays true while it reads again, and when that read reaches nobody. False
   * once a read was refused or failed, until one is answered; also
   * without data, while `data` comes from the tab's memory, and after an event
   * in a background tab until it was read again: say so on the page
   * (`loading`: updating; not `loading`: it could not be updated).
   */
  fresh: boolean
  /** When `data` was read, in epoch milliseconds; null without data. */
  readAt: number | null
}
/** `fetch` once, and again after observed calls, one read at a time; without observers, re-read on tab focus. */
export declare function useWorkerLive<T>(options: WorkerLiveOptions<T>): WorkerLive<T>

/** Subscribe to the console's date and clock choices. Older hosts return System. */
export declare function useDateTimeFormat(): import('./format.mjs').DateTimePreferences
