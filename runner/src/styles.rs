//! Splits a bundle's stylesheets into files.
//!
//! Every entry and every module that is imported with `import()` has a list of stylesheets, in the
//! order in which their modules run. Stylesheets that follow each other in every list they are in
//! share a file. Pages that load an entry's files in order then see the same cascade as if the entry
//! had one file, and nothing is written twice.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// Id of a module.
pub type Id = String;

/// The modules of a bundle.
pub trait Modules {
    /// Modules that run before `id`, in order.
    fn imports(&self, id: &str) -> Vec<Id>;
    /// Modules that `id` loads later.
    fn dynamic_imports(&self, id: &str) -> Vec<Id>;
    fn is_stylesheet(&self, id: &str) -> bool;
}

/// Which stylesheets are in which file.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Plan {
    /// Stylesheets of each file, in order.
    pub files: Vec<Vec<Id>>,
    /// Positions in `files` of what each entry needs, by its id.
    pub entries: BTreeMap<Id, Vec<usize>>,
    /// Positions in `files` of what must be loaded before a dynamic import, by the id of its module.
    /// Leaves out what every page that can get there already has.
    pub dynamic: BTreeMap<Id, Vec<usize>>,
}

/// An entry, or a module that is imported with `import()`.
struct Root {
    styles: Vec<Id>,
    targets: Vec<Id>,
}

impl Plan {
    pub fn new(modules: &impl Modules, entries: &[Id]) -> Plan {
        let roots = find_roots(modules, entries);
        let available = available_styles(&roots, entries);
        let mut lists: BTreeMap<(bool, &Id), Vec<&Id>> =
            entries.iter().map(|id| ((false, id), roots[id].styles.iter().collect())).collect();
        for id in roots.values().flat_map(|root| &root.targets) {
            let missing = roots[id].styles.iter().filter(|style| !available[id].contains(*style));
            lists.insert((true, id), missing.collect());
        }
        let (files, positions) = split(lists.values().map(Vec::as_slice));
        let mut plan = Plan { files, ..Default::default() };
        for (((is_dynamic, id), _), files) in lists.iter().zip(positions) {
            let target = if *is_dynamic { &mut plan.dynamic } else { &mut plan.entries };
            if !files.is_empty() {
                target.insert(id.to_string(), files);
            }
        }
        plan
    }
}

fn find_roots(modules: &impl Modules, entries: &[Id]) -> HashMap<Id, Root> {
    let mut roots = HashMap::new();
    let mut pending = entries.to_vec();
    while let Some(id) = pending.pop() {
        if roots.contains_key(&id) {
            continue;
        }
        let order = execution_order(modules, &id);
        let targets: BTreeSet<Id> =
            order.iter().flat_map(|module| modules.dynamic_imports(module)).collect();
        let styles = order.into_iter().filter(|module| modules.is_stylesheet(module)).collect();
        pending.extend(targets.iter().cloned());
        roots.insert(id, Root { styles, targets: targets.into_iter().collect() });
    }
    roots
}

/// Walks imports from `start`, dependencies first.
fn execution_order(modules: &impl Modules, start: &str) -> Vec<Id> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(start.to_string(), false)];
    while let Some((id, is_visited)) = stack.pop() {
        if is_visited {
            order.push(id);
            continue;
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        let imports = modules.imports(&id);
        stack.push((id, true));
        stack.extend(imports.into_iter().rev().map(|import| (import, false)));
    }
    order
}

/// Stylesheets that are loaded by the time a root is, whichever way leads to it.
fn available_styles<'a>(
    roots: &'a HashMap<Id, Root>,
    entries: &[Id],
) -> HashMap<Id, HashSet<&'a Id>> {
    let mut available: HashMap<Id, HashSet<&Id>> =
        entries.iter().map(|entry| (entry.clone(), HashSet::new())).collect();
    let mut pending: VecDeque<Id> = entries.iter().cloned().collect();
    while let Some(id) = pending.pop_front() {
        let Root { styles, targets } = &roots[&id];
        let loaded: HashSet<&Id> = available[&id].iter().copied().chain(styles).collect();
        for target in targets {
            let before = available.get(target);
            let after = before.map_or_else(|| loaded.clone(), |before| before & &loaded);
            if before != Some(&after) {
                available.insert(target.clone(), after);
                pending.push_back(target.clone());
            }
        }
    }
    available
}

