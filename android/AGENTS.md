# OOPBoT Android Workspace (`android/`)

Scope-critical contracts stay in full below; complete
documentation: [../docs/android.md](../docs/android.md).
Cap: 45 lines for this file.

## Local Contracts (critical, verbatim) <!-- core: RULE-015 RULE-016 RULE-017 RULE-018 RULE-019 -->

- **Toolchain & SDK Pins:** Java 21 toolchain (`VERSION_21`), `compileSdk = 37`, `targetSdk = 37`, `minSdk = 29`, `ndkVersion = "30.0.16248370"`, `cmake = 4.1.2`, ABI filter `arm64-v8a` only.
- **Debug vs Release Coexistence:** `debug` builds MUST use `applicationIdSuffix = ".debug"`, `isPseudoLocalesEnabled = true`, and separate `TermuxBuild` folder/port constants (`src/debug/.../TermuxBuild.kt` vs `src/release/.../TermuxBuild.kt`) so OOPBoT Dev never collides with a release install inside Termux.
- **R8 Full Mode & Reflection Keep Rules:** Release builds (`.github/workflows/build-termux.yml` -> `:app:assembleRelease` + `android/scripts/sign-release-apk.sh`) run `isMinifyEnabled = true`, `isShrinkResources = true`, and `android.enableR8.fullMode=true`. `proguard-rules.pro` strips `Log.v`/`Log.d` calls in release (`-assumenosideeffects`) and keeps C/C++ JNI bridges (`TreeSitter`, `OpenClProbe`, `LlamaServer`), while `litertlm-rules.pro` keeps `com.google.ai.edge.litertlm.**` and `OopbotBridge`.
- **Detekt Completeness Gate:** `detektDebug` MUST compile cleanly with zero `"compiler errors found during analysis"` (classpath explicitly includes `compileDebugKotlin` and `compileDebugJavaWithJavac` for AIDL types).
- **Static & Unit Gate Parity:** CI (`.github/workflows/android-test.yml`) requires `python3 scripts/check-layering.py`, `ktlintCheck`, `detektDebug`, `detektDebugUnitTest`, `testDebugUnitTest`, `:app:compileDebugKotlin` with `-Poopbot.composeReports=true` (verified by `android/scripts/check-compose-reports.py`), and `pnpm run check` in `android/host` to pass.

## Routing: android

- [RULE-010|android|always|info] Purpose -> [../docs/android.md#rule-010androidalwaysinfo-purpose](../docs/android.md#rule-010androidalwaysinfo-purpose)
- [RULE-011|android|always|info] Ownership: Gradle configuration and quality rules -> [../docs/android.md#rule-011androidalwaysinfo-ownership-gradle-configuration-and-quality-rules](../docs/android.md#rule-011androidalwaysinfo-ownership-gradle-configuration-and-quality-rules)
- [RULE-012|android|always|info] Ownership: application module build -> [../docs/android.md#rule-012androidalwaysinfo-ownership-application-module-build](../docs/android.md#rule-012androidalwaysinfo-ownership-application-module-build)
- [RULE-013|android|always|info] Ownership: build variants -> [../docs/android.md#rule-013androidalwaysinfo-ownership-build-variants](../docs/android.md#rule-013androidalwaysinfo-ownership-build-variants)
- [RULE-014|android|always|info] Ownership: release and test scripts -> [../docs/android.md#rule-014androidalwaysinfo-ownership-release-and-test-scripts](../docs/android.md#rule-014androidalwaysinfo-ownership-release-and-test-scripts)
- [RULE-015|android|before-edit|must] Toolchain and SDK pins -> [../docs/android.md#rule-015androidbefore-editmust-toolchain-and-sdk-pins](../docs/android.md#rule-015androidbefore-editmust-toolchain-and-sdk-pins)
- [RULE-016|android|before-edit|must] Debug vs release coexistence -> [../docs/android.md#rule-016androidbefore-editmust-debug-vs-release-coexistence](../docs/android.md#rule-016androidbefore-editmust-debug-vs-release-coexistence)
- [RULE-017|android|release|must] R8 full mode and reflection keep rules -> [../docs/android.md#rule-017androidreleasemust-r8-full-mode-and-reflection-keep-rules](../docs/android.md#rule-017androidreleasemust-r8-full-mode-and-reflection-keep-rules)
- [RULE-018|android|verification|must] Detekt completeness gate -> [../docs/android.md#rule-018androidverificationmust-detekt-completeness-gate](../docs/android.md#rule-018androidverificationmust-detekt-completeness-gate)
- [RULE-019|android|verification|must] Static and unit gate parity -> [../docs/android.md#rule-019androidverificationmust-static-and-unit-gate-parity](../docs/android.md#rule-019androidverificationmust-static-and-unit-gate-parity)
- [RULE-020|android|verification|should] Work guidance: Compose stability diagnosis -> [../docs/android.md#rule-020androidverificationshould-work-guidance-compose-stability-diagnosis](../docs/android.md#rule-020androidverificationshould-work-guidance-compose-stability-diagnosis)
- [RULE-021|android|before-edit|must] Work guidance: localized UI strings -> [../docs/android.md#rule-021androidbefore-editmust-work-guidance-localized-ui-strings](../docs/android.md#rule-021androidbefore-editmust-work-guidance-localized-ui-strings)
- [RULE-022|android|before-edit|must] Work guidance: reproducible pins -> [../docs/android.md#rule-022androidbefore-editmust-work-guidance-reproducible-pins](../docs/android.md#rule-022androidbefore-editmust-work-guidance-reproducible-pins)
- [RULE-023|android|verification|must] Verification: layering gate -> [../docs/android.md#rule-023androidverificationmust-verification-layering-gate](../docs/android.md#rule-023androidverificationmust-verification-layering-gate)
- [RULE-024|android|verification|must] Verification: ktlint, detekt and unit tests -> [../docs/android.md#rule-024androidverificationmust-verification-ktlint-detekt-and-unit-tests](../docs/android.md#rule-024androidverificationmust-verification-ktlint-detekt-and-unit-tests)
- [RULE-025|android|verification|must] Verification: Compose stability check -> [../docs/android.md#rule-025androidverificationmust-verification-compose-stability-check](../docs/android.md#rule-025androidverificationmust-verification-compose-stability-check)
- [RULE-026|android|verification|must] Verification: host TypeScript gate -> [../docs/android.md#rule-026androidverificationmust-verification-host-typescript-gate](../docs/android.md#rule-026androidverificationmust-verification-host-typescript-gate)
- [RULE-027|android|always|info] Child graph index -> [../docs/android.md#rule-027androidalwaysinfo-child-graph-index](../docs/android.md#rule-027androidalwaysinfo-child-graph-index)
