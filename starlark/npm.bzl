"""Reads the package list written by `rolldown-npm lock`."""

def npm_transitive(packages, key):
    """Keys of `key` and everything it depends on, tolerating dependency cycles."""
    seen = {key: True}
    frontier = [key]
    for _ in packages:
        if not frontier:
            break
        found = []
        for current in frontier:
            for dep in packages[current]["deps"].values():
                if dep not in seen:
                    seen[dep] = True
                    found.append(dep)
        frontier = found
    return list(seen)
