import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { GreetingButton } from "@app/ui";

const root = document.getElementById("root")!;
flushSync(() => createRoot(root).render(<GreetingButton name="browser" />));

// Simulated DOMs do not compute layout, so only a real browser reports a width.
const button = root.querySelector("button")!;
if (button.getBoundingClientRect().width < 50) throw new Error("the button has no layout");
if (getComputedStyle(button).paddingLeft !== "24px") throw new Error("the stylesheet did not load");
