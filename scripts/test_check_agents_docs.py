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

    def test_orphan_docs_file_fails(self):
        tmp = self.copy_tree()
        (tmp / "docs/extra.md").write_text("# Extra\n\nNo rules.\n")
        self.assertTrue(any("orphan" in p for p in gate.check(tmp)))

    def test_foreign_frontmatter_field_fails(self):
        tmp = self.copy_tree()
        path = tmp / "docs/repository.md"
        path.write_text(path.read_text().replace(
            "status: active", "status: active\ngate: always"))
        self.assertTrue(any("frontmatter keys" in p for p in gate.check(tmp)))

    def test_frontmatter_substring_trick_fails(self):
        tmp = self.copy_tree()
        path = tmp / "docs/repository.md"
        path.write_text(path.read_text().replace(
            "scope: repo", "scope: repox"))
        self.assertTrue(any("scope" in p for p in gate.check(tmp)))

    def test_core_one_word_mutation_fails(self):
        tmp = self.copy_tree()
        path = tmp / "AGENTS.md"
        path.write_text(path.read_text().replace(
            "not a stable product", "not a stable platform"))
        self.assertTrue(any("core text" in p for p in gate.check(tmp)))

    def test_docs_core_one_word_mutation_fails(self):
        tmp = self.copy_tree()
        path = tmp / "docs/repository.md"
        path.write_text(path.read_text().replace(
            "not a stable product", "not a stable platform"))
        self.assertTrue(any("core text" in p for p in gate.check(tmp)))

    def test_android_core_one_word_mutation_fails(self):
        for rel in ("android/AGENTS.md", "docs/android.md"):
            with self.subTest(rel=rel):
                tmp = self.copy_tree()
                path = tmp / rel
                path.write_text(path.read_text().replace(
                    "compileSdk = 37", "compileSdk = 38"))
                self.assertTrue(any(
                    "android/AGENTS.md: core text" in p
                    for p in gate.check(tmp)))

    def test_src_core_one_word_mutation_fails(self):
        for rel in ("src/AGENTS.md", "docs/rust-core.md"):
            with self.subTest(rel=rel):
                tmp = self.copy_tree()
                path = tmp / rel
                path.write_text(path.read_text().replace(
                    "no OpenSSL", "some OpenSSL"))
                self.assertTrue(any(
                    "src/AGENTS.md: core text" in p
                    for p in gate.check(tmp)))

    def test_nested_core_marker_missing_fails(self):
        for rel in ("android/AGENTS.md", "src/AGENTS.md"):
            with self.subTest(rel=rel):
                tmp = self.copy_tree()
                path = tmp / rel
                text = path.read_text()
                start = text.index(" <!-- core:")
                end = text.index("-->", start) + len("-->")
                path.write_text(text[:start] + text[end:])
                self.assertTrue(any(
                    f"{rel}: core marker missing" in p
                    for p in gate.check(tmp)))

    def test_core_marker_missing_fails(self):
        tmp = self.copy_tree()
        path = tmp / "AGENTS.md"
        path.write_text(path.read_text().replace(
            " <!-- core: RULE-002 RULE-004 RULE-005 RULE-007 -->", ""))
        self.assertTrue(any("marker" in p for p in gate.check(tmp)))

    def test_cap_fails(self):
        tmp = self.copy_tree()
        path = tmp / "AGENTS.md"
        path.write_text(path.read_text() + "\n" * 20)
        self.assertTrue(any("cap" in p for p in gate.check(tmp)))


if __name__ == "__main__":
    unittest.main()
