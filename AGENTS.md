# OOPBoT agent routing

Full contracts live in `docs/<topic>.md`; this file routes and
keeps only the catastrophic core. Nested `AGENTS.md` files keep
their scope-critical rules in full.

## Catastrophic core (capped: 40 lines) <!-- core: RULE-002 RULE-004 RULE-005 RULE-007 -->

**Experimental status:** OOPBoT is a very small project — an experimental system design heading toward a persistent-agent goal, not a stable product. Sudden and breaking changes can happen at any time, and formats/layouts (including the `~/.oopbot/` home) are not yet stable; do not assume cross-version compatibility. Migrations must still be safe and honest about their downgrade path, but stability promises are not part of the contract yet.

- **The graph Pass Process:**
  1. **Read-Before-Edit:** Before modifying any files, always recursively trace the exact path from repository root to your target directory, reading every `AGENTS.md` document encountered along the parent chain.
  2. **Reflect-and-Update:** Whenever behavior, data design, or functional dependencies are modified, immediately verify and update the nearest subtree `AGENTS.md` to keep rules fresh and aligned. Remove contradiction or staled operational records dynamically, treat it like a skill.

- **Version Lockstep:** Any bump to `package.version` in `Cargo.toml` MUST update `Cargo.lock`, `android/app/src/main/kotlin/termux/TermuxSetup.kt` (`DEFAULT_OOPBOT_VERSION`), and `src/interfaces/host/tests.rs` together.

## Routing: repository

- [RULE-001|repo|always|info] Graph framework -> [docs/repository.md#rule-001repoalwaysinfo-graph-framework](docs/repository.md#rule-001repoalwaysinfo-graph-framework)
- [RULE-002|repo|always|must] Experimental status -> [docs/repository.md#rule-002repoalwaysmust-experimental-status](docs/repository.md#rule-002repoalwaysmust-experimental-status)
- [RULE-003|repo|always|must] Durable hierarchies -> [docs/repository.md#rule-003repoalwaysmust-durable-hierarchies](docs/repository.md#rule-003repoalwaysmust-durable-hierarchies)
- [RULE-004|repo|before-edit|must] Read before edit -> [docs/repository.md#rule-004repobefore-editmust-read-before-edit](docs/repository.md#rule-004repobefore-editmust-read-before-edit)
- [RULE-005|repo|before-merge|must] Reflect and update -> [docs/repository.md#rule-005repobefore-mergemust-reflect-and-update](docs/repository.md#rule-005repobefore-mergemust-reflect-and-update)
- [RULE-006|repo|always|should] Unified section schema -> [docs/repository.md#rule-006repoalwaysshould-unified-section-schema](docs/repository.md#rule-006repoalwaysshould-unified-section-schema)
- [RULE-007|repo|release|must] Version lockstep -> [docs/repository.md#rule-007reporeleasemust-version-lockstep](docs/repository.md#rule-007reporeleasemust-version-lockstep)
- [RULE-008|repo|verification|must] Verification suites -> [docs/repository.md#rule-008repoverificationmust-verification-suites](docs/repository.md#rule-008repoverificationmust-verification-suites)
- [RULE-009|repo|always|info] Child graph index -> [docs/repository.md#rule-009repoalwaysinfo-child-graph-index](docs/repository.md#rule-009repoalwaysinfo-child-graph-index)

## Routing: scopes

- Android: [android/AGENTS.md](android/AGENTS.md) -> [docs/android.md](docs/android.md)
- Rust core: [src/AGENTS.md](src/AGENTS.md) -> [docs/rust-core.md](docs/rust-core.md)
