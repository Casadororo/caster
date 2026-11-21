import { Component, type ErrorInfo, type ReactNode } from 'react';
import * as api from '../lib/gen/ipc';
import { ErrorPanel } from './ds/ErrorPanel';

interface State { error: Error | null; componentStack: string }

/** The caps of `frontend_error`'s texts (docs/design/ui.md §5.5): longer texts are clipped before they are sent. */
const CAPS = { screen: 40, name: 200, message: 2000, stack: 8000 } as const;

function clip(s: string | undefined, max: number): string {
  const t = s ?? '';
  return t.length > max ? t.slice(0, max) : t;
}

/**
 * Sends a caught crash to `frontend_error` (docs/design/ui.md §5.5, brief E4), which redacts it and writes it to
 * `app.log`, where Copy diagnostics carries it. A report that cannot be sent is dropped: the panel still shows it.
 */
export function reportCrash(screen: string, error: Error, componentStack: string): void {
  try {
    void api.frontendError(
      clip(screen, CAPS.screen),
      clip(error.name, CAPS.name),
      clip(error.message, CAPS.message),
      clip(error.stack, CAPS.stack),
      clip(componentStack, CAPS.stack),
    ).catch(() => undefined);
  } catch {
    // No IPC to send it through: the panel is all there is.
  }
}

/** One screen's error boundary: a screen that throws shows `ErrorPanel`, and its crash goes to `app.log`. */
export class ErrorBoundary extends Component<{ children: ReactNode; screen?: string }, State> {
  override state: State = { error: null, componentStack: '' };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    const componentStack = info.componentStack ?? '';
    this.setState({ componentStack });
    reportCrash(this.props.screen ?? 'app', error, componentStack);
  }

  override render(): ReactNode {
    if (this.state.error) return <ErrorPanel error={this.state.error} componentStack={this.state.componentStack}/>;
    return this.props.children;
  }
}
