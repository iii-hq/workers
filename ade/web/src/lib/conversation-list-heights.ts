/**
 * How tall each item of the windowed chat list is before it was measured, at
 * the 16px root size. The stylesheets own these numbers (conversation-tree.css,
 * ConversationGroupHeader); a wrong one here only moves the scrollbar, until
 * the item mounts. A chat's own height comes from `conversationRowHeight`.
 */

/** The list's gap between two items. */
const LIST_GAP = 1

/** "N inactive", "N more" and "No conversations yet", with their margins. */
const TOGGLE = 26
const NOTE = 30

/** The line under the last draft, with the space around it. */
const DRAFTS_END = 13

/** A header and the space that sets it off from the section above. */
const HEADER = {
  label: { wide: 28, narrow: 44, above: 6 },
  harness: { wide: 32, narrow: 44, above: 8 },
  project: { wide: 32, narrow: 48, above: 8 },
}

/** What the height of a list item depends on. */
export type ListItemShape =
  | {
      kind: 'header'
      project: boolean
      group: { harnessId?: string; chatGroup?: object }
    }
  | { kind: 'more' | 'empty' | 'archive-end' | 'filed-here' }
  | { kind: 'toggle'; stacked: boolean }
  | { kind: 'row'; height: number; stacked: boolean }
  /** `last`: the line that sets the drafts off comes after it. */
  | { kind: 'draft'; height: number; last: boolean }

/** The room the item takes in the list, its gap included. */
export function listItemSlotPx(
  item: ListItemShape,
  at: { first: boolean; narrow: boolean },
): number {
  switch (item.kind) {
    case 'header': {
      const header =
        item.project || item.group.chatGroup
          ? HEADER.project
          : item.group.harnessId
            ? HEADER.harness
            : HEADER.label
      return (
        header[at.narrow ? 'narrow' : 'wide'] +
        (at.first ? 0 : header.above) +
        LIST_GAP
      )
    }
    case 'row':
      return item.height + LIST_GAP + (item.stacked ? 1 : 0)
    case 'draft':
      return item.height + LIST_GAP + (item.last ? DRAFTS_END : 0)
    case 'toggle':
      return TOGGLE + LIST_GAP + (item.stacked ? 1 : 0)
    default:
      return NOTE + LIST_GAP
  }
}
