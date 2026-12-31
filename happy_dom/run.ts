// Runs the tests of a bundle, each in a window and a JavaScript context of its own.

import { existsSync, readFileSync } from "node:fs";
import { SourceMap, isBuiltin } from "node:module";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import vm from "node:vm";
import { BrowserErrorCaptureEnum, Window } from "happy-dom";

const ORIGIN = "http://localhost/";

/** Globals of Node that tests and their packages use, and that browsers do not have. */
const NODE_GLOBALS = {
  Buffer,
  MessageChannel,
  MessagePort,
  // `Buffer` extends this one, so checks such as `instanceof Uint8Array` need it.
  Uint8Array,
  clearImmediate,
  process,
  setImmediate,
  structuredClone,
};

const [directory = ".", ...entries] = process.argv.slice(2);
const root = pathToFileURL(join(directory, "/")).href;

/** Errors that nothing in the running test handled. */
let unhandled: unknown[] = [];
process.on("unhandledRejection", (error) => unhandled.push(error));
process.on("uncaughtException", (error) => unhandled.push(error));
Error.prepareStackTrace = prepareStackTrace;

/** A window with the modules that were loaded into it. */
class Page {
  readonly window = new Window({
    console,
    settings: {
      errorCapture: BrowserErrorCaptureEnum.tryAndCatch,
      fetch: { virtualServers: [{ url: ORIGIN, directory }] },
    },
    url: ORIGIN,
  });
  readonly #modules = new Map<string, vm.Module>();
  /** Node links one graph of modules at a time. */
  #linked: Promise<unknown> = Promise.resolve();

  constructor(entry: string) {
    Object.assign(this.window, NODE_GLOBALS, { global: this.window });
    const nativeFetch = this.window.fetch.bind(this.window);
    const RequestCtor = this.window.Request;
    this.window.fetch = (input, init) => nativeFetch(mapFetchInput(input, RequestCtor), init);
    // Node only applies source maps to errors of its own context.
    const context = this.window as unknown as vm.Context;
    vm.runInContext("Error", context).prepareStackTrace = prepareStackTrace;
    this.window.addEventListener("error", (event) => {
      unhandled.push((event as unknown as ErrorEvent).error ?? event);
    });
    this.window.document.body.innerHTML = '<div id="root"></div>';
    const style = this.window.document.createElement("style");
    style.textContent = readStyles(join(directory, `${entry}.css`));
    if (style.textContent) this.window.document.head.append(style);
  }

  async import(specifier: string, importer: string): Promise<vm.Module> {
    const module = await this.#load(specifier, importer);
    const linked = this.#linked.then(async () => {
      if (module.status === "unlinked") {
        await module.link((dependency, { identifier }) => this.#load(dependency, identifier));
      }
    });
    this.#linked = linked.catch(() => {});
    await linked;
    await module.evaluate();
    return module;
  }

  async #load(specifier: string, importer: string): Promise<vm.Module> {
    const id = isBuiltin(specifier) ? specifier : new URL(specifier, importer).href;
    let module = this.#modules.get(id);
    if (!module) {
      module = isBuiltin(id) ? await this.#builtin(id) : this.#file(id);
      // Another import may have been faster while a built-in module was loading.
      module = this.#modules.get(id) ?? module;
      this.#modules.set(id, module);
    }
    return module;
  }

  #file(url: string): vm.Module {
    return new vm.SourceTextModule(readFileSync(fileURLToPath(url), "utf8"), {
      context: this.window as unknown as vm.Context,
      identifier: url,
      importModuleDynamically: (specifier) => this.import(specifier, url),
      initializeImportMeta: (meta) => {
        meta.url = url;
      },
    });
  }

  async #builtin(id: string): Promise<vm.Module> {
    const exports: Record<string, unknown> = await import(id);
    return new vm.SyntheticModule(
      Object.keys(exports),
      function () {
        for (const [name, value] of Object.entries(exports)) this.setExport(name, value);
      },
      { context: this.window as unknown as vm.Context, identifier: id },
    );
  }
}

const sourceMaps = new Map<string, SourceMap | undefined>();

function mapBundleUrl(raw: string): string {
  if (!raw.startsWith("file:")) return raw;
  const normalized = new URL(raw).href;
  return normalized.startsWith(root) ? ORIGIN + normalized.slice(root.length) : raw;
}

function mapFetchInput(
  input: Parameters<Window["fetch"]>[0],
  RequestCtor: typeof Window.prototype.Request,
): Parameters<Window["fetch"]>[0] {
  if (typeof input === "string") return mapBundleUrl(input);
  if ("url" in input) {
    const mapped = mapBundleUrl(input.url);
    return mapped === input.url
      ? input
      : new RequestCtor(mapped, input as unknown as ConstructorParameters<typeof RequestCtor>[1]);
  }
  const mapped = mapBundleUrl(input.href);
  return mapped === input.href ? input : mapped;
}

function prepareStackTrace(error: unknown, trace: unknown[]): string {
  return [String(error), ...trace.map((site) => mapPosition(String(site)))].join("\n    at ");
}

/** Replaces the position in a line of a stack, such as `file:///…/a.mjs:1:2`, with the original. */
function mapPosition(site: string): string {
  return site.replace(/(file:\/\/\/[^\n)]+?):(\d+):(\d+)/, (position, url: string, line, column) => {
    if (!sourceMaps.has(url)) {
      const file = `${fileURLToPath(url)}.map`;
      const map = existsSync(file) ? new SourceMap(JSON.parse(readFileSync(file, "utf8"))) : undefined;
      sourceMaps.set(url, map);
    }
    const entry = sourceMaps.get(url)?.findEntry(Number(line) - 1, Number(column) - 1);
    if (!entry || !("originalSource" in entry)) return position;
    return `${entry.originalSource}:${entry.originalLine + 1}:${entry.originalColumn + 1}`;
  });
}

/** Reads a stylesheet and the ones of the bundle that it imports. */
function readStyles(file: string): string {
  if (!existsSync(file)) return "";
  const imported = /^@import "([^":]+)";\n?/gm;
  return readFileSync(file, "utf8").replace(imported, (_, path) => readStyles(join(file, "..", path)));
}

/** Runs a test and returns the errors it failed with. */
async function run(entry: string): Promise<unknown[]> {
  unhandled = [];
  const page = new Page(entry);
  try {
    await page.import(`./${entry}.mjs`, root);
    // Node reports a rejection after the tasks in which something could still handle it.
    await new Promise((resolve) => setImmediate(() => setImmediate(resolve)));
  } catch (error) {
    unhandled.unshift(error);
  }
  await page.window.happyDOM.close();
  return unhandled;
}

let running: string | undefined;
process.on("exit", () => {
  if (!running) return;
  console.error(`${running} waits for something that never happens`);
  process.exitCode = 1;
});
let failed = 0;
for (const entry of entries) {
  running = entry;
  const errors = await run(entry);
  if (errors.length > 0) failed++;
  for (const error of errors) console.error(`${entry} failed:`, error);
}
running = undefined;
// Message ports that packages leave open would keep Node running.
process.exit(failed > 0 ? 1 : 0);
