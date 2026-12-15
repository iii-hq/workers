import { z } from 'zod'
import type { DeclaredContainer } from './compose-api'
import { channelOf } from './model'

const report = z.object({
  checkedAt: z.iso.datetime({ offset: true }),
  packages: z
    .array(
      z.object({
        name: z.string().min(1),
        current: z.string().min(1),
        latest: z.string().nullable(),
        reason: z.string().trim().min(1).max(500),
      }),
    )
    .max(1000),
})

/** Informational only. Match all three fields so a changed pin or a newer
 * registry release never inherits an old explanation. */
export function updateReasons(input: unknown) {
  const parsed = report.safeParse(input)
  return (
    row: Pick<DeclaredContainer, 'name' | 'version' | 'resolved'>,
    target: string | null,
  ) => {
    if (!parsed.success || !target) return null
    const current = channelOf(row.version) ? row.resolved : row.version
    const matches = parsed.data.packages.filter(
      (item) =>
        item.name === row.name &&
        item.current === current &&
        item.latest === target,
    )
    return matches.length === 1
      ? { reason: matches[0].reason, checkedAt: parsed.data.checkedAt }
      : null
  }
}
