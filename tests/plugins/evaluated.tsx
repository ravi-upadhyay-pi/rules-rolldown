// `@node`, `@upper`, and JSX without an import only work with the `evaluate` plugin.
export const sum: string = @node(1 + 2);
export const greeting: string = @upper(hello);
export const view: string = <p>{greeting}</p>;
