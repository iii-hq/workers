import type { ReactNode } from 'react'

/** The playground: a page to look at (../(show)) without the analytics, because it holds a visitor's key. */
export default function PlaygroundLayout({ children }: { children: ReactNode }) {
  return (
    <main className="show" id="content">
      {children}
    </main>
  )
}
