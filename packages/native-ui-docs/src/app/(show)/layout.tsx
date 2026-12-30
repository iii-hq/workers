import type { ReactNode } from 'react'

/** The pages to look at: the whole width of the window. */
export default function ShowLayout({ children }: { children: ReactNode }) {
  return (
    <main className="show" id="content">
      {children}
    </main>
  )
}
