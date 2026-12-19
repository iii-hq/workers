/**
 * The activity map: projects as regions, activities as nodes, what started
 * what as lines. State is colour, memory is the node's size, CPU is the ring,
 * what needs the person is a numbered pin. Its modes: the path of a selected
 * node lit, the blast radius of a command preview.
 */

import { Cloud, X } from '@iii-workers/icons'
import type { KeyboardEvent } from 'react'
import { glyphIcon, TILE_GLYPH } from './glyphs'
import { ringShare } from './layout'
import type { MapLayout, PlacedEdge, PlacedNode } from './layout'
import { type BlastClass, fromCloud, glyphOf, type QueueEntry, stateWord, toneOf } from './model'

export interface MapProps {
  layout: MapLayout
  label: string
  selectedId: string | null
  onSelect?: (id: string | null) => void
  pins?: Map<string, QueueEntry[]>
  /** The preview's classification of each node; the map goes into blast mode. */
  blast?: Map<string, BlastClass> | null
  /** The nodes on the selected node's path, and the lines drawn for its relations. */
  lit?: Set<string>
  relations?: PlacedEdge[]
  /** CSS pixels per map unit. */
  scale: number
  assembling?: boolean
}

const BLAST_WORDS: Record<BlastClass, string | null> = { stop: null, keep: 'kept', aff: 'affected', skip: 'skip' }

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text
}

function NodeGlyph({ node, r }: { node: PlacedNode; r: number }) {
  const tone = toneOf(node.activity)
  const size = Math.round(Math.max(12, Math.min(18, r * 0.9)))
  const Icon = tone === 'fail' ? X : glyphIcon(glyphOf(node.activity.kind))
  return (
    <g className="cp-ui-gly" transform={`translate(${-size / 2} ${-size / 2})`}>
      <Icon size={size} />
    </g>
  )
}

function Node({
  node,
  selected,
  lit,
  faded,
  blast,
  pins,
  onSelect,
}: {
  node: PlacedNode
  selected: boolean
  lit: boolean
  faded: boolean
  blast: BlastClass | undefined
  pins: QueueEntry[]
  onSelect?: (id: string | null) => void
}) {
  const a = node.activity
  const tone = toneOf(a)
  const r = tone === 'queued' ? Math.min(node.r, 13) : node.r
  const ringR = r + 5
  const circumference = 2 * Math.PI * ringR
  const share = ringShare(a.cpu_percent)
  const live = tone === 'run' || tone === 'wait' || tone === 'paused'
  const word = blast ? BLAST_WORDS[blast] : null
  const onKey = (event: KeyboardEvent) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      onSelect?.(selected ? null : node.id)
    }
  }
  const classes = [
    'cp-ui-nd',
    `cp-ui-s-${tone}`,
    selected ? 'is-selected' : '',
    lit ? 'is-lit' : '',
    faded ? 'is-faded' : '',
    blast ? `is-b-${blast}` : '',
  ]
    .filter(Boolean)
    .join(' ')
  return (
    // biome-ignore lint/a11y/useSemanticElements: an SVG group cannot be a <button>
    <g
      className={classes}
      transform={`translate(${node.x} ${node.y})`}
      role="button"
      tabIndex={0}
      aria-pressed={selected}
      aria-label={`${a.label}: ${a.name}, ${stateWord(a.observed_state)}${a.attention_count > 0 ? ', needs you' : ''}`}
      onClick={() => onSelect?.(selected ? null : node.id)}
      onKeyDown={onKey}
    >
      {(tone === 'wait' || tone === 'fail') && <circle className="cp-ui-beacon" r={r} />}
      {live && <circle className="cp-ui-ring" r={ringR} />}
      {live && share > 0 && (
        <circle
          className="cp-ui-res"
          r={ringR}
          strokeDasharray={`${(share * circumference).toFixed(1)} ${circumference.toFixed(1)}`}
        />
      )}
      <circle className="cp-ui-core" r={r} />
      <NodeGlyph node={node} r={r} />
      <text className="cp-ui-nl" y={r + 18}>
        {clip(a.label, 22)}
      </text>
      <text className={`cp-ui-nn ${glyphOf(a.kind) === 'shell' ? 'is-mono' : ''}`} y={r + 32}>
        {clip(a.name, 24)}
      </text>
      {pins.map((entry, index) => (
        <g
          key={entry.item.id}
          className={`cp-ui-pin is-${entry.tone}`}
          transform={`translate(${r * 0.75 + index * 18} ${-r * 0.75})`}
        >
          <circle r={8} />
          <text y={3.5}>{entry.pin}</text>
        </g>
      ))}
      {fromCloud(a) && (
        <g className="cp-ui-cloud" transform={`translate(${-r * 0.75 - 6} ${-r * 0.75 - 6})`}>
          <circle r={9} />
          <g transform="translate(-6 -6)">
            <Cloud size={TILE_GLYPH} />
          </g>
        </g>
      )}
      {word && (
        <g className="cp-ui-bdg" transform={`translate(0 ${-r - 14})`}>
          <rect x={-22} y={-9} width={44} height={18} rx={9} />
          <text y={3.5}>{word}</text>
        </g>
      )}
      {node.ports.slice(0, 2).map((port, index) => (
        <g key={port} className="cp-ui-port" transform={`translate(${r + 44} ${index * 26 - (Math.min(2, node.ports.length) - 1) * 13})`}>
          <rect x={-26} y={-11} width={52} height={22} rx={6} />
          <text y={4}>:{port}</text>
        </g>
      ))}
    </g>
  )
}

