import assert from "node:assert/strict";
import { renderToString } from "react-dom/server";
import { GreetingButton } from "@app/ui";

const html = renderToString(<GreetingButton name="server" />);
assert.match(html, /^<button class="button">Hello, server!/);
