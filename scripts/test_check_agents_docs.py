#!/usr/bin/env python3
"""Tests for check-agents-docs.py bijection gate."""
import importlib.util
import pathlib
import shutil
import tempfile
import unittest

HERE = pathlib.Path(__file__).parent
spec = importlib.util.spec_from_file_location(
    "check_agents_docs", HERE / "check-agents-docs.py")
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)
REPO = HERE.parent


class BijectionTest(unittest.TestCase):
    def copy_tree(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        for rel in ("AGENTS.md", "android/AGENTS.md", "src/AGENTS.md"):
            (tmp / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(REPO / rel, tmp / rel)
        shutil.copytree(REPO / "docs", tmp / "docs")
        self.addCleanup(shutil.rmtree, tmp)
        return tmp

    def test_repo_tree_passes(self):
        self.assertEqual(gate.check(REPO), [])

    def test_dropped_pointer_fails(self):
        tmp = self.copy_tree()
        path = tmp / "AGENTS.md"
        lines = [l for l in path.read_text().splitlines()
                 if "RULE-001" not in l]
        path.write_text("\n".join(lines) + "\n")
        self.assertTrue(any("RULE-001" in p for p in gate.check(tmp)))

    def test_broken_anchor_fails(self):
        tmp = self.copy_tree()
        path = tmp / "android/AGENTS.md"
        path.write_text(path.read_text().replace(
            "#rule-010", "#rule-999"))
        self.assertTrue(any("anchor" in p for p in gate.check(tmp)))

    def test_duplicate_id_fails(self):
        tmp = self.copy_tree()
        path = tmp / "docs/android.md"
        path.write_text(path.read_text().replace("RULE-011", "RULE-010", 1))
        self.assertTrue(any("duplicate" in p for p in gate.check(tmp)))

    def test_orphan_doc_heading_fails(self):
        tmp = self.copy_tree()
        path = tmp / "docs/repository.md"
        path.write_text(path.read_text() +
                        "\n## [RULE-999|repo|always|info] Orphan\n\nText.\n")
        self.assertTrue(any("RULE-999" in p for p in gate.check(tmp)))

    def test_cap_fails(self):
        tmp = self.copy_tree()
        path = tmp / "AGENTS.md"
        path.write_text(path.read_text() + "\n" * 20)
        self.assertTrue(any("cap" in p for p in gate.check(tmp)))


if __name__ == "__main__":
    unittest.main()
