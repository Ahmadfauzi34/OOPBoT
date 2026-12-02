#!/usr/bin/env python3
"""Enforce Android Kotlin package layering invariants and a monotonic cycle ratchet.

Rules enforced (all violations fail with exit code 1):
  1. Layer 0 `core/` MUST NOT import any other `io.jeph.oopbot.*` package (except `R`/`BuildConfig`).
  2. Non-UI packages MUST NOT import `io.jeph.oopbot.ui.*` (0 reverse UI imports).
  3. Design System `ui/components/` MUST ONLY import `ui.components.*`, `ui.theme.*`, `core.*`, `syntax.*`, `R`.
  4. Theme `ui/theme/` MUST ONLY import `ui.theme.*`, `core.*`, `R` (plus explicit `allowed_theme_root_imports`).
  5. Non-UI imports of root composition symbols (`AppGraph`, `appGraph`, `MainActivity`) MUST match
     `layering-baseline.json` (`allowed_non_ui_root_imports`) with no new leaks or stale entries.
  6. Mutual package cycles (`A <-> B`) MUST match `layering-baseline.json` (`allowed_mutual_cycles`):
     any newly introduced cycle fails CI; any eliminated cycle must be removed from the baseline.
"""

from __future__ import annotations

import json
import pathlib
import re
import sys
from collections import defaultdict

BASE_PKG = "io.jeph.oopbot"
IMPORT_RE = re.compile(r"^import\s+io\.jeph\.oopbot\.([A-Za-z0-9_.]+)")
IGNORED_ROOT_SYMBOLS = {"R", "BuildConfig"}
COMPONENTS_ALLOWED_TARGETS = {"core", "syntax", "ui.components", "ui.theme"}
THEME_ALLOWED_TARGETS = {"core", "ui.theme"}


def classify_import(sym: str) -> tuple[str, str]:
    """Return (top_level_pkg, two_segment_pkg) for an `io.jeph.oopbot.<sym>` import."""
    segs = sym.split(".")
    if len(segs) == 1:
        return ("(root)", "(root)")
    top = segs[0]
    two = f"{segs[0]}.{segs[1]}" if len(segs) >= 3 else top
    return (top, two)


