import { Component, type ReactNode } from 'react'

interface Props {
  /** What it shows: something else gets a new try. */
  contents: unknown
  fallback: ReactNode
  children: ReactNode
}

interface State {
  failed: boolean
  /** What it is about. */
  contents: unknown
}

/** Shows `fallback` for a preview that fails, until its contents change. A
    preview that works is never mounted again for it: it keeps the focus. */
export class PreviewBoundary extends Component<Props, State> {
  state: State = { failed: false, contents: this.props.contents }

  static getDerivedStateFromError(): Partial<State> {
    return { failed: true }
  }

  static getDerivedStateFromProps({ contents }: Props, state: State): State | null {
    return contents === state.contents ? null : { failed: false, contents }
  }

  render() {
    return this.state.failed ? this.props.fallback : this.props.children
  }
}
