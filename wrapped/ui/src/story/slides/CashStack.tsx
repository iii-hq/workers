// After T3 Code's `slides.tsx`: see NOTICE.

export const BILL_ART = {
  paperLight: '#DCF2E4',
  paperMid: '#C3E5D0',
  paperDark: '#9ECBAE',
  leafLight: '#C7E6D3',
  leafMid: '#A5D2B8',
  leafShade: '#86BA9D',
  line: '#134E38',
  ink: '#0B402D',
  sealFill: '#0D4833',
  sealInk: '#ECFAF2',
  bandTop: '#F8EBC9',
  bandFront: '#E4CF9D',
  bandFrontShade: '#D2B87F',
  bandEdge: '#B89A58',
  bandShadow: 'rgba(5,30,21,.28)',
  restPaperLight: '#6E8B80',
  restPaperMid: '#59756B',
  restPaperDark: '#455E55',
  restLeafLight: '#5B766C',
  restLeafMid: '#496259',
  restLeafShade: '#3B524A',
  restLine: '#182D26',
  restInk: '#D9EBE4',
  restSealFill: '#203830',
} as const

export const BILL_JITTER = [0, 0.7, -0.5, 0.4, -0.8, 0.6, -0.3, 0.5, -0.6, 0.3] as const

/** A crisp, proportion-true stack of engraved currency notes with a folded bank strap. */
export function CashStack({
  id,
  layers,
  muted = false,
}: {
  readonly id: string
  readonly layers: number
  readonly muted?: boolean
}) {
  const step = 5
  const faceH = 74
  const pad = 4
  const stackH = layers * step
  const totalH = faceH + stackH + pad * 2
  const line = muted ? BILL_ART.restLine : BILL_ART.line
  const ink = muted ? BILL_ART.restInk : BILL_ART.ink
  const sealFill = muted ? BILL_ART.restSealFill : BILL_ART.sealFill
  const showBand = !muted && layers >= 6
  const paperGrad = `bill-paper-${id}`
  const leafGrad = `bill-leaf-${id}`
  const bandGrad = `bill-band-${id}`

  return (
    <svg
      viewBox={`0 0 220 ${totalH}`}
      aria-hidden="true"
      style={{ display: 'block', width: '100%', maxWidth: 248, height: 'auto' }}
    >
      <defs>
        <linearGradient id={paperGrad} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor={muted ? BILL_ART.restPaperLight : BILL_ART.paperLight} />
          <stop offset="55%" stopColor={muted ? BILL_ART.restPaperMid : BILL_ART.paperMid} />
          <stop offset="100%" stopColor={muted ? BILL_ART.restPaperDark : BILL_ART.paperDark} />
        </linearGradient>
        <linearGradient id={leafGrad} x1="0%" y1="0%" x2="100%" y2="0%">
          <stop offset="0%" stopColor={muted ? BILL_ART.restLeafShade : BILL_ART.leafShade} />
          <stop offset="18%" stopColor={muted ? BILL_ART.restLeafLight : BILL_ART.leafLight} />
          <stop offset="82%" stopColor={muted ? BILL_ART.restLeafMid : BILL_ART.leafMid} />
          <stop offset="100%" stopColor={muted ? BILL_ART.restLeafShade : BILL_ART.leafShade} />
        </linearGradient>
        <linearGradient id={bandGrad} x1="0%" y1="0%" x2="0%" y2="100%">
          <stop offset="0%" stopColor={BILL_ART.bandFront} />
          <stop offset="100%" stopColor={BILL_ART.bandFrontShade} />
        </linearGradient>
      </defs>

      {/* Crisp stacked paper leaves from bottom up */}
      {Array.from({ length: layers }, (_, idx) => {
        const y = pad + stackH - idx * step
        const dx = BILL_JITTER[idx % BILL_JITTER.length]!
        return (
          <rect
            key={idx}
            x={6 + dx}
            y={y}
            width="208"
            height={faceH}
            rx="7"
            fill={`url(#${leafGrad})`}
            stroke={line}
            strokeWidth="1.05"
            strokeOpacity="0.88"
          />
        )
      })}

      {/* Top engraved banknote face */}
      <g transform={`translate(0, ${pad})`}>
        <rect
          x="6"
          y="0"
          width="208"
          height={faceH}
          rx="7"
          fill={`url(#${paperGrad})`}
          stroke={line}
          strokeWidth="1.6"
        />
        {/* Outer double currency frame */}
        <rect
          x="12"
          y="6"
          width="196"
          height={faceH - 12}
          rx="4"
          fill="none"
          stroke={ink}
          strokeWidth="1.4"
          strokeOpacity="0.72"
        />
        <rect
          x="15.5"
          y="9.5"
          width="189"
          height={faceH - 19}
          rx="2.5"
          fill="none"
          stroke={ink}
          strokeWidth="0.75"
          strokeOpacity="0.42"
        />
        {/* Subtle guilloche engraving lines */}
        {[22, 27, 32, 37, 42, 47, 52].map((ly) => (
          <line key={ly} x1="28" y1={ly} x2="192" y2={ly} stroke={ink} strokeWidth="0.55" strokeOpacity="0.14" />
        ))}
        {/* Four classic corner denomination cartouches */}
        {[
          [24, 18],
          [196, 18],
          [24, faceH - 18],
          [196, faceH - 18],
        ].map(([cx, cy]) => (
          <g key={`${cx}-${cy}`}>
            <ellipse
              cx={cx}
              cy={cy}
              rx="8.5"
              ry="6"
              fill={muted ? BILL_ART.restPaperLight : BILL_ART.paperLight}
              stroke={ink}
              strokeWidth="1"
              strokeOpacity="0.65"
            />
            <text
              x={cx}
              y={cy! + 3.4}
              textAnchor="middle"
              fill={ink}
              fontSize="9.5"
              fontWeight="800"
              fontFamily="ui-sans-serif, system-ui, sans-serif"
            >
              $
            </text>
          </g>
        ))}
        {/* Left & right treasury seal and serial-number engraving marks */}
        <circle
          cx="54"
          cy={faceH / 2}
          r="9"
          fill="none"
          stroke={ink}
          strokeWidth="1"
          strokeDasharray="2 1.5"
          strokeOpacity="0.45"
        />
        <circle cx="54" cy={faceH / 2} r="4.5" fill="none" stroke={ink} strokeWidth="0.9" strokeOpacity="0.45" />
        <line
          x1="150"
          y1="23"
          x2="178"
          y2="23"
          stroke={ink}
          strokeWidth="1.6"
          strokeLinecap="round"
          strokeOpacity="0.32"
        />
        <circle cx="164" cy="43" r="7.5" fill="none" stroke={ink} strokeWidth="1" strokeOpacity="0.42" />
        {/* Center currency medallion */}
        <ellipse
          cx="110"
          cy={faceH / 2}
          rx="22"
          ry="18"
          fill={muted ? BILL_ART.restPaperLight : BILL_ART.paperLight}
          stroke={ink}
          strokeWidth="1.2"
          strokeOpacity="0.6"
        />
        <ellipse cx="110" cy={faceH / 2} rx="17" ry="13.5" fill={sealFill} />
        <text
          x="110"
          y={faceH / 2 + 6}
          textAnchor="middle"
          fill={BILL_ART.sealInk}
          fontSize="18"
          fontWeight="800"
          fontFamily="ui-sans-serif, system-ui, sans-serif"
        >
          $
        </text>
      </g>

      {/* Shaded 2-plane bank currency strap with soft cast shadow */}
      {showBand ? (
        <g>
          {/* Cast shadow next to strap */}
          <rect x="89" y={pad} width="42" height={faceH + stackH} rx="2" fill={BILL_ART.bandShadow} />
          {/* Top face of strap */}
          <rect
            x="92"
            y={pad - 0.5}
            width="36"
            height={faceH + 0.5}
            rx="1.5"
            fill={BILL_ART.bandTop}
            stroke={BILL_ART.bandEdge}
            strokeWidth="1.1"
          />
          {/* Folded front face of strap down the stack edge */}
          <rect
            x="92"
            y={pad + faceH}
            width="36"
            height={stackH + 0.5}
            rx="1"
            fill={`url(#${bandGrad})`}
            stroke={BILL_ART.bandEdge}
            strokeWidth="1.1"
          />
          {/* Fold crease highlight */}
          <line x1="92.5" y1={pad + faceH} x2="127.5" y2={pad + faceH} stroke={BILL_ART.bandEdge} strokeWidth="1.3" />
          {/* Subtle printed stripe lines on strap */}
          <line
            x1="97"
            y1={pad + 1}
            x2="97"
            y2={pad + faceH + stackH - 1}
            stroke={BILL_ART.bandEdge}
            strokeWidth="0.9"
            strokeOpacity="0.55"
          />
          <line
            x1="123"
            y1={pad + 1}
            x2="123"
            y2={pad + faceH + stackH - 1}
            stroke={BILL_ART.bandEdge}
            strokeWidth="0.9"
            strokeOpacity="0.55"
          />
          <text
            x="110"
            y={pad + faceH / 2 + 6}
            textAnchor="middle"
            fill={BILL_ART.ink}
            fontSize="16"
            fontWeight="800"
            fontFamily="ui-sans-serif, system-ui, sans-serif"
          >
            $
          </text>
        </g>
      ) : null}
    </svg>
  )
}
