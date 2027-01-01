"""Inventory Rust module references and show cycles with source evidence."""

import argparse
from collections import Counter, defaultdict, deque
from dataclasses import dataclass
from importlib.metadata import version
import json
from pathlib import Path
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PATHS = {"scoped_identifier", "scoped_type_identifier"}
SCOPES = {"source_file", "declaration_list"}
QUERY = """
[(mod_item) (use_declaration) (scoped_identifier)
 (scoped_type_identifier) (macro_invocation)] @item
"""


def parser():
    # Newer grammar packs can download parsers. Require the bundled one.
    if version("tree-sitter-language-pack") != "0.13.0":
        raise ImportError("Install the pinned Bear Design parser requirements")
    from tree_sitter import Query, QueryCursor
    from tree_sitter_language_pack import get_parser

    rust = get_parser("rust")
    return rust, QueryCursor(Query(rust.language, QUERY))


def targets(root):
    yield "lib", root / "src/lib.rs"
    yield "bin", root / "src/main.rs"
    yield "build", root / "build.rs"
    groups = [("test", "tests"), ("example", "examples"), ("bin", "src/bin")]
    for kind, folder in groups:
        base = root / folder
        for file in sorted(base.glob("*.rs")):
            yield f"{kind}:{file.stem}", file
        for file in sorted(base.glob("*/main.rs")):
            yield f"{kind}:{file.parent.name}", file


def field(node, name):
    return node.child_by_field_name(name)


def text(node):
    return node.text.decode("utf-8").removeprefix("r#")


def parts(node):
    if node is None:
        return ()
    if node.type in PATHS:
        prefix = field(node, "path")
        scope = parts(prefix) if prefix else ("",)
        return (*scope, text(field(node, "name")))
    return (text(node),)


def imports(node, prefix=()):
    """Expand nested use lists, retaining renames and wildcard origins."""
    if node.type == "use_list":
        for child in node.named_children:
            yield from imports(child, prefix)
    elif node.type == "scoped_use_list":
        scope = prefix + parts(field(node, "path"))
        yield from imports(field(node, "list"), scope)
    elif node.type == "use_as_clause":
        path = prefix + parts(field(node, "path"))
        yield path, text(field(node, "alias"))
    elif node.type == "use_wildcard":
        path = node.named_child(0) if node.named_child_count else None
        yield prefix + parts(path) + ("*",), None
    elif node.type not in ("line_comment", "block_comment"):
        yield prefix + parts(node), None


def attribute_path(attr):
    if not attr or attr.has_error or not field(attr, "value"):
        return None
    if text(attr.named_child(0)) != "path":
        return None
    literal = field(attr, "value")
    if literal.type == "raw_string_literal" and literal.named_child_count:
        return text(literal.named_child(0))
    return text(literal).strip('"')


def override(node):
    previous = node.prev_named_sibling
    valid = {"line_comment", "block_comment", "attribute_item"}
    while previous and previous.type in valid:
        if previous.type == "attribute_item":
            if path := attribute_path(previous.named_child(0)):
                return path
        previous = previous.prev_named_sibling
    return None


def inline_scope(node):
    """Ignore path fragments already owned by a use list or larger path."""
    if node.type in PATHS and node.parent.type in PATHS:
        return None
    names = []
    parent = node.parent
    while parent:
        if parent.type in ("use_declaration", "visibility_modifier"):
            return None
        if parent.type == "mod_item":
            names.append(text(field(parent, "name")))
        parent = parent.parent
    return tuple(reversed(names))


@dataclass(frozen=True)
class Reference:
    owner: tuple
    site: str
    kind: str
    route: tuple
    alias: str | None = None


def uses(node, owner, site):
    exported = node.named_child(0).type == "visibility_modifier"
    kind = "reexport" if exported else "use"
    for path, name in imports(field(node, "argument")):
        if path[-1] == "*":
            yield Reference(owner, site, "glob", path)
            continue
        if len(path) > 1 and path[-1] == "self":
            path = path[:-1]
        alias = name or path[-1]
        if node.parent.type not in SCOPES or alias == "_":
            alias = None
        yield Reference(owner, site, kind, path, alias)


def label(path):
    return "::".join(path)


