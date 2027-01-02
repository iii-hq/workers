import { $isCodeNode } from '@lexical/code-core'
import {
  $createParagraphNode,
  $createTextNode,
  $getPreviousSelection,
  $getRoot,
  $getSelection,
  $isParagraphNode,
  $isRangeSelection,
  $setSelection,
  DecoratorNode,
  type DOMConversion,
  type DOMConversionMap,
  type DOMConversionOutput,
  type DOMExportOutput,
  type EditorConfig,
  type LexicalNode,
  type NodeKey,
  type PointType,
  type RangeSelection,
  type SerializedLexicalNode,
  type Spread,
} from 'lexical'
import type { JSX } from 'react'
import { WorkerMentionPill } from '@/components/chat/mentions/WorkerMentionPill'
import { formatMention } from '@/lib/mentions/token'
import { usePillSelection } from './use-pill-selection'

export type SerializedWorkerMentionNode = Spread<
  { provider: string; mentionId: string },
  SerializedLexicalNode
>

/**
 * An inline pill for a worker-defined mention, `@<provider>(id="<id>")`
 * (a kanban ticket, a session, a trace…). `getTextContent()` is the token,
 * so the composer's markdown export — and therefore the sent message — is
 * plain text; the pill resolves its icon and name through the provider's
 * get function.
 */
export class WorkerMentionNode extends DecoratorNode<JSX.Element> {
  __provider: string
  __mentionId: string

  static getType(): string {
    return 'worker-mention'
  }

  static clone(node: WorkerMentionNode): WorkerMentionNode {
    return new WorkerMentionNode(node.__provider, node.__mentionId, node.__key)
  }

  static importJSON(
    serialized: SerializedWorkerMentionNode,
  ): WorkerMentionNode {
    return $createWorkerMentionNode(serialized.provider, serialized.mentionId)
  }

  static importDOM(): DOMConversionMap | null {
    return {
      span: (el: HTMLElement): DOMConversion<HTMLElement> | null => {
        if (el.getAttribute('data-lexical-worker-mention') !== 'true')
          return null
        return { conversion: convertWorkerMentionElement, priority: 1 }
      },
    }
  }

  constructor(provider: string, mentionId: string, key?: NodeKey) {
    super(key)
    this.__provider = provider
    this.__mentionId = mentionId
  }

  exportJSON(): SerializedWorkerMentionNode {
    return {
      type: WorkerMentionNode.getType(),
      version: 1,
      provider: this.__provider,
      mentionId: this.__mentionId,
    }
  }

  exportDOM(): DOMExportOutput {
    const element = document.createElement('span')
    element.setAttribute('data-lexical-worker-mention', 'true')
    element.setAttribute('data-mention-provider', this.__provider)
    element.setAttribute('data-mention-id', this.__mentionId)
    element.textContent = this.getTextContent()
    return { element }
  }

  createDOM(_config: EditorConfig): HTMLElement {
    const span = document.createElement('span')
    span.style.display = 'inline-block'
    span.style.verticalAlign = 'middle'
    span.style.maxWidth = '100%'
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
    return formatMention(this.__provider, this.__mentionId)
  }

  getProvider(): string {
    return this.__provider
  }

  getMentionId(): string {
    return this.__mentionId
  }

  decorate(): JSX.Element {
    return (
      <EditableWorkerMentionPill
        provider={this.__provider}
        mentionId={this.__mentionId}
        nodeKey={this.__key}
      />
    )
  }
}

function convertWorkerMentionElement(el: HTMLElement): DOMConversionOutput {
  const provider = el.getAttribute('data-mention-provider') ?? ''
  const mentionId = el.getAttribute('data-mention-id') ?? ''
  if (!provider || !mentionId) return { node: null }
  return { node: $createWorkerMentionNode(provider, mentionId) }
}

/** Selectable (click, shift-click) and removable (Backspace/Delete) as one token. */
function EditableWorkerMentionPill({
  provider,
  mentionId,
  nodeKey,
}: {
  provider: string
  mentionId: string
  nodeKey: NodeKey
}) {
  const { pillRef, isSelected } = usePillSelection(nodeKey)
  return (
    <WorkerMentionPill
      name={provider}
      id={mentionId}
      selected={isSelected}
      pillRef={pillRef}
    />
  )
}

export function $createWorkerMentionNode(
  provider: string,
  mentionId: string,
): WorkerMentionNode {
  return new WorkerMentionNode(provider, mentionId)
}

export function $isWorkerMentionNode(
  node: LexicalNode | null | undefined,
): node is WorkerMentionNode {
  return node instanceof WorkerMentionNode
}

/**
 * Puts a mention where the caret is, with the space after it that a pick from
 * the `@` menu gets; at the draft's end when there is no caret, or it is in
 * code, which holds only text. Selected words stay: the mention goes behind
 * them.
 */
export function $insertWorkerMention(
  provider: string,
  mentionId: string,
): void {
  // During a drop Lexical reads the browser's selection, which may have left
  // the editor with the drag; the caret it had before still counts.
  const last = $getSelection() ?? $getPreviousSelection()?.clone()
  let selection: RangeSelection
  if (
    $isRangeSelection(last) &&
    !$isCodeNode(last.focus.getNode().getTopLevelElement())
  ) {
    $setSelection(last)
    selection = last
    const { anchor, focus } = last
    const [start, end] = selection.isBackward()
      ? [focus, anchor]
      : [anchor, focus]
    start.set(end.key, end.offset, end.type)
  } else {
    const end = $getRoot().getLastChild()
    const paragraph = $isParagraphNode(end) ? end : $createParagraphNode()
    if (paragraph !== end) $getRoot().append(paragraph)
    selection = paragraph.selectEnd()
  }
  const mention = $createWorkerMentionNode(provider, mentionId)
  const trailing = $createTextNode(' ')
  selection.insertNodes(
    $touchesWord(selection.anchor)
      ? [$createTextNode(' '), mention, trailing]
      : [mention, trailing],
  )
}

/** Something stands right before `point`: an `@` there would not be a mention. */
function $touchesWord(point: PointType): boolean {
  let before: string | undefined
  if (point.type === 'text' && point.offset > 0) {
    before = point.getNode().getTextContent().slice(0, point.offset)
  } else {
    const previous =
      point.type === 'text'
        ? point.getNode().getPreviousSibling()
        : point.getNode().getChildAtIndex(point.offset - 1)
    before = previous?.getTextContent()
  }
  return before !== undefined && !/[\s(]$/.test(before)
}
