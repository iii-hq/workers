/**
 * CPU is said in cores, everywhere (D102): "x.x of n cores" in the strip,
 * "x.x" in folds and rows, "1 core" when it is a whole one. The two readings
 * come in two scales, a process in percent of one core and the machine in
 * percent of all of them: this is the only place that turns them into cores.
 */

/** A process or a sum of them: 100% is one core. */
export function coresOf(cpuPercent: number | null | undefined): number | null {
  return cpuPercent == null ? null : cpuPercent / 100
}

/** The whole machine: 100% is every core. */
export function machineCores(cpuPercent: number | null | undefined, cpuCount: number | null | undefined): number | null {
  return cpuPercent == null || !cpuCount ? null : (cpuPercent * cpuCount) / 100
}

export function coresWord(cores: number): string {
  const text = cores.toFixed(1)
  const whole = Math.round(cores)
  if (whole < 1 || text !== whole.toFixed(1)) return text
  return whole === 1 ? '1 core' : `${whole} cores`
}

/** The same with its unit, where nothing beside it says it: "1.4 cores", "1 core". */
export function coresText(cores: number): string {
  const word = coresWord(cores)
  return word.includes('core') ? word : `${word} cores`
}

/** The ruler never draws more columns than this: past it a column stands for several cores. */
const MAX_COLUMNS = 32

/**
 * How full each column is (0..1), one column per core. `perCore` is each
 * core's own load in percent; with only the total known they fill from the left.
 */
export function coreFills(cores: number | null, cpuCount: number, perCore?: readonly number[] | null): number[] {
  const columns = Math.min(MAX_COLUMNS, Math.max(1, cpuCount))
  if (perCore && perCore.length === columns) return perCore.map((p) => clamp(p / 100))
  const each = cpuCount / columns
  return Array.from({ length: columns }, (_, i) => clamp((cores ?? 0) / each - i))
}

const clamp = (n: number) => Math.max(0, Math.min(1, n))

/** Wide columns while they are few; thin ones keep a big machine's ruler inside its cell. */
export function rulerWidth(cpuCount: number): number {
  const columns = Math.min(MAX_COLUMNS, Math.max(1, cpuCount))
  return columns <= 12 ? columns * 6 - 2 : columns * 3 - 1
}
