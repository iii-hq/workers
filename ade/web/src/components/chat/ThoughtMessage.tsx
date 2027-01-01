import { Brain, ChevronRight, LoaderCircle } from '@iii-workers/icons'
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { Caret } from '@/components/ui/Caret'
import { Pressable } from '@/components/ui/Pressable'
import { formatTurnDuration } from '@/lib/turn-summary'
import type { ThoughtMessage as ThoughtMessageType } from '@/types/chat'
import './thinking-motion.css'

interface ThoughtMessageProps {
  message: ThoughtMessageType
}

/** The fold's label: live while the model thinks, a record once it is done. */
export function thoughtLabel(message: ThoughtMessageType): string {
  if (message.streaming) return 'Thinking'
  return message.durationMs > 0
    ? `Thought for ${formatTurnDuration(message.durationMs)}`
    : 'Thought'
}

/**
 * The model's reasoning as a row of the transcript. While it streams the
 * fold is open and shows the latest five lines with a live caret; when it
 * finishes it folds to its label and stays in the chat, so the thinking
 * behind an answer can be read back at any time (and after a reload).
 */
export function ThoughtMessage({ message }: ThoughtMessageProps) {
  const streaming = message.streaming === true
  // Open while live; a finished thought starts folded (one line), and the
  // reader unfolds it. The fold is the person's once they touch it.
  const [open, setOpen] = useState(streaming)
  const [expanded, setExpanded] = useState(false)
  const [hasOverflow, setHasOverflow] = useState(false)
  const viewportRef = useRef<HTMLDivElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const wasStreamingRef = useRef(streaming)
  const contentId = useId()
  const explicitLineCount = message.content.split('\n').length

  // Streaming ended: fold the thought so the answer below it has the room.
  // A run of thoughts shares one fold, so the next thought joining it opens
  // it again while that one streams.
  useEffect(() => {
    if (wasStreamingRef.current && !streaming) setOpen(false)
    if (!wasStreamingRef.current && streaming) setOpen(true)
    wasStreamingRef.current = streaming
  }, [streaming])

  // The fold's content has no box while it is closed, so the measure runs
  // again when the reader opens it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `open` re-measures a fold that had no layout while closed
  useLayoutEffect(() => {
    const viewport = viewportRef.current
    const content = contentRef.current
    if (!viewport || !content) return
    let frame: number | null = null

    const updateOverflow = () => {
      const lineHeight = Number.parseFloat(getComputedStyle(content).lineHeight)
      const fiveLines = Number.isFinite(lineHeight) ? lineHeight * 5 : 0
      viewport.style.setProperty(
        '--chat-thought-content-height',
        `${content.scrollHeight}px`,
      )
      setHasOverflow(
        fiveLines > 0
          ? content.scrollHeight > fiveLines + 1
          : explicitLineCount > 5 ||
              content.scrollHeight > viewport.clientHeight + 1,
      )
    }
    const scheduleOverflowUpdate = () => {
      if (frame !== null) cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        frame = null
        updateOverflow()
      })
    }

    updateOverflow()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(scheduleOverflowUpdate)
    observer.observe(viewport)
    observer.observe(content)
    return () => {
      observer.disconnect()
      if (frame !== null) cancelAnimationFrame(frame)
    }
  }, [explicitLineCount, open])

  const state = streaming ? 'streaming' : 'done'
  const foldId = useId()
  const doneLabel = thoughtLabel({ ...message, streaming: false })

  return (
    <div className="chat-thought" data-state={state}>
      <div className="chat-thought__presence-inner">
        {/* The fold is a button over a height track, not a <details>: a
            native details closes in one frame and everything under it
            jumps up, while the track folds over its content and the rows
            below ride up with it. The label swaps in place the same way
            the function-call card's "Calling" becomes "Called". */}
        <Pressable
          className="chat-thought__summary select-none"
          aria-expanded={open}
          aria-controls={foldId}
          data-open={open || undefined}
          onClick={() => setOpen((value) => !value)}
        >
          {streaming ? (
            <LoaderCircle
              aria-hidden
              className="size-4 shrink-0 animate-spin motion-reduce:animate-none"
            />
          ) : (
            <Brain aria-hidden className="size-4 shrink-0" />
          )}
          <span className="chat-thought__label">
            <span
              className="chat-thought__label-layer thinking-shimmer"
              data-active={streaming || undefined}
              aria-hidden={!streaming}
            >
              Thinking
            </span>
            <span
              className="chat-thought__label-layer text-ink-faint"
              data-active={!streaming || undefined}
              aria-hidden={streaming}
            >
              {doneLabel}
            </span>
          </span>
          <ChevronRight
            aria-hidden
            className="iii-chev size-3.5 shrink-0 text-ink-ghost"
          />
        </Pressable>
        <div
          id={foldId}
          className="chat-thought__fold"
          data-open={open || undefined}
          aria-hidden={!open}
          inert={open ? undefined : true}
        >
          <div className="chat-thought__body whitespace-pre-wrap break-words">
            <div
              ref={viewportRef}
              id={contentId}
              className="chat-thought__viewport"
              data-expanded={expanded}
              data-overflow={hasOverflow}
            >
              <div ref={contentRef} className="chat-thought__content">
                {message.content || (
                  <span className="text-ink-ghost not-italic">
                    No content yet
                  </span>
                )}
                {streaming ? <Caret className="ml-0.5" /> : null}
              </div>
            </div>
            {hasOverflow ? (
              <Pressable
                className="chat-thought__disclosure"
                aria-controls={contentId}
                aria-expanded={expanded}
                onClick={() => setExpanded((value) => !value)}
              >
                {expanded ? 'Show latest 5 lines' : 'Show full thinking'}
              </Pressable>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  )
}
