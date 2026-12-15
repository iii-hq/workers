import { SKIP_FLAG } from '@/lib/skip-permissions'

/**
 * Copy that names `--dangerously-skip-permissions` (claude-code-skip-
 * permissions §5), the flag set in mono as the machine value it is; the rest
 * stays in the surrounding sans.
 */
export function SkipFlagText({ text }: { text: string }) {
  const at = text.indexOf(SKIP_FLAG)
  if (at === -1) return <>{text}</>
  return (
    <>
      {text.slice(0, at)}
      <code className="font-mono">{SKIP_FLAG}</code>
      {text.slice(at + SKIP_FLAG.length)}
    </>
  )
}
