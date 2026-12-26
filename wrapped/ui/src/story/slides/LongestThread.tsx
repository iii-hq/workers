// After T3 Code's `slides.tsx`: see NOTICE.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import * as format from '../format'
import { useLocale } from '../format'
import { observeResize } from '../hooks'
import type { SlideProps } from '../looks'
import { Count, Key, Label, labelSize, Plural, Slide } from '../parts'
import { clamp, prefersReducedMotion } from '../stage'
import { blockAt, layThread, paintThread, type Thread } from '../thread'
import { tagSize } from './Title'
import { easeInOut } from './Workday'

export const THREAD_START = 300

export const THREAD_TIME = 2300

/** The thread itself, a block for every prompt, folded until it fits. A new day changes color. */
export function LongestThreadSlide({ report, vp, threadTitle }: SlideProps) {
  const locale = useLocale()
  const { threadId, prompts, days } = report.longestThread!
  const boxRef = useRef<HTMLDivElement>(null)
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const startRef = useRef<number | null>(null)
  const [thread, setThread] = useState<Thread | null>(null)
  const [pointed, setPointed] = useState<ReturnType<typeof blockAt>>(null)
  const day = pointed?.day ?? null
  const { portrait } = vp

  useLayoutEffect(() => {
    const box = boxRef.current!
    return observeResize(box, () => {
      if (box.clientWidth === 0 || box.clientHeight === 0) return
      setPointed(null)
      setThread(layThread({ threadId, prompts, days }, box.clientWidth, box.clientHeight))
    })
  }, [threadId, prompts, days])

  useEffect(() => {
    const context = canvasRef.current?.getContext('2d')
    if (!context || !thread) return
    const ratio = Math.min(window.devicePixelRatio || 1, 2)
    context.canvas.width = Math.round(thread.w * ratio)
    context.canvas.height = Math.round(thread.h * ratio)
    let frame = 0
    const tick = (now: number) => {
      startRef.current = startRef.current ?? now
      const t = prefersReducedMotion() ? 1 : clamp(0, (now - startRef.current - THREAD_START) / THREAD_TIME, 1)
      paintThread(context, thread, ratio, easeInOut(t) * thread.length, day)
      if (t < 1) frame = requestAnimationFrame(tick)
    }
    tick(performance.now())
    return () => cancelAnimationFrame(frame)
  }, [thread, day])

  const read = (event: { clientX: number; clientY: number; currentTarget: Element }) => {
    if (!thread || performance.now() - (startRef.current ?? Infinity) < THREAD_START + THREAD_TIME) return
    const box = event.currentTarget.getBoundingClientRect()
    setPointed(blockAt(thread, event.clientX - box.left, event.clientY - box.top))
  }
  const title = pointed ? threadTitle(threadId) : undefined
  const sent = pointed ? days[pointed.day]! : null
  // The first rows have the sentence right above them.
  const above = pointed !== null && thread !== null && pointed.y - thread.thick / 2 > 110
  const date = sent ? format.shortDay(sent.day, locale) : ''
  return (
    <Slide
      vp={vp}
      title={
        <>
          <span style={{ display: 'inline-block' }}>One chat.</span>{' '}
          <span style={{ display: 'inline-block' }}>
            <Key>
              <Count
                to={prompts}
                ms={THREAD_START}
                dur={THREAD_TIME}
                ease={easeInOut}
                fmt={(value) => format.count(Math.max(1, Math.round(value)), locale)}
              />{' '}
              prompts
            </Key>
            .
          </span>
        </>
      }
    >
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: pointing only shows a detail of a picture that is already explained in words. */}
      <div
        role="img"
        aria-label="A block for every prompt"
        ref={boxRef}
        style={{ position: 'relative', flex: 1, minHeight: 0 }}
        onPointerMove={(event) => {
          if (event.pointerType === 'mouse') read(event)
        }}
        onPointerLeave={() => setPointed(null)}
        onClick={read}
      >
        <canvas ref={canvasRef} style={{ position: 'absolute', inset: 0, width: '100%', height: '100%' }} />
        {thread && pointed && sent ? (
          <div
            className="hz-abs wr-tag"
            data-pointed="true"
            style={{
              left: 0,
              top: 0,
              maxWidth: 360,
              // Close to the edge of the screen, the label moves in as far as it is wide.
              transform: `translate(${pointed.x}px, ${pointed.y + (above ? -1 : 1) * (thread.thick / 2 + 10)}px) translate(-${clamp(0, 50 + (50 * (Math.max(0, pointed.x + 180 - thread.w) - Math.max(0, 180 - pointed.x))) / 180, 100)}%, ${above ? -100 : 0}%)`,
            }}
          >
            <div style={{ boxShadow: '0 0 0 4px var(--hg-bg)' }}>
              <div style={{ fontSize: tagSize(vp) * 0.72 }}>{format.count(sent.prompts, locale)}</div>
              <div style={{ fontSize: labelSize(vp) }}>{`${sent.prompts === 1 ? 'prompt' : 'prompts'} on ${date}`}</div>
              {title === undefined ? null : (
                <div
                  style={{
                    marginTop: 4,
                    fontSize: labelSize(vp),
                    overflow: 'hidden',
                    textOverflow: 'ellipsis',
                  }}
                >
                  {title}
                </div>
              )}
            </div>
          </div>
        ) : null}
      </div>
      <div style={{ marginTop: portrait ? 18 : 22 }}>
        <Label vp={vp}>
          {format.longDays(days[0]!.day, days.at(-1)!.day, locale)},{' '}
          <Plural n={days.length} one={<>{format.count(days.length, locale)} active day</>}>
            {format.count(days.length, locale)} active days
          </Plural>
        </Label>
      </div>
    </Slide>
  )
}
