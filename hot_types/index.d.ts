/** Runs edits in an open page. Only exists while `:app_dev_watch` serves it. */
interface RolldownHot {
  /** What the last run of this module left in `dispose`. */
  readonly data: Record<string, any>;
  /** Runs this module again after an edit of it or of what it imports. */
  accept(callback?: (latest: any) => void): void;
  /** Gets the latest version of an import instead of being run again. */
  accept(specifier: string, callback: (latest: any) => void): void;
  /** Like the above for several imports. Those that did not change are `undefined`. */
  accept(specifiers: readonly string[], callback: (latest: any[]) => void): void;
  /** Cleans up before the module runs again. */
  dispose(callback: (data: Record<string, any>) => void): void;
  /** Reloads the page. */
  invalidate(): void;
}

interface ImportMeta {
  readonly hot?: RolldownHot;
}
