import { Component, type ErrorInfo, type ReactNode } from 'react';
import { ErrorPanel } from './ds/ErrorPanel';

interface State { error: Error | null; componentStack: string }

export class ErrorBoundary extends Component<{ children: ReactNode }, State> {
  override state: State = { error: null, componentStack: '' };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { error };
  }

  override componentDidCatch(_error: Error, info: ErrorInfo): void {
    this.setState({ componentStack: info.componentStack ?? '' });
  }

  override render(): ReactNode {
    if (this.state.error) return <ErrorPanel error={this.state.error} componentStack={this.state.componentStack}/>;
    return this.props.children;
  }
}