def main() -> int:
    script_dir = pathlib.Path(__file__).resolve().parent
    android_dir = script_dir.parent
    src_root = android_dir / "app/src/main/kotlin/io/jeph/oopbot"
    baseline_path = script_dir / "layering-baseline.json"

    if not src_root.is_dir():
        print(f"ERROR: Kotlin source root not found: {src_root}", file=sys.stderr)
        return 1

    baseline = json.loads(baseline_path.read_text(encoding="utf-8"))
    allowed_cycles = {tuple(sorted(pair)) for pair in baseline["allowed_mutual_cycles"]}
    allowed_non_ui_root = set(baseline["allowed_non_ui_root_imports"])
    allowed_theme_root = set(baseline["allowed_theme_root_imports"])

    errors: list[str] = []
    pkg_edges: dict[str, set[str]] = defaultdict(set)
    observed_non_ui_root: set[str] = set()
    observed_theme_root: set[str] = set()
    file_count = 0

    for kt in sorted(src_root.rglob("*.kt")):
        file_count += 1
        rel = kt.relative_to(src_root)
        rel_str = rel.as_posix()
        parts = rel.parts[:-1]
        top_pkg = "(root)" if not parts else parts[0]
        sub_pkg = ".".join(parts[:2]) if len(parts) >= 2 else top_pkg

        for line_no, raw_line in enumerate(kt.read_text(encoding="utf-8").splitlines(), 1):
            m = IMPORT_RE.match(raw_line)
            if not m:
                continue
            sym = m.group(1)
            if sym in IGNORED_ROOT_SYMBOLS:
                continue
            target_top, target_two = classify_import(sym)

            if target_top != top_pkg:
                pkg_edges[top_pkg].add(target_top)

            # Rule 1: Layer 0 core/ is a strict zero-dependency leaf.
            if top_pkg == "core" and target_top != "core":
                errors.append(f"[core-leaf] {rel_str}:{line_no} imports {BASE_PKG}.{sym}")

            # Rule 2: No non-UI package may import ui/*.
            if top_pkg not in ("ui", "(root)") and target_top == "ui":
                errors.append(f"[no-non-ui-to-ui] {rel_str}:{line_no} imports {BASE_PKG}.{sym}")

            # Rule 3: Pure Design System (ui/components).
            if sub_pkg == "ui.components":
                allowed = target_top in COMPONENTS_ALLOWED_TARGETS or target_two in COMPONENTS_ALLOWED_TARGETS
                if not allowed:
                    errors.append(f"[pure-components] {rel_str}:{line_no} imports {BASE_PKG}.{sym}")

            # Rule 4: Pure Theme (ui/theme).
            if sub_pkg == "ui.theme":
                if target_top == "(root)":
                    entry = f"{rel_str} -> {sym}"
                    observed_theme_root.add(entry)
                    if entry not in allowed_theme_root:
                        errors.append(f"[pure-theme] {rel_str}:{line_no} imports root symbol {sym}")
                else:
                    allowed = target_top in THEME_ALLOWED_TARGETS or target_two in THEME_ALLOWED_TARGETS
                    if not allowed:
                        errors.append(f"[pure-theme] {rel_str}:{line_no} imports {BASE_PKG}.{sym}")

            # Rule 5: Non-UI root symbol ratchet.
            if top_pkg not in ("ui", "(root)") and target_top == "(root)":
                entry = f"{rel_str} -> {sym}"
                observed_non_ui_root.add(entry)
                if entry not in allowed_non_ui_root:
                    errors.append(f"[no-new-root-import] {rel_str}:{line_no} imports root symbol {sym}")

    # Rule 6: Mutual package cycle ratchet.
    observed_cycles = {
        tuple(sorted((a, b)))
        for a, targets in pkg_edges.items()
        for b in targets
        if a in pkg_edges.get(b, set())
    }
    new_cycles = sorted(observed_cycles - allowed_cycles)
    stale_cycles = sorted(allowed_cycles - observed_cycles)
    stale_non_ui_root = sorted(allowed_non_ui_root - observed_non_ui_root)
    stale_theme_root = sorted(allowed_theme_root - observed_theme_root)

    for a, b in new_cycles:
        errors.append(f"[new-package-cycle] New mutual cycle introduced: {a} <-> {b}")
    for a, b in stale_cycles:
        errors.append(
            f"[stale-baseline] Cycle {a} <-> {b} is gone! Remove it from android/scripts/layering-baseline.json."
        )
    for entry in stale_non_ui_root:
        errors.append(
            f"[stale-baseline] Root import '{entry}' is gone! Remove it from android/scripts/layering-baseline.json."
        )
    for entry in stale_theme_root:
        errors.append(
            f"[stale-baseline] Theme root import '{entry}' is gone! Remove it from android/scripts/layering-baseline.json."
        )

    # Rule 7: Full package-graph DAG acyclicity via Tarjan SCC (forbids 3+ node cycles too once baseline is empty).
    sccs = find_nontrivial_sccs(pkg_edges)
    if not allowed_cycles:
        for scc in sccs:
            errors.append(f"[package-scc-cycle] Non-acyclic package SCC detected: {' -> '.join(scc)}")

    if errors:
        print(f"Android layering check FAILED ({len(errors)} violation(s)):", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print(
        f"Android layering check PASSED ({file_count} files; "
        f"core-leaf=0, non-ui->ui=0, pure-components=0, ratchet-cycles={len(observed_cycles)}, scc-cycles={len(sccs)})"
    )
    return 0


def find_nontrivial_sccs(pkg_edges: dict[str, set[str]]) -> list[list[str]]:
    """Return sorted strongly connected components with > 1 package node using Tarjan's algorithm."""
    nodes = sorted(set(pkg_edges.keys()) | {t for targets in pkg_edges.values() for t in targets})
    index_counter = 0
    indices: dict[str, int] = {}
    lowlink: dict[str, int] = {}
    stack: list[str] = []
    on_stack: set[str] = set()
    sccs: list[list[str]] = []

    def strongconnect(node: str) -> None:
        nonlocal index_counter
        indices[node] = lowlink[node] = index_counter
        index_counter += 1
        stack.append(node)
        on_stack.add(node)
        for nxt in sorted(pkg_edges.get(node, set())):
            if nxt not in indices:
                strongconnect(nxt)
                lowlink[node] = min(lowlink[node], lowlink[nxt])
            elif nxt in on_stack:
                lowlink[node] = min(lowlink[node], indices[nxt])
        if lowlink[node] == indices[node]:
            comp: list[str] = []
            while True:
                w = stack.pop()
                on_stack.remove(w)
                comp.append(w)
                if w == node:
                    break
            if len(comp) > 1:
                sccs.append(sorted(comp))

    for n in nodes:
        if n not in indices:
            strongconnect(n)
    return sorted(sccs)


if __name__ == "__main__":
    raise SystemExit(main())
