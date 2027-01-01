import type { EngineKind } from './engines'

/*
 * The kinds of machine a person can say an engine runs on, with T3 Code's
 * names for them (`packages/contracts/src/environment.ts` and
 * `apps/web/src/components/EnvironmentMachineIcon.tsx`).
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
export const MACHINE_KINDS = [
  'server',
  'cloud',
  'linux',
  'desktop',
  'laptop',
  'mac-mini',
  'mac-studio',
] as const

export type MachineKind = (typeof MACHINE_KINDS)[number]

export const MACHINE_KIND_LABEL: Record<MachineKind, string> = {
  server: 'Server',
  cloud: 'Cloud VM',
  linux: 'Linux/WSL',
  desktop: 'Desktop',
  laptop: 'Laptop',
  'mac-mini': 'Mini PC',
  'mac-studio': 'Workstation',
}

export function isMachineKind(value: unknown): value is MachineKind {
  return MACHINE_KINDS.some((kind) => kind === value)
}

/** What the address alone says about the machine. */
export function detectedMachine(kind: EngineKind): MachineKind {
  return kind === 'local' ? 'desktop' : kind === 'cloud' ? 'cloud' : 'server'
}
