import assert from "node:assert/strict";
import { renderToString } from "react-dom/server";
import { GreetingButton } from "@app/ui";

// `plugins` replaces this `t("Hello")` inline before compilation, while `bundle_plugins` supplies
// `virtual:messages` for `@app/ui`.
declare function t(message: string): string;

const label: string = t("Hello");
const html = renderToString(<GreetingButton name={label} />);
assert.equal(label, "Hola");
assert.ok(html.includes("Hello, Hola!"), html);
assert.ok(html.includes("PRESSED"), html);