class Inventory:
    """Keep crate roots distinct and fold cfg alternatives by logical name."""

    def __init__(self, root):
        self.root = root.resolve()
        self.parser, self.query = parser()
        self.files = defaultdict(set)
        self.references = []
        self.issues = []
        self.includes = []
        self.seen = set()

    def collect(self):
        for name, file in targets(self.root):
            if file.is_file():
                self.read((name,), file, ())
        return self

    def read(self, owner, file, ancestors):
        file = file.resolve()
        if not file.is_relative_to(self.root) or file in ancestors:
            self.issues.append(f"Outside root or recursive {label(owner)}")
            return
        if (owner, file) in self.seen:
            return
        self.seen.add((owner, file))
        relative = file.relative_to(self.root).as_posix()
        self.files[owner].add(relative)
        tree = self.parser.parse(file.read_bytes())
        if tree.root_node.has_error:
            self.issues.append(f"Partial parse of {relative}")
        nodes = self.query.captures(tree.root_node).get("item", [])
        for node in sorted(nodes, key=lambda n: n.start_byte):
            if not node.has_error:
                self.inspect(node, owner, (*ancestors, file))

    def inspect(self, node, owner, stack):
        scope = inline_scope(node)
        if scope is None:
            return
        file = stack[-1].relative_to(self.root).as_posix()
        site = f"{file}:{node.start_point.row + 1}"
        module = owner + scope
        if node.type == "mod_item":
            self.module(node, (module, scope), stack, site)
        elif node.type == "use_declaration":
            self.references.extend(uses(node, module, site))
        elif node.type in PATHS:
            self.references.append(Reference(module, site, "path", parts(node)))
        elif text(field(node, "macro")) == "include":
            self.includes.append(f"{site} {text(node)}")

    def module(self, node, location, stack, site):
        owner, scope = location
        file = stack[-1]
        name = text(field(node, "name"))
        child = (*owner, name)
        if field(node, "body"):
            self.files[child].add(file.relative_to(self.root).as_posix())
            return
        base = file.parent
        if len(stack) > 1 and file.name != "mod.rs":
            base /= file.stem
        base = base.joinpath(*scope)
        if path := override(node):
            candidates = [(base if scope else file.parent) / path]
        else:
            candidates = [base / f"{name}.rs", base / name / "mod.rs"]
        matches = [p for p in candidates if p.is_file()]
        if len(matches) != 1:
            self.issues.append(f"Ambiguous or missing {label(child)} at {site}")
            return
        self.read(child, matches[0], stack)


def library(root):
    manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf8"))
    name = manifest.get("lib", {}).get("name") or manifest["package"]["name"]
    return name.replace("-", "_")


def prefix(owner, route, lib):
    """Normalize Rust 2018+ paths without guessing the owner of a symbol."""
    if route[0] == "":
        if route[1:2] != (lib,):
            return ()
        route = route[1:]
    if route[0] == lib and owner[0] != "lib":
        return ("lib",) + route[1:]
    if route[0] == "crate":
        return owner[:1] + route[1:]
    if route[0] == "self":
        return owner + route[1:]
    if route[0] != "super":
        return owner + route
    return ancestor(owner, route)


def ancestor(owner, route):
    while route[:1] == ("super",):
        if len(owner) == 1:
            return ()
        owner, route = owner[:-1], route[1:]
    return owner + route


class Resolver:
    def __init__(self, source):
        self.modules = source.files
        self.lib = library(source.root)
        self.aliases = defaultdict(set)
        self.origins = defaultdict(set)
        self.index(source.references)

    def direct(self, ref):
        path = prefix(ref.owner, ref.route, self.lib)
        first = ref.route[0]
        if first in ("crate", "self", "super", "", self.lib):
            return path
        if (*ref.owner, first) in self.modules:
            return path
        aliases = self.aliases.get((ref.owner, first), ())
        if len(aliases) == 1:
            return next(iter(aliases)) + ref.route[1:]
        return ()

    def index(self, references):
        named = [ref for ref in references if ref.alias]
        changed = True
        while changed:
            changed = False
            for ref in named:
                path = self.direct(ref)
                key = (ref.owner, ref.alias)
                if path in self.modules and path not in self.aliases[key]:
                    self.aliases[key].add(path)
                    changed = True
        for ref in references:
            if ref.kind == "glob":
                target = self.direct(ref)[:-1]
                if target in self.modules:
                    self.origins[ref.owner].add(target)

    def resolve(self, ref):
        route = self.direct(ref)
        kind = ref.kind
        if not route:
            candidates = self.origins.get(ref.owner, ())
            sources = [
                m for m in candidates if (*m, ref.route[0]) in self.modules
            ]
            if len(sources) != 1:
                return None
            route = sources[0] + ref.route
            kind = "via_glob"
        while route and route not in self.modules:
            route = route[:-1]
        return (route, kind) if route else None


