import { Component } from "react";
import type { ReactNode } from "react";
import { Button } from "./components/ui/button";

/** Shows a way out when a page fails to draw, instead of leaving the window blank. */
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <main className="grid min-h-dvh place-content-center justify-items-center gap-3 p-4 text-center text-sm">
        <h1 className="text-lg font-semibold">This page ran into a problem</h1>
        <p className="text-muted-foreground">Your saved work is not affected.</p>
        <Button onClick={() => window.location.reload()}>Reload the page</Button>
      </main>
    );
  }
}
