import { type ReactNode, useContext } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import {
  FileNavigationEnabledContext,
  useOpenMessageFile,
} from '@/lib/file-navigation'
import {
  canOpenMentionSession,
  openMentionSession,
} from '@/lib/mentions/open-session'
import { requestPanelOpen } from '@/lib/panel-context'
import { getExtPage } from '@/lib/ui-slots'
import type {
  FunctionCallRowSummary,
  FunctionCallRowTarget,
} from '@/types/injectable-ui'

/**
 * What a click on the row's named thing does, or null when nothing here can
 * open it (no chat surface, the worker's page or the IDE is gone): the name then stays
 * plain text. Web addresses are links of their own, not actions.
 */
export function useRowTargetOpener(
  target: FunctionCallRowTarget | undefined,
): (() => void | Promise<void>) | null {
  const openFile = useOpenMessageFile()
  const filesOpen = useContext(FileNavigationEnabledContext)
  if (!target || 'url' in target) return null
  if ('session' in target) {
    return canOpenMentionSession()
      ? () => void openMentionSession(target.session)
      : null
  }
  if ('file' in target) {
    const { file: path, line } = target
    return openFile && filesOpen && getExtPage('ide')
      ? () =>
          openFile({
            path,
            ...(line === undefined ? {} : { range: { from: line, to: line } }),
          })
      : null
  }
  return getExtPage(target.page)
    ? () =>
        void requestPanelOpen({ pageId: target.page, context: target.context })
    : null
}

/** A summary's title with the thing it names clickable. */
export function RowTitle({
  title,
  link,
  onOpen,
  onOpening,
}: {
  title: string
  link: NonNullable<FunctionCallRowSummary['link']>
  onOpen: (() => void | Promise<void>) | null
  /** A try begins. What it gives back is told why that try failed. */
  onOpening: () => (failure: string) => void
}): ReactNode {
  // The thing comes last in most sentences, and its name can hold the verb.
  const at = title.lastIndexOf(link.text)
  const named =
    'url' in link.to ? (
      <a
        className="chat-tool-row__link"
        href={link.to.url}
        target="_blank"
        rel="noopener noreferrer"
      >
        {link.text}
      </a>
    ) : onOpen ? (
      <Pressable
        className="chat-tool-row__link"
        data-message-action="open-target"
        title={'file' in link.to ? link.to.file : undefined}
        onClick={async () => {
          const failed = onOpening()
          try {
            await onOpen()
          } catch (cause) {
            failed(
              cause instanceof Error
                ? cause.message
                : 'Could not open this. Try again.',
            )
          }
        }}
      >
        {link.text}
      </Pressable>
    ) : (
      link.text
    )
  return (
    <span className="chat-tool-row__sentence">
      <span>{title.slice(0, at)}</span>
      {named}
      <span>{title.slice(at + link.text.length)}</span>
    </span>
  )
}