/// Cuts `lists` where their neighbors differ. Returns the pieces, and those that make up each list.
fn split<'a>(lists: impl Iterator<Item = &'a [&'a Id]> + Clone) -> (Vec<Vec<Id>>, Vec<Vec<usize>>) {
    let mut places: HashMap<&Id, BTreeMap<usize, usize>> = HashMap::new();
    for (list, styles) in lists.clone().enumerate() {
        for (position, style) in styles.iter().enumerate() {
            places.entry(*style).or_default().insert(list, position);
        }
    }
    let is_joined = |first: &Id, second: &Id| {
        let next: BTreeMap<usize, usize> =
            places[first].iter().map(|(list, position)| (*list, position + 1)).collect();
        next == places[second]
    };
    let mut files: Vec<Vec<Id>> = Vec::new();
    let mut starts: HashMap<&Id, usize> = HashMap::new();
    let positions = lists
        .map(|styles| {
            let pieces = styles.chunk_by(|first, second| is_joined(first, second));
            let position = |piece: &[&'a Id]| {
                *starts.entry(piece[0]).or_insert_with(|| {
                    files.push(piece.iter().map(|id| id.to_string()).collect());
                    files.len() - 1
                })
            };
            pieces.map(position).collect()
        })
        .collect();
    (files, positions)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Module to its imports, of which those with a `?` are dynamic. Stylesheets end in `.css`.
    struct Graph(Vec<(&'static str, &'static str)>);

    impl Graph {
        fn imported(&self, id: &str, is_dynamic: bool) -> Vec<Id> {
            let imports =
                self.0.iter().find(|(module, _)| *module == id).map_or("", |module| module.1);
            let imports = imports.split_whitespace();
            let imports = imports.filter(|import| import.ends_with('?') == is_dynamic);
            imports.map(|import| import.trim_end_matches('?').to_string()).collect()
        }

        /// The files of each entry and dynamic import, as text.
        fn plan(self, entries: &[&str]) -> Vec<String> {
            let entries: Vec<_> = entries.iter().map(ToString::to_string).collect();
            let plan = Plan::new(&self, &entries);
            let describe = |kind: &str, lists: &BTreeMap<Id, Vec<usize>>| -> Vec<String> {
                let files = |files: &Vec<usize>| {
                    let files: Vec<_> =
                        files.iter().map(|file| plan.files[*file].join(" ")).collect();
                    files.join(" | ")
                };
                lists.iter().map(|(id, list)| format!("{kind}{id}: {}", files(list))).collect()
            };
            [describe("", &plan.entries), describe("?", &plan.dynamic)].concat()
        }
    }

    impl Modules for Graph {
        fn imports(&self, id: &str) -> Vec<Id> {
            self.imported(id, false)
        }

        fn dynamic_imports(&self, id: &str) -> Vec<Id> {
            self.imported(id, true)
        }

        fn is_stylesheet(&self, id: &str) -> bool {
            id.ends_with(".css")
        }
    }

    #[test]
    fn plan_one_entry_has_one_file_in_execution_order() {
        // Arrange: styles of a dependency that is imported between two others.
        let graph = Graph(vec![("app", "reset.css button app.css"), ("button", "button.css")]);

        // Act: plan it.
        let plan = graph.plan(&["app"]);

        // Assert: the styles are together, dependencies first.
        assert_eq!(plan, ["app: reset.css button.css app.css"]);
    }

    #[test]
    fn plan_entries_share_files_and_keep_order() {
        // Arrange: two entries, one of which has a style between the shared ones.
        let graph = Graph(vec![
            ("app", "reset.css theme.css button.css app.css"),
            ("admin", "reset.css theme.css admin.css button.css"),
        ]);

        // Act: plan them.
        let plan = graph.plan(&["app", "admin"]);

        // Assert: only what follows each other in both is in one file.
        assert_eq!(
            plan,
            [
                "admin: reset.css theme.css | admin.css | button.css",
                "app: reset.css theme.css | button.css | app.css",
            ]
        );
    }

    #[test]
    fn plan_entries_with_opposite_order_keep_theirs() {
        // Arrange: two entries that import the same styles in a different order.
        let graph = Graph(vec![("app", "a.css b.css"), ("admin", "b.css a.css")]);

        // Act: plan them.
        let plan = graph.plan(&["app", "admin"]);

        // Assert: each has its own order.
        assert_eq!(plan, ["admin: b.css | a.css", "app: a.css | b.css"]);
    }

    #[test]
    fn plan_dynamic_import_loads_what_the_page_lacks() {
        // Arrange: a dynamic import that shares a style with its entry, and leads to another.
        let graph = Graph(vec![
            ("app", "reset.css lazy?"),
            ("lazy", "reset.css lazy.css deep?"),
            ("deep", "reset.css lazy.css deep.css"),
        ]);

        // Act: plan them.
        let plan = graph.plan(&["app"]);

        // Assert: each step loads only its own style.
        assert_eq!(plan, ["app: reset.css", "?deep: deep.css", "?lazy: lazy.css"]);
    }

    #[test]
    fn plan_dynamic_import_loads_what_some_page_lacks() {
        // Arrange: one of two entries already has the style that both load later.
        let graph = Graph(vec![
            ("app", "card.css lazy?"),
            ("admin", "lazy?"),
            ("lazy", "card.css lazy.css"),
        ]);

        // Act: plan them.
        let plan = graph.plan(&["app", "admin"]);

        // Assert: the import names it, in the file that the first entry has.
        assert_eq!(plan, ["app: card.css", "?lazy: card.css | lazy.css"]);
    }

    #[test]
    fn plan_dynamic_cycle_ends() {
        // Arrange: two modules that load each other.
        let graph = Graph(vec![("app", "a?"), ("a", "a.css b?"), ("b", "b.css a?")]);

        // Act: plan them.
        let plan = graph.plan(&["app"]);

        // Assert: `a` is first reached without any style.
        assert_eq!(plan, ["?a: a.css", "?b: b.css"]);
    }
}
