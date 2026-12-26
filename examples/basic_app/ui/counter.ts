// Private to `:ui`, which does not export it.
let presses = 0;

export function countPress(): number {
  presses += 1;
  return presses;
}
