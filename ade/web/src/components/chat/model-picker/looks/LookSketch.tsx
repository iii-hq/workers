import type { PickerLookId } from '@/lib/model-picker-look'

const ROWS = [14, 24, 34, 44]

/** A look in a few strokes, for choosing one. */
export function LookSketch({ look }: { look: PickerLookId }) {
  return (
    <svg
      viewBox="0 0 96 56"
      aria-hidden="true"
      className="h-14 w-24 rounded-sm bg-popover ring-1 ring-popover-edge"
      fill="currentColor"
    >
      {look === 'iii' ? (
        <>
          {ROWS.map((y, row) => (
            <g key={y} opacity={0.35}>
              {row === 2 ? null : (
                <rect x="8" y={y} width="15" height="2.5" rx="1" />
              )}
              {row === 0 ? null : (
                <rect x="36" y={y} width="18" height="2.5" rx="1" />
              )}
              {row === 1 ? null : (
                <rect x="72" y={y} width="14" height="2.5" rx="1" />
              )}
            </g>
          ))}
          <rect x="8" y="34" width="15" height="2.5" rx="1" />
          <rect x="36" y="14" width="18" height="2.5" rx="1" />
          <rect x="72" y="24" width="14" height="2.5" rx="1" />
          <path
            d="M25 35.25H28Q30 35.25 30 33.25V17.250Q30 15.250 32 15.250H34M56 15.250H64Q66 15.250 66 17.250V23.250Q66 25.250 68 25.250H70"
            fill="none"
            stroke="currentColor"
            strokeOpacity={0.6}
          />
        </>
      ) : (
        <>
          <path
            d="M14.500 0V56M66.500 0V56M14.500 9.500H96"
            stroke="currentColor"
            strokeOpacity={0.18}
          />
          {ROWS.map((y) => (
            <g key={y} opacity={0.35}>
              <rect x="5" y={y - 1} width="5" height="5" rx="1" />
              <rect x="20" y={y} width="24" height="2.5" rx="1" />
              <rect x="71" y={y} width="14" height="2.5" rx="1" />
            </g>
          ))}
          <path
            d="M57 15.250L58.500 16.750L61.500 13.500M88 25.250L89.500 26.750L92.500 23.500"
            fill="none"
            stroke="currentColor"
          />
          <rect x="12.500" y="32.500" width="1.500" height="5" rx=".75" />
        </>
      )}
    </svg>
  )
}
