/** Throws from a line that compiling moves. */
export function fail(message: string): never {
  throw new Error(message);
}
