import { Component, type ReactNode } from 'react'

interface Props {
  contents: string
  fallback: ReactNode
  children: ReactNode
}

interface State {
  failed: boolean
  /** The text it is about. */
  contents: string
}

/** Shows `fallback` for a preview that fails, until the file's text changes. A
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
