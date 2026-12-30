import { Package } from '@iii-workers/icons'
import {
  DecoratorNode,
  type DOMConversion,
  type DOMConversionMap,
  type DOMConversionOutput,
  type DOMExportOutput,
  type EditorConfig,
  type LexicalNode,
  type NodeKey,
  type SerializedLexicalNode,
  type Spread,
} from 'lexical'
import type { JSX, RefObject } from 'react'
import { SKILL_PREFIX, slashCommandLabel } from '@/lib/slash-commands'
import { cn } from '@/lib/utils'
import { ContextChip, ContextChipLabel } from '../mentions/ContextChip'
import { usePillSelection } from './use-pill-selection'

export type SerializedSlashCommandNode = Spread<
  { command: string },
  SerializedLexicalNode
>

/**
 * An inline pill for a `/` command the palette inserted — `/compact` or a
 * `/skill:<id>` invocation. Rendered through Lexical's `decorate()` so React
 * owns the visuals (`/` glyph + slug on a surface), while `getTextContent()`
 * returns the literal command so the OnChange lift in LexicalShell and the
 * submit-time expansion keep seeing plain `/skill:<id>` text. The markdown
 * renderer detects the same token and reuses the presentational pill
 * (`SlashCommandPill`) below.
 */
export class SlashCommandNode extends DecoratorNode<JSX.Element> {
  __command: string

  static getType(): string {
    return 'slash-command'
  }

  static clone(node: SlashCommandNode): SlashCommandNode {
    return new SlashCommandNode(node.__command, node.__key)
  }

  static importJSON(serialized: SerializedSlashCommandNode): SlashCommandNode {
    return $createSlashCommandNode(serialized.command)
  }

  /* Recreate the pill on HTML paste (cross-editor or external apps).
     `exportDOM` stamps the `data-lexical-slash-command` flag and a
     `data-command` attribute, so the round-trip is symmetrical. */
  static importDOM(): DOMConversionMap | null {
    return {
      span: (el: HTMLElement): DOMConversion<HTMLElement> | null => {
        if (el.getAttribute('data-lexical-slash-command') !== 'true') {
          return null
        }
        return { conversion: convertSlashCommandElement, priority: 1 }
      },
    }
  }

  constructor(command: string, key?: NodeKey) {
    super(key)
    this.__command = command
  }

  exportJSON(): SerializedSlashCommandNode {
    return {
      type: SlashCommandNode.getType(),
      version: 1,
      command: this.__command,
    }
  }

  exportDOM(): DOMExportOutput {
    const element = document.createElement('span')
    element.setAttribute('data-lexical-slash-command', 'true')
    element.setAttribute('data-command', this.__command)
    element.textContent = this.getTextContent()
    return { element }
  }

  createDOM(_config: EditorConfig): HTMLElement {
    /* Lexical needs a host DOM node; React's decorate() output mounts inside. */
    const span = document.createElement('span')
    span.style.display = 'inline-block'
    span.style.verticalAlign = 'middle'
    return span
  }

  updateDOM(): false {
    return false
  }

  isInline(): true {
    return true
  }

  isKeyboardSelectable(): true {
    return true
  }

  getTextContent(): string {
    return this.__command
  }

  getCommand(): string {
    return this.__command
  }

  decorate(): JSX.Element {
    return (
      <EditableSlashCommandPill command={this.__command} nodeKey={this.__key} />
    )
  }
}

function convertSlashCommandElement(el: HTMLElement): DOMConversionOutput {
  const command = el.getAttribute('data-command') ?? ''
  if (!command) return { node: null }
  return { node: $createSlashCommandNode(command) }
}

interface PillProps {
  /** The literal command: `/compact` or `/skill:<id>`. */
  command: string
  /** Visible-selected state. Defaults to false; only the Lexical decorator
 wrapper passes a real value. Markdown renders never set this. */
  selected?: boolean
  /** Click-target ref; only the Lexical wrapper supplies one (so its
      `CLICK_COMMAND` handler can scope hit-tests to the pill). Markdown
 renders leave this unset and the pill behaves as pure decoration. */
  pillRef?: RefObject<HTMLSpanElement | null>
}

/**
 * A skill or a command as a chip, without the `/` and the `skill:` in its name
 * (`coder/index`). No click handler of its own; the message box drives
 * selection.
 */
export function SlashCommandPill({ command, selected, pillRef }: PillProps) {
  return (
    <ContextChip
      ref={pillRef}
      kind="skill"
      selected={selected}
      contentEditable={false}
      data-slash-command={command}
      className={cn('select-none', pillRef && 'cursor-pointer')}
    >
      {command.startsWith(SKILL_PREFIX) ? (
        <Package aria-hidden className="size-4" />
      ) : (
        <span aria-hidden className="font-semibold">
          /
        </span>
      )}
      <ContextChipLabel>{slashCommandLabel(command)}</ContextChipLabel>
    </ContextChip>
  )
}

function EditableSlashCommandPill({
  command,
  nodeKey,
}: {
  command: string
  nodeKey: NodeKey
}) {
  const { pillRef, isSelected } = usePillSelection(nodeKey)
  return (
    <SlashCommandPill
      command={command}
      selected={isSelected}
      pillRef={pillRef}
    />
  )
}

export function $createSlashCommandNode(command: string): SlashCommandNode {
  return new SlashCommandNode(command)
}

export function $isSlashCommandNode(
  node: LexicalNode | null | undefined,
): node is SlashCommandNode {
  return node instanceof SlashCommandNode
}
