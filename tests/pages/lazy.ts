import { add } from "./shared";
import "./lazy.css";

/** Records its color at once, so a stylesheet that is still loading would be noticed. */
export function show() {
  const element = add("lazy");
  element.dataset.color = getComputedStyle(element).color;
}
