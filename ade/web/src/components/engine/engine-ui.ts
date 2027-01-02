import { useSyncExternalStore } from 'react'
import type { EngineChoice } from '@/lib/engines'

/**
 * Which engine surface is open, for every place that opens one: the header
 * popover, the phone menu's engine row, and the offline notices (the
 * engine selector must stay reachable while the engine is down).
 */
export interface EngineUiState {
  /** The engines dialog (the list on its own, outside the header). */
  list: boolean
  add: boolean
  remove: EngineChoice | null
  /** The engine whose "Trust this engine" was pressed, to confirm. */
  trust: EngineChoice | null
}

const CLOSED: EngineUiState = {
  list: false,
  add: false,
  remove: null,
  trust: null,
}
let state = CLOSED
const listeners = new Set<() => void>()

function set(patch: Partial<EngineUiState>) {
  state = { ...state, ...patch }
  for (const listener of [...listeners]) listener()
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
const snapshot = () => state

export function useEngineUi(): EngineUiState {
  return useSyncExternalStore(subscribe, snapshot, snapshot)
}

export const engineUi = {
  openList: () => set({ list: true }),
  closeList: () => set({ list: false }),
  openAdd: () => set({ add: true, list: false }),
  closeAdd: () => set({ add: false }),
  askRemove: (choice: EngineChoice) => set({ remove: choice }),
  closeRemove: () => set({ remove: null }),
  askTrust: (choice: EngineChoice) => set({ trust: choice }),
  closeTrust: () => set({ trust: null }),
  /** Test seam. */
  reset: () => set(CLOSED),
}

/** Whether any engine dialog is up (overlays step aside for it). */
export function engineDialogOpen(s: EngineUiState): boolean {
  return s.list || s.add || s.remove !== null || s.trust !== null
}
