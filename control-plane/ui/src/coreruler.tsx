import { coreFills } from './cores'

/** One ruler for CPU (`CoreRuler`): a column per core of the machine. The number beside it says the same. */
export function CoreRuler({ cores, cpuCount, perCore, size = 'sm', warn }: { cores: number | null; cpuCount: number | null; perCore?: readonly number[] | null; size?: 'sm' | 'md' | 'lg'; /** Every column in amber, or only the full ones. */ warn?: boolean | 'hot' }) {
  if (!cpuCount) return null
  return (
    <span className={`cp-fs-cores is-${size} ${cpuCount > 12 ? 'is-thin' : ''} ${warn === true ? 'is-warn' : ''}`} aria-hidden="true">
      {coreFills(cores, cpuCount, perCore).map((f, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a core is its place
        <i key={i} className={warn === 'hot' && f >= 0.8 ? 'is-hot' : undefined} style={{ ['--f' as string]: `${Math.round(f * 100)}%` }} />
      ))}
    </span>
  )
}
