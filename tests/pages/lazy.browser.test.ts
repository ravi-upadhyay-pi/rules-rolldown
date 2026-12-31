import { add } from "./shared";

const colorOf = (element: Element) => getComputedStyle(element).color;
const expect = (actual: unknown, expected: unknown) => {
  if (actual !== expected) throw new Error(`expected ${expected}, got ${actual}`);
};

const before = add("lazy");
expect(colorOf(before), "rgb(1, 1, 1)");

// Importing twice at once loads the stylesheet once, and both wait for it.
const modules = await Promise.all([import("./lazy"), import("./lazy")]);
expect(colorOf(before), "rgb(3, 3, 3)");
for (const { show } of modules) show();
for (const element of document.querySelectorAll<HTMLElement>(".lazy[data-color]")) {
  expect(element.dataset.color, "rgb(3, 3, 3)");
}
const links = [...document.querySelectorAll<HTMLLinkElement>("link[rel=stylesheet]")];
expect(new Set(links.map((link) => link.href)).size, links.length);
