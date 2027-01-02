---
topic: android
scope: android
gate: always
severity: must
actor: [contributor, agent, maintainer, release]
source: AGENTS.md before PR1 (commit/PR history)
status: active
summary: Android workspace contracts moved verbatim from android/AGENTS.md.
---

# android

## [RULE-010|android|always|info] Purpose

Gradle multi-component Android workspace building the OOPBoT Jetpack Compose app (`:app`), bundling the TypeScript Termux helper assets (`android/host`), compiling native C/C++ libraries (`oopbot-syntax`, `oopbot-llama`, `oopbot-opencl-probe`), and packaging the Rust `liboopbot.so` JNI core (`arm64-v8a` only; x86_64 support is the Termux engine binary, not the APK).

## [RULE-011|android|always|info] Ownership: Gradle configuration and quality rules

- **Gradle Configuration & Quality Rules:** `android/settings.gradle.kts`, `android/gradle.properties`, `android/config/detekt.yml`, `android/.editorconfig`.

## [RULE-012|android|always|info] Ownership: application module build

- **Application Module Build:** `android/app/build.gradle.kts`, `android/app/proguard-rules.pro`, `android/app/litertlm-rules.pro`.

## [RULE-013|android|always|info] Ownership: build variants

- **Build Variants:** `android/app/src/debug/` (`.debug` suffix, `OOPBoT Dev`) vs `android/app/src/release/` (`TermuxBuild` isolation).

## [RULE-014|android|always|info] Ownership: release and test scripts

- **Release & Test Scripts:** `android/scripts/` (`emulator-llm.sh`, `sign-release-apk.sh`, `sign-play-bundle.sh`, `upload-play-bundle.sh`, `ssh-test-host/`).

## [RULE-015|android|before-edit|must] Toolchain and SDK pins

- **Toolchain & SDK Pins:** Java 21 toolchain (`VERSION_21`), `compileSdk = 37`, `targetSdk = 37`, `minSdk = 29`, `ndkVersion = "30.0.16248370"`, `cmake = 4.1.2`, ABI filter `arm64-v8a` only.

## [RULE-016|android|before-edit|must] Debug vs release coexistence

- **Debug vs Release Coexistence:** `debug` builds MUST use `applicationIdSuffix = ".debug"`, `isPseudoLocalesEnabled = true`, and separate `TermuxBuild` folder/port constants (`src/debug/.../TermuxBuild.kt` vs `src/release/.../TermuxBuild.kt`) so OOPBoT Dev never collides with a release install inside Termux.

## [RULE-017|android|release|must] R8 full mode and reflection keep rules

- **R8 Full Mode & Reflection Keep Rules:** Release builds (`.github/workflows/build-termux.yml` -> `:app:assembleRelease` + `android/scripts/sign-release-apk.sh`) run `isMinifyEnabled = true`, `isShrinkResources = true`, and `android.enableR8.fullMode=true`. `proguard-rules.pro` strips `Log.v`/`Log.d` calls in release (`-assumenosideeffects`) and keeps C/C++ JNI bridges (`TreeSitter`, `OpenClProbe`, `LlamaServer`), while `litertlm-rules.pro` keeps `com.google.ai.edge.litertlm.**` and `OopbotBridge`.

## [RULE-018|android|verification|must] Detekt completeness gate

- **Detekt Completeness Gate:** `detektDebug` MUST compile cleanly with zero `"compiler errors found during analysis"` (classpath explicitly includes `compileDebugKotlin` and `compileDebugJavaWithJavac` for AIDL types).

## [RULE-019|android|verification|must] Static and unit gate parity

- **Static & Unit Gate Parity:** CI (`.github/workflows/android-test.yml`) requires `python3 scripts/check-layering.py`, `ktlintCheck`, `detektDebug`, `detektDebugUnitTest`, `testDebugUnitTest`, `:app:compileDebugKotlin` with `-Poopbot.composeReports=true` (verified by `android/scripts/check-compose-reports.py`), and `pnpm run check` in `android/host` to pass.

## [RULE-020|android|verification|should] Work guidance: Compose stability diagnosis

- Use `gradle -Poopbot.composeReports=true :app:compileReleaseKotlin` locally when diagnosing Compose stability or skippability regressions.

## [RULE-021|android|before-edit|must] Work guidance: localized UI strings

- Never hardcode user-facing UI strings in Kotlin; add localized string resources under `android/app/src/main/res/values/strings_*.xml` so debug pseudolocales catch leaks.

## [RULE-022|android|before-edit|must] Work guidance: reproducible pins

- Keep `pnpm-lock.yaml` and pinned SHA-256 source archives reproducible; never remove SHA-256 verification in `PinnedSources`.

## [RULE-023|android|verification|must] Verification: layering gate

- Layering gate: `cd android && python3 scripts/check-layering.py`

## [RULE-024|android|verification|must] Verification: ktlint, detekt and unit tests

- `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest :app:testDebugUnitTest --no-daemon --stacktrace --continue`

## [RULE-025|android|verification|must] Verification: Compose stability check

- Compose stability check: `cd android && gradle -Poopbot.composeReports=true :app:compileDebugKotlin --no-daemon --stacktrace && python3 scripts/check-compose-reports.py app/build/compose_compiler`

## [RULE-026|android|verification|must] Verification: host TypeScript gate

- Host TS gate: `cd android/host && pnpm run check`

## [RULE-027|android|always|info] Child graph index

- [android/host/AGENTS.md](../android/host/AGENTS.md) — Node.js/TypeScript Termux helper daemon & framing protocol bundled into APK assets.
- [android/app/src/main/cpp/AGENTS.md](../android/app/src/main/cpp/AGENTS.md) — Native C/C++ CMake build (`oopbot-syntax`, `oopbot-llama`, `oopbot-opencl-probe`) & pinned archive licenses.
- [android/app/src/main/kotlin/AGENTS.md](../android/app/src/main/kotlin/AGENTS.md) — Android Kotlin app packages (`app.oopbot`: `AppGraph`, `agent`, `host`, `localmodel`, `ui`, etc.).
