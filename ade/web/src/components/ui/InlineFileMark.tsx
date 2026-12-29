import { inlineFileIconSvg } from '@/lib/inline-code-kind'

/** A file's language mark (Material, as the IDE tree draws it), 16px. */
export function InlineFileMark({ icon }: { icon: string }) {
  const svg = inlineFileIconSvg(icon)
  if (!svg) return null
  return (
    <svg
      aria-hidden="true"
      viewBox={svg.viewBox}
      // Intrinsic size: worker pages render this Markdown outside `.chat-prose`,
      // where the sizing rule doesn't reach and the svg would fill the column.
      width={16}
      height={16}
      className="chat-inline-file-mark inline-block size-4 shrink-0"
      // Generated from the bundled Material set, never from message content.
      // biome-ignore lint/security/noDangerouslySetInnerHtml: static, generated icon markup
      dangerouslySetInnerHTML={{ __html: svg.body }}
    />
  )
}
