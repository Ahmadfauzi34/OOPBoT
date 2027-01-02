#!/usr/bin/env python3
"""Bijection gate: AGENTS.md pointers <-> docs rule headings.

Checks: unique RULE ids, closed scope/gate/severity enums,
every docs heading pointed to exactly once, every pointer
resolves to a real heading anchor, no orphan docs files,
frontmatter topic fields, AGENTS.md line caps.
Exit 0 pass, 1 mismatch.
"""
import pathlib
import re
import sys

SCOPES = {"repo", "android", "rust-core"}
GATES = {"always", "before-edit", "before-merge", "verification", "release"}
SEVERITIES = {"must", "should", "info"}
CAPS = {"AGENTS.md": 40, "android/AGENTS.md": 45, "src/AGENTS.md": 60}
HEADING = re.compile(
    r"^## \[(RULE-\d+)\|([^|]+)\|([^|]+)\|([^\]]+)\] (.+)$", re.M)
POINTER = re.compile(
    r"\[(RULE-\d+)\|([^|]+)\|([^|]+)\|([^\]]+)\][^\n]*"
    r"\(([^)\s]+\.md)#([^)\s]+)\)")
FRONT = ("topic:", "scope:", "gate:", "severity:", "actor:",
         "source:", "status:", "summary:")


def anchor(heading):
    slug = re.sub(r"[^\w\s-]", "", heading.lower())
    return re.sub(r"\s+", "-", slug.strip())


def check(root):
    problems = []
    headings = {}  # id -> (file, anchor, meta)
    docs = sorted((root / "docs").glob("*.md"))
    if not docs:
        problems.append("no docs/*.md files")
    for doc in docs:
        text = doc.read_text()
        if not text.startswith("---\n"):
            problems.append(f"{doc.name}: missing frontmatter")
        else:
            head = text.split("---", 2)[1]
            for field in FRONT:
                if field not in head:
                    problems.append(f"{doc.name}: frontmatter lacks {field}")
        for rid, scope, gate, sev, title in HEADING.findall(text):
            if rid in headings:
                problems.append(f"duplicate rule id {rid}")
            for value, allowed, name in (
                    (scope, SCOPES, "scope"), (gate, GATES, "gate"),
                    (sev, SEVERITIES, "severity")):
                if value not in allowed:
                    problems.append(f"{rid}: {name} {value!r} not in enum")
            full = f"[{rid}|{scope}|{gate}|{sev}] {title}"
            headings[rid] = (doc, anchor(full), (scope, gate, sev))
    pointed = {}
    for rel, cap in CAPS.items():
        path = root / rel
        text = path.read_text()
        if len(text.splitlines()) > cap:
            problems.append(f"{rel}: {len(text.splitlines())} lines > cap {cap}")
        for rid, scope, gate, sev, target, frag in POINTER.findall(text):
            if rid in pointed:
                problems.append(f"{rid}: pointed to more than once")
            pointed[rid] = rel
            if rid not in headings:
                problems.append(f"{rid}: pointer in {rel} has no docs heading")
                continue
            doc, want_anchor, meta = headings[rid]
            if (scope, gate, sev) != meta:
                problems.append(f"{rid}: pointer metadata != heading metadata")
            resolved = (path.parent / target).resolve()
            if resolved != doc.resolve():
                problems.append(f"{rid}: pointer target {target} != {doc.name}")
            if frag != want_anchor:
                problems.append(f"{rid}: anchor {frag} != {want_anchor}")
    for rid in headings:
        if rid not in pointed:
            problems.append(f"{rid}: docs heading has no AGENTS.md pointer")
    return problems


def main():
    root = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path(".")
    problems = check(root)
    if problems:
        print("\n".join(f"FAIL {p}" for p in problems))
        return 1
    print("PASS agents-docs bijection")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