def edges(source):
    resolver = Resolver(source)
    unknown = Counter()
    found = {}
    for ref in source.references:
        match = resolver.resolve(ref)
        if match is None:
            unknown[ref.route[0] or ref.route[1]] += 1
            continue
        target, kind = match
        if target == ref.owner:
            continue
        key = (label(ref.owner), label(target), kind)
        if key not in found:
            found[key] = {
                "source": key[0],
                "target": key[1],
                "kind": kind,
                "site": ref.site,
                "path": label(ref.route),
                "occurrences": 0,
            }
        found[key]["occurrences"] += 1
    return [found[k] for k in sorted(found)], unknown


def postorder(graph):
    """Iterative DFS so a long import chain cannot exhaust Python's stack."""
    visited = set()
    order = []
    for node in sorted(graph):
        if node in visited:
            continue
        visited.add(node)
        stack = [(node, iter(sorted(graph[node])))]
        while stack:
            child = next(stack[-1][1], None)
            if child is None:
                order.append(stack.pop()[0])
            elif child not in visited:
                visited.add(child)
                stack.append((child, iter(sorted(graph[child]))))
    return order


def groups(graph):
    """Kosaraju's second pass follows incoming references."""
    reverse = defaultdict(set)
    for node, neighbors in graph.items():
        for neighbor in neighbors:
            reverse[neighbor].add(node)
    visited = set()
    for node in reversed(postorder(graph)):
        if node in visited:
            continue
        group = {node}
        pending = [node]
        while pending:
            neighbors = reverse[pending.pop()] - visited - group
            pending.extend(neighbors)
            group.update(neighbors)
        visited.update(group)
        if len(group) > 1:
            yield group


def backtrack(parent, start, node):
    path = [start, node]
    while path[-1] != start:
        path.append(parent[path[-1]])
    return path[::-1]


def witness(group, graph):
    """Find a shortest nonempty path back to the first member."""
    start = min(group)
    parent = {start: None}
    pending = deque([start])
    while pending:
        node = pending.popleft()
        for child in sorted(graph[node] & group):
            if child == start:
                return backtrack(parent, start, node)
            if child not in parent:
                pending.append(child)
                parent[child] = node
    raise ValueError("Component has no return path")


def cycles(records):
    graph = defaultdict(set)
    for row in records:
        graph[row["source"]].add(row["target"])
        graph.setdefault(row["target"], set())
    components = [
        {"members": sorted(group), "witness": witness(group, graph)}
        for group in groups(graph)
    ]
    return sorted(components, key=lambda c: (-len(c["members"]), c["members"]))


def coverage(source):
    root = source.root
    scanned = {path for _, path in source.seen}
    files = set(root.glob("build.rs"))
    for directory in ("src", "examples", "tests"):
        files.update((root / directory).rglob("*.rs"))
    return {
        "scanned_files": len(scanned),
        "unvisited": sorted(
            p.relative_to(root).as_posix() for p in files - scanned
        ),
        "include_macros": sorted(source.includes),
        "issues": sorted(source.issues),
        "references": len(source.references),
    }


def audit(root):
    source = Inventory(root).collect()
    if not source.files:
        raise ValueError("No conventional Rust targets found")
    records, unresolved = edges(source)
    pairs = {(r["source"], r["target"]) for r in records}
    implied = {"glob", "via_glob"}
    explicit = [r for r in records if r["kind"] not in implied]
    return {
        "modules": {label(k): sorted(v) for k, v in source.files.items()},
        "coverage": coverage(source),
        "unresolved_heads": unresolved,
        "edge_count": len(pairs),
        "edges": records,
        "components": cycles(records),
        "without_globs": cycles(explicit),
    }


def display(report):
    data = report["coverage"]
    files = data["scanned_files"]
    n = len(report["modules"])
    print(f"{files} Rust files, {n} modules, {report['edge_count']} edges")
    skipped = sum(report["unresolved_heads"].values())
    print(f"Skipped or external paths: {skipped}")
    for key in ("issues", "unvisited", "include_macros"):
        for value in data[key]:
            print(f"{key}: {value}")
    for key in ("components", "without_globs"):
        components = report[key]
        print(f"{key}: {len(components)} groups with cycles")
        for group in components:
            chain = " → ".join(group["witness"])
            print(f"  {len(group['members'])} modules, {chain}")
    print("Static references across configurations. See docs/MODULES.md.")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--json", action="store_true", help="emit all evidence")
    args = cli.parse_args()
    try:
        report = audit(ROOT)
    except (ImportError, OSError, ValueError, LookupError) as error:
        print(f"Cannot inventory Rust modules: {error}", file=sys.stderr)
        return 2
    if args.json:
        json.dump(report, sys.stdout, sort_keys=True, indent=2)
        print()
    else:
        display(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
