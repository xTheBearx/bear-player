"""Exercise module discovery, dependency direction and cycle evidence."""

from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import rust_graph as graph


class Modules(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.write("Cargo.toml", '[package]\nname = "example-project"\n')

    def write(self, path, content=""):
        file = self.root / path
        file.parent.mkdir(exist_ok=True, parents=True)
        file.write_text(content, encoding="utf8")

    def audit(self):
        self.report = graph.audit(self.root)
        self.links = {
            (r["source"], r["target"], r["kind"])
            for r in self.report["edges"]
        }

    def test_repeated_super_grouped_self_renames_and_reexports(self):
        self.write("src/lib.rs", "mod api; mod ui;")
        self.write("src/api/mod.rs", "pub mod codec;")
        self.write("src/api/codec.rs", "use crate::ui::view::draw;")
        self.write("src/ui.rs", "pub mod view;")
        self.write("src/ui/view.rs", """
            use super::super::api::{self as dep, codec::read as load};
            pub use self::local::Local;
            mod local { pub struct Local; }
            pub fn draw() { dep::codec::read(); load(); }
        """)
        self.audit()
        a, b = "lib::ui::view", "lib::api::codec"
        self.assertIn((a, "lib::api", "use"), self.links)
        self.assertIn((a, b, "use"), self.links)
        self.assertIn((a, b, "path"), self.links)
        self.assertIn((a, a + "::local", "reexport"), self.links)
        self.assertEqual(self.report["without_globs"][0]["witness"], [b, a, b])

    def test_wildcards_include_the_origin_and_one_unambiguous_child(self):
        self.write("src/lib.rs", "mod ui;")
        self.write("src/ui.rs", """
            mod panel { use super::*; fn f() { layout::run(); } }
            mod layout { use super::panel::f; }
        """)
        self.audit()
        panel = "lib::ui::panel"
        layout = "lib::ui::layout"
        self.assertIn((panel, "lib::ui", "glob"), self.links)
        self.assertIn((panel, layout, "via_glob"), self.links)
        self.assertEqual(self.report["without_globs"], [])
        self.assertEqual(len(self.report["components"]), 1)

    def test_ambiguous_globs_do_not_guess_between_namesakes(self):
        self.write("src/lib.rs", """
            mod one { pub mod tools {} }
            mod two { pub mod tools {} }
            mod user {
                use super::{one::*, two::*};
                fn f() { tools::work(); }
            }
        """)
        self.audit()
        self.assertEqual(len(self.links), 2)
        self.assertIn(("lib::user", "lib::one", "glob"), self.links)
        self.assertIn(("lib::user", "lib::two", "glob"), self.links)
        self.assertEqual(self.report["unresolved_heads"]["tools"], 1)

    def test_only_code_records_an_edge_and_paths_retain_their_site(self):
        self.write("src/lib.rs", "mod one; mod two;")
        self.write("src/one.rs", """
            pub struct One {
                field: super::two::Thing,
                data: super::two::Other,
            }
        """)
        self.write("src/two.rs", "")
        self.audit()
        self.assertEqual(self.report["edge_count"], 1)
        record = self.report["edges"][0]
        self.assertEqual(record["occurrences"], 2)
        self.assertEqual(record["path"], "super::two::Thing")
        self.assertEqual(record["site"], "src/one.rs:3")

    def test_no_edges_from_declarations_comments_macros_or_strings(self):
        self.write("src/lib.rs", """
            mod other {}
            // use crate::other::fake;
            const TEXT: &str = "crate::other::fake()";
            fn f() { log!(crate::other::fake()); }
        """)
        self.audit()
        self.assertIn("lib::other", self.report["modules"])
        self.assertEqual(self.links, set())

    def test_crates_cfg_alternatives_and_path_attributes(self):
        self.write("src/lib.rs", "pub mod api {}")
        self.write("src/main.rs", """
            #[cfg(windows)]
            #[path = r#"win.rs"#]
            mod platform;
            #[cfg(unix)]
            #[path = "linux.rs"]
            #[allow(dead_code)]
            mod platform;
        """)
        self.write("src/win.rs", "use example_project::api::Win;")
        self.write("src/linux.rs", "use ::example_project::api::Linux;")
        self.write("tests/sample.rs", "fn f() { example_project::api::f(); }")
        self.audit()
        files = self.report["modules"]["bin::platform"]
        self.assertEqual(files, ["src/linux.rs", "src/win.rs"])
        self.assertIn(("test:sample", "lib::api", "path"), self.links)
        row = self.report["edges"][0]
        self.assertEqual(row["source"], "bin::platform")
        self.assertEqual(row["occurrences"], 2)
        self.assertEqual(self.report["coverage"]["issues"], [])

    def test_reports_missing_recursive_and_unvisited_files(self):
        self.write("src/lib.rs", """
            mod missing;
            #[path = "lib.rs"]
            mod cycle;
            include!("raw.rs");
        """)
        self.write("src/raw.rs", "pub const X: i32 = 1;")
        self.audit()
        coverage = self.report["coverage"]
        self.assertEqual(len(coverage["issues"]), 2)
        self.assertEqual(coverage["unvisited"], ["src/raw.rs"])
        self.assertEqual(len(coverage["include_macros"]), 1)

    def test_malformed_sources_do_not_silently_pass_as_complete(self):
        self.write("src/lib.rs", "use crate::;")
        self.audit()
        issues = self.report["coverage"]["issues"]
        self.assertIn("Partial parse of src/lib.rs", issues)

    def test_parser_does_not_fetch_unbundled_grammars(self):
        with patch.object(graph, "version", return_value="1.0"):
            with self.assertRaises(ImportError):
                graph.parser()


class Components(unittest.TestCase):
    def test_one_way_link_keeps_two_cycles_separate(self):
        pairs = ["ab", "ba", "bc", "cd", "de", "ec", "ef"]
        edges = [{"source": a, "target": b} for a, b in pairs]
        groups = graph.cycles(edges)
        members = [g["members"] for g in groups]
        self.assertEqual(members, [list("cde"), list("ab")])
        for row in groups:
            path = row["witness"]
            self.assertEqual(path[0], path[-1])
            for a, b in zip(path, path[1:]):
                self.assertIn(a + b, pairs)

    def test_long_acyclic_chain(self):
        edges = [{"source": i, "target": i + 1} for i in range(2500)]
        self.assertEqual(graph.cycles(edges), [])


if __name__ == "__main__":
    unittest.main()
