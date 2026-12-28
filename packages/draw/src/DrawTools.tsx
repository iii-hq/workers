/** The tools, the colours, and a step back and forth: what stands first in a
 * toolbar over a picture. */

import type { CSSProperties } from 'react'
import type { DrawControls } from './controls'

export interface DrawToolsProps<Tool extends string> {
  controls: Pick<DrawControls, 'Button' | 'SegmentedControl'>
  tools: readonly { value: Tool; label: string; title: string }[]
  tool: Tool
  onTool(tool: Tool): void
  colors: readonly { name: string; value: string }[]
  color: string
  onColor(color: string): void
  canUndo: boolean
  canRedo: boolean
  onUndo(): void
  onRedo(): void
}

export function DrawTools<Tool extends string>({
  controls,
  tools,
  tool,
  onTool,
  colors,
  color,
  onColor,
  canUndo,
  canRedo,
  onUndo,
  onRedo,
}: DrawToolsProps<Tool>) {
  const { Button, SegmentedControl } = controls
  return (
    <>
      <SegmentedControl<Tool>
        variant="radio"
        className="iii-draw-tools"
        value={tool}
        onChange={onTool}
        options={tools.map(({ value, label, title }) => ({ value, label, title }))}
        aria-label="annotation tool"
      />
      <span className="iii-draw-swatches">
        {colors.map(({ name, value }) => (
          <button
            key={name}
            type="button"
            aria-pressed={color === value}
            aria-label={name}
            title={name}
            className="iii-draw-swatch"
            style={{ '--swatch': value } as CSSProperties}
            onClick={() => onColor(value)}
          />
        ))}
      </span>
      <Button variant="ghost" size="sm" onClick={onUndo} disabled={!canUndo} title="take back the last mark (⌘Z)">
        Undo
      </Button>
      <Button variant="ghost" size="sm" onClick={onRedo} disabled={!canRedo} title="bring it back (⇧⌘Z)">
        Redo
      </Button>
    </>
  )
}
