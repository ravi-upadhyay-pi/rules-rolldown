import "./shared.css";
import dot from "./dot.svg";

/** Adds an element with `name` as its class, and returns it. */
export function add(name: string): HTMLElement {
  const element = document.createElement("div");
  element.className = `box ${name}`;
  element.dataset.image = dot;
  document.body.append(element);
  return element;
}
