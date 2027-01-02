#!/usr/bin/env python3
"""Bijection gate: AGENTS.md pointers <-> docs rule headings.

Checks: unique RULE ids, closed scope/gate/severity enums,
every docs heading pointed to exactly once, every pointer
resolves to a real heading anchor, no orphan docs files,
closed frontmatter schema, AGENTS.md line caps, and the
root catastrophic core matching its docs sections word for
word after whitespace normalization.
Exit 0 pass, 1 mismatch.
"""
import pathlib
import re
import sys

SCOPES = {"repo", "android", "rust-core"}
GATES = {"always", "before-edit", "before-merge", "verification", "release"}
SEVERITIES = {"must", "should", "info"}
ACTORS = {"contributor", "agent", "maintainer", "release"}
CAPS = {"AGENTS.md": 40, "android/AGENTS.md": 45, "src/AGENTS.md": 60}
HEADING = re.compile(
    r"^## \[(RULE-\d+)\|([^|]+)\|([^|]+)\|([^\]]+)\] (.+)$", re.M)
POINTER = re.compile(
    r"\[(RULE-\d+)\|([^|]+)\|([^|]+)\|([^\]]+)\][^\n]*"
    r"\(([^)\s]+\.md)#([^)\s]+)\)")
FRONT = {"topic", "scope", "actor", "source", "status", "summary"}
CORE = re.compile(r"<!-- core: ((?:RULE-\d+ ?)+) -->")


def anchor(heading):
    slug = re.sub(r"[^\w\s-]", "", heading.lower())
    return re.sub(r"\s+", "-", slug.strip())


def norm(text):
    return " ".join(text.split())


def frontmatter(doc, text, problems):
    if not text.startswith("---\n") or "\n---\n" not in text[4:]:
        problems.append(f"{doc.name}: missing frontmatter")
        return {}
    fields = {}
    for line in text[4:].split("\n---\n", 1)[0].splitlines():
        match = re.fullmatch(r"([a-z]+): (.+)", line)
        if not match:
            problems.append(f"{doc.name}: bad frontmatter line {line!r}")
            continue
        key, value = match.groups()
        if key in fields:
            problems.append(f"{doc.name}: duplicate frontmatter {key}")
        fields[key] = value
    if set(fields) != FRONT:
        problems.append(
            f"{doc.name}: frontmatter keys {sorted(fields)} != {sorted(FRONT)}")
    if fields.get("topic") != doc.stem:
        problems.append(f"{doc.name}: topic != file name")
    if fields.get("scope") not in SCOPES:
        problems.append(f"{doc.name}: scope not in enum")
    actors = re.fullmatch(r"\[([a-z, ]+)\]", fields.get("actor", ""))
    if not actors or not set(actors.group(1).split(", ")) <= ACTORS:
        problems.append(f"{doc.name}: actor not in enum")
    if fields.get("status") != "active":
        problems.append(f"{doc.name}: status != active")
    return fields


def sections(text):
    """rule id -> body text under its heading."""
    parts = re.split(r"^## \[(RULE-\d+)\|[^\]]+\] .+$", text, flags=re.M)
    return {parts[i]: parts[i + 1] for i in range(1, len(parts), 2)}


def check(root):
    problems = []
    headings = {}  # id -> (file, anchor, meta)
    bodies = {}
    docs_dir = root / "docs"
    files = sorted(p for p in docs_dir.iterdir() if p.is_file()) \
        if docs_dir.is_dir() else []
    if not files:
        problems.append("no docs files")
    for doc in files:
        if doc.suffix != ".md":
            problems.append(f"{doc.name}: orphan non-markdown docs file")
            continue
        text = doc.read_text()
        fields = frontmatter(doc, text, problems)
        found = HEADING.findall(text)
        if not found:
            problems.append(f"{doc.name}: orphan docs file, no rule headings")
        bodies.update(sections(text))
        for rid, scope, gate, sev, title in found:
            if rid in headings:
                problems.append(f"duplicate rule id {rid}")
            for value, allowed, name in (
                    (scope, SCOPES, "scope"), (gate, GATES, "gate"),
                    (sev, SEVERITIES, "severity")):
                if value not in allowed:
                    problems.append(f"{rid}: {name} {value!r} not in enum")
            if scope != fields.get("scope"):
                problems.append(f"{rid}: scope != frontmatter scope")
            full = f"[{rid}|{scope}|{gate}|{sev}] {title}"
            headings[rid] = (doc, anchor(full), (scope, gate, sev))
    pointed = {}
    pointed_docs = set()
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
            pointed_docs.add(doc.name)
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
    for doc in files:
        if doc.suffix == ".md" and doc.name not in pointed_docs:
            problems.append(f"{doc.name}: orphan docs file, never pointed to")
    core_check(root, bodies, problems)
    return problems


def core_check(root, bodies, problems):
    text = (root / "AGENTS.md").read_text()
    marker = CORE.search(text)
    if not marker:
        problems.append("AGENTS.md: catastrophic core marker missing")
        return
    ids = marker.group(1).split()
    section = re.search(
        r"^## Catastrophic core.*?\n(.*?)^## Routing", text, re.M | re.S)
    if not section:
        problems.append("AGENTS.md: catastrophic core section missing")
        return
    missing = [rid for rid in ids if rid not in bodies]
    if missing:
        problems.append(f"core ids without docs section: {missing}")
        return
    want = norm(" ".join(bodies[rid] for rid in ids))
    if norm(section.group(1)) != want:
        problems.append("catastrophic core text != docs sections " + " ".join(ids))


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
