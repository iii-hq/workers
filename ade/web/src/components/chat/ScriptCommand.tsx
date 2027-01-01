import { useId, useLayoutEffect, useRef, useState } from 'react'
import { readableCommand } from '@/lib/project-scripts'
import { cn } from '@/lib/utils'

/** About what the box shows at once, until it can be measured. */
const ROWS = 10
const COLUMNS = 40

export function looksLong(command: string): boolean {
  const rows = command
    .split('\n')
    .reduce(
      (sum, line) => sum + Math.max(1, Math.ceil(line.length / COLUMNS)),
      0,
    )
  return rows > ROWS
}

function lengthText(command: string): string {
  const lines = command.split('\n')
  const size =
    lines.length > 1
      ? `${lines.length} lines`
      : `${command.length} characters in one line`
  return `This command has ${size}. Scroll to read all of it.`
}

/** The command a person says yes to: everything in it can be seen. */
export function ScriptCommand({
  command,
  folders = [],
  className,
}: {
  command: string
  /** The project's folders: the yes is for a command that finds these. */
  folders?: readonly string[]
  className?: string
}) {
  const id = useId()
  const text = readableCommand(command)
  const boxRef = useRef<HTMLElement>(null)
  // Whether some of it is out of sight; null until the box has a size.
  const [cut, setCut] = useState<boolean | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: another text has another height
  useLayoutEffect(() => {
    const box = boxRef.current
    if (!box) return
    const measure = () =>
      setCut(
        box.clientHeight > 0 ? box.scrollHeight > box.clientHeight + 1 : null,
      )
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(box)
    return () => observer.disconnect()
  }, [text])
  const length = (cut ?? looksLong(text)) ? lengthText(text) : null
  return (
    <div className="flex min-w-0 flex-col gap-1">
      {length ? (
        <p id={id} className="m-0 text-xs text-ink">
          {length}
        </p>
      ) : null}
      <section
        ref={boxRef}
        aria-label="Command"
        aria-describedby={length ? id : undefined}
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a long command must be reachable by keyboard
        tabIndex={0}
        className={cn(
          'max-h-48 overflow-auto rounded-md focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none',
          className,
        )}
      >
        <pre
          data-script-command=""
          dir="ltr"
          className="m-0 font-mono text-xs break-words whitespace-pre-wrap text-ink"
        >
          {/* Every sign stands where it runs: Hebrew or Arabic letters would
              turn the ones beside them round. */}
          <bdo dir="ltr">{text}</bdo>
        </pre>
      </section>
      {folders.length > 0 ? (
        <p className="m-0 text-xs break-words text-ink-faint">
          {folders.length > 1
            ? "The project's folders: "
            : "The project's folder: "}
          <bdo dir="ltr" className="font-mono">
            {folders.map(readableCommand).join(', ')}
          </bdo>
        </p>
      ) : null}
      <p className="m-0 text-xs text-ink-faint">
        The yes is for this command, not for the files it starts.
      </p>
    </div>
  )
}
