/**
 * What the engine's machine uses now: a `system::snapshot`, and the samples
 * of `system::on-sample` on top of it.
 */

export interface MachineVolume {
  mount: string
  /** Bytes. `used + available` is what can be filled, as `df` counts it. */
  used: number
  available: number
}

export interface MachineLoad {
  /** Percent of all processors; null before the worker's second sample. */
  cpu: number | null
  threads: number
  /** Bytes. What the file cache gives back counts as free. */
  memory: { used: number; total: number } | null
  /** `/` first, when it is a disk of its own. */
  volumes: MachineVolume[]
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null
const number = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) ? value : null

/** The load in a `system::snapshot`; null when it says nothing of it. */
export function loadOf(snapshot: unknown): MachineLoad | null {
  if (!isObject(snapshot) || !isObject(snapshot.cpu)) return null
  const memory = isObject(snapshot.memory) ? snapshot.memory : {}
  const total = number(memory.total) ?? 0
  const used = number(memory.used)
  return {
    cpu: number(snapshot.cpu.usage),
    threads: number(snapshot.cpu.threads) ?? 0,
    memory: used !== null && total > 0 ? { used, total } : null,
    volumes: volumesOf(snapshot.volumes) ?? [],
  }
}

function volumesOf(value: unknown): MachineVolume[] | null {
  if (!Array.isArray(value)) return null
  return value.filter(isObject).flatMap(({ mount, used, available }) => {
    const [taken, left] = [number(used), number(available)]
    return typeof mount === 'string' && taken !== null && left !== null
      ? [{ mount, used: taken, available: left }]
      : []
  })
}

/** The time between samples, ms, as a sample of `system::on-sample` says it. */
export function intervalOf(event: unknown): number {
  return (isObject(event) && number(event.interval_ms)) || 0
}

/** Whether the worker could read the memory for this sample. */
export function hasMemory(event: unknown): boolean {
  return isObject(event) && isObject(event.values) && number(event.values.ram) !== null
}

/** `load` with a sample's figures; what the sample leaves out stays. */
export function withSample(load: MachineLoad, event: unknown): MachineLoad {
  const values = isObject(event) && isObject(event.values) ? event.values : {}
  const ram = number(values.ram)
  return {
    ...load,
    cpu: number(values.cpu) ?? load.cpu,
    memory:
      load.memory && ram !== null
        ? { ...load.memory, used: (load.memory.total * ram) / 100 }
        : load.memory,
    volumes: (isObject(event) && volumesOf(event.volumes)) || load.volumes,
  }
}

/** Decimal units, as disks are sold and the System page counts. */
export function byteSize(bytes: number): string {
  const units = ['B', 'kB', 'MB', 'GB', 'TB']
  let value = Math.max(0, bytes)
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit += 1
  }
  return `${value.toFixed(unit > 0 && value < 10 ? 1 : 0)} ${units[unit]}`
}

/** Percent of a volume used. */
export function usedShare({ used, available }: MachineVolume): number {
  const room = used + available
  return room > 0 ? Math.round((used / room) * 100) : 0
}

/**
 * Work fails on a full disk, so little space stands out. Memory and
 * processors that are well used are no fault, and keep their colour.
 */
export function isNearlyFull({ used, available }: MachineVolume): boolean {
  return available < Math.min(5e9, (used + available) / 20)
}