export function ActivityMapSvg({
  layout,
  label,
  selectedId,
  onSelect,
  pins,
  blast,
  lit,
  relations,
  scale,
  assembling,
}: MapProps) {
  const width = Math.max(layout.width + 20, 260)
  const height = Math.max(layout.height + 20, 120)
  const focus = lit && lit.size > 0
  return (
    // lint-allow no-inline-svg: the map is drawn data, not an icon
    <svg
      className={`cp-ui-mapsvg ${blast ? 'is-blast' : ''} ${assembling ? 'is-assembling' : ''}`}
      viewBox={`-10 -10 ${width} ${height}`}
      width={Math.round(width * scale)}
      height={Math.round(height * scale)}
      role="group"
      aria-label={label}
      onClick={(event) => {
        if (event.target === event.currentTarget) onSelect?.(null)
      }}
    >
      <g>
        {layout.regions.map((region) => (
          <g key={region.id} className={`cp-ui-region is-${region.kind}`}>
            <rect className="cp-ui-rg" x={region.x} y={region.y} width={region.w} height={region.h} rx={16} />
            <text className="cp-ui-rgl" x={region.x + 18} y={region.y + 28}>
              {clip(region.title, 28)}
            </text>
          </g>
        ))}
      </g>
      <g>
        {[...layout.edges, ...(relations ?? [])].map((edge) => {
          const isLit = lit?.has(edge.from) && lit?.has(edge.to)
          return (
            <path
              key={edge.id}
              className={`cp-ui-ed is-${edge.kind} ${isLit ? 'is-lit' : ''} ${focus && !isLit && edge.kind === 'spawn' ? 'is-faded' : ''}`}
              d={edge.d}
            />
          )
        })}
      </g>
      <g>
        {layout.nodes.map((node) => (
          <Node
            key={node.id}
            node={node}
            selected={node.id === selectedId}
            lit={lit?.has(node.id) ?? false}
            faded={(focus && !lit?.has(node.id)) || (blast != null && !blast.has(node.id))}
            blast={blast?.get(node.id)}
            pins={pins?.get(node.id) ?? []}
            onSelect={onSelect}
          />
        ))}
      </g>
    </svg>
  )
}
