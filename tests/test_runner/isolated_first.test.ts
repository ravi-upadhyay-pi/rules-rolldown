const page = globalThis as Record<string, unknown>;

page["shared"] = "leaked";
document.title = "leaked";
(Array.prototype as unknown as Record<string, unknown>)["leaked"] = true;
