type Evaluated = string;

declare const h: (tag: string, props: unknown, ...children: unknown[]) => string;

declare namespace JSX {
  type Element = string;
  interface IntrinsicElements {
    [name: string]: object;
  }
}
