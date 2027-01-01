/** How large a file is, as people say it: "640 KB", "3.1 MB", "25 MB". */
export function sizeOf(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const kb = Math.round(bytes / 1024)
  if (kb < 1024) return `${kb} KB`
  const mb = bytes / 1024 / 1024
  return mb < 1024 ? `${short(mb)} MB` : `${short(mb / 1024)} GB`
}

const short = (n: number) => n.toFixed(1).replace(/\.0$/, '')
