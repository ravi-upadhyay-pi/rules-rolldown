// Applies edits to the modules on a page. Rolldown adds this to the bundle, after its `DevRuntime`.
{
  const runtime = new DevRuntime("");
  /** What each module that ran asked for, by its id. */
  const contexts = new Map();
  class HotContext {
    handlers = [];
    disposers = [];
    constructor(id, data) {
      this.id = id;
      this.data = data;
    }
    accept(deps, callback) {
      const isOwn = deps === undefined || typeof deps === "function";
      this.handlers.push(
        isOwn
          ? { owner: this.id, deps: [this.id], callback: deps, takesList: false }
          : { owner: this.id, deps: [deps].flat(), callback, takesList: Array.isArray(deps) },
      );
    }
    dispose(callback) {
      this.disposers.push(callback);
    }
    invalidate() {
      location.reload();
    }
  }
  runtime.hooks = {
    createModuleHotContext(id) {
      const context = new HotContext(id, contexts.get(id)?.nextData ?? {});
      contexts.set(id, context);
      return context;
    },
    onModuleCacheRemoval() {},
  };
  const handlersOf = (owner, id) =>
    (contexts.get(owner)?.handlers ?? []).filter(({ deps }) => deps.includes(id));
  /**
   * Runs the modules `changed` again, and what imports them up to the modules that accept the edit.
   * Returns false, without running anything, if one of them does not lead to such a module.
   */
  runtime.applyEdit = (changed) => {
    const pending = new Set(changed);
    const outdated = new Set();
    const accepted = new Map();
    const visiting = new Set();
    const accepts = (owner, id) => {
      if (owner !== id && (pending.has(owner) || visiting.has(owner) || outdated.has(owner))) {
        return false;
      }
      const handlers = handlersOf(owner, id);
      if (handlers.length) accepted.set(id, [...new Set([...(accepted.get(id) ?? []), ...handlers])]);
      return handlers.length > 0;
    };
    const visit = (id) => {
      if (visiting.has(id)) return false;
      if (outdated.has(id)) return true;
      outdated.add(id);
      if (accepts(id, id)) return true;
      visiting.add(id);
      const importers = runtime.getImporters(id).filter((importer) => runtime.isExecuted(importer));
      const isHandled =
        importers.length > 0 && importers.every((importer) => accepts(importer, id) || visit(importer));
      visiting.delete(id);
      return isHandled;
    };
    // The page would otherwise load the old code of a module that it only needs later.
    if (!changed.every((id) => runtime.isExecuted(id) && visit(id))) return false;
    if (
      [...accepted].some(([id, handlers]) =>
        handlers.some(({ owner }) => owner !== id && outdated.has(owner)),
      )
    ) {
      return false;
    }
    if (![...outdated].every((id) => runtime.hasFactory(id))) return false;
    for (const id of outdated) {
      const context = contexts.get(id);
      if (!context) continue;
      context.nextData = {};
      const disposers = context.disposers;
      context.disposers = [];
      context.handlers = [];
      for (const dispose of disposers) dispose(context.nextData);
    }
    for (const id of outdated) runtime.removeModuleCache(id);
    const modules = new Map([...accepted.keys()].map((id) => [id, runtime.initModule(id)]));
    for (const { deps, callback, takesList } of new Set([...accepted.values()].flat())) {
      callback?.(takesList ? deps.map((dep) => modules.get(dep)) : modules.get(deps[0]));
    }
    return true;
  };
  globalThis.__rolldown_runtime__ = runtime;
}
