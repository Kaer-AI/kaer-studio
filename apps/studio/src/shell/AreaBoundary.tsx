/**
 * Keeps one area's failure inside that area: an area that cannot load (its
 * chunk is gone after a server update and no newer build answers, or the
 * server is down) or that throws while rendering shows a panel with Reload,
 * while the rail, top bar and other areas keep working. Without it React
 * unmounts the whole app and the window goes blank.
 */
import { Component, type ErrorInfo, type ReactNode } from "react";
import { isLoadError } from "../lib/staleBuild";
import { Empty } from "../ui";

interface Props {
  /** The area's title, for the message. */
  title: string;
  children: ReactNode;
}

interface State {
  error: Error | null;
}

export class AreaBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: unknown): State {
    return { error: error instanceof Error ? error : new Error(String(error)) };
  }

  componentDidCatch(error: unknown, info: ErrorInfo): void {
    console.error(error, info.componentStack);
  }

  render(): ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;
    const { title } = this.props;
    const load = isLoadError(error);
    return (
      <div className="app__loading" role="alert">
        <Empty
          icon="warning"
          title={load ? `Couldn’t load ${title}` : `${title} stopped working`}
          description={
            load
              ? "The studio server may have restarted or been updated. Reload to get the version it runs now."
              : `${error.message || "An unexpected error"}. Reload to start the area again; your work is saved on the server.`
          }
          action={{ label: "Reload", icon: "refresh", variant: "secondary", onClick: () => location.reload() }}
        />
      </div>
    );
  }
}
