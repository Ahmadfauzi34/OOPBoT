# Android Host Bridge & Transport (`app.oopbot.host`)

## Purpose
Manages communication between the Android app and Termux / remote SSH hosts: local TCP socket server (`HostServer`), connection/version manager (`HostClient`), Termux wake/launcher intents (`HostLauncher`, `TermuxWaker`), helper daemon pairing (`HelperBridge`, `HelperPairing`, `HelperProtocol`), RPC file/git clients (`FileHost`, `GitHost`), and the in-process Rust JNI binding (`OopbotBridge`).

## Ownership
- **Socket Server & Client Coordination:** `HostServer.kt`, `HostClient.kt`, `SessionHost.kt`, `HostChannel.kt`, `HostProtocol.kt`, `HostModels.kt`, `HostFailure.kt`, `HostRejected.kt`, `SharedHost.kt`, `LineReader.kt`.
- **Termux Launch & Identity:** `HostLauncher.kt` (`requestFDroidStorage`), `HostResultReceiver.kt`, `TermuxIdentity.kt`, `TermuxWakeActivity.kt`, `TermuxWakeHost.kt`, `TermuxWaker.kt`, `PlaySetup.kt` (`setupCommand`, using `core/platform/KeepAliveHandle`).
- **Helper Daemon Bridge:** `HelperBridge.kt`, `HelperPairing.kt`, `HelperProtocol.kt`.
- **Domain RPC Clients & In-Process JNI:** `FileHost.kt`, `FolderBrowser.kt`, `GitHost.kt`, `ModelConfig.kt`, `RemoteModels.kt`, `OopbotBridge.kt`.

## Local Contracts
- **Strict Build Isolation (`core/platform/TermuxBuild`):** Debug (`OOPBoT Dev`) and Release builds MUST keep disjoint `TermuxBuild` names, folder paths, and helper ports (`src/debug/.../core/platform/TermuxBuild.kt` vs `src/release/.../core/platform/TermuxBuild.kt`) so both apps can share one Termux install safely.
- **Layer 2 Acyclicity:** `host/` depends strictly one-way on `core/` and `termux/`; never import `(root)` (use `TermuxWakeHost`), `data/`, `agent/`, or `ui/`.
- **Socket Token & Handshake Integrity:** Every incoming TCP connection to `HostServer` MUST authenticate via the one-time `OOPBOT_TOKEN` handshake (`oopbot_hello`) before dispatching `oopbot_request` / `oopbot_utility_request`. Never bind `HostServer` beyond loopback.
- **Client Version Enforcement:** `HostClient` version checks (`HostClientVersionGuardTest.kt`) MUST match `src/interfaces/host/mod.rs` (`check_rpc_expected_version`) so outdated Termux binaries fail fast with an actionable upgrade signal (`fixedInTermux`).
- **JNI Bridge Contract (`OopbotBridge.kt` <-> `src/interfaces/ffi/jni.rs`):** Keep `package app.oopbot.host`, `object OopbotBridge`, and all `@JvmStatic external fun` names/signatures locked to `Java_app_oopbot_host_OopbotBridge_*` exports in `src/interfaces/ffi/jni.rs`, and guard `System.loadLibrary("oopbot")` failures via `isAvailable`.
- **Engine Version Skew (D3):** backup list/create/restore/delete capture `EngineVersionReport` from the serving channel hello (match/skew-older/skew-newer/unknown, plain-pattern validated); creator version in `BackupInfo` stays a separate fact. RPC/ensure hard refusal unchanged. `BackupRestoreOutcome` parses a backup operation's coded receipt notes (credentials skipped, receipt code wire strings, retained paths, and the landed-warning machine message for the outcome only, never the receipt) on success and host failure alike, and create's skipped-credential count, receipt codes, and migration count through the same seam, degrading foreign/wrong-typed fields per-field; Batch A: corrupt/non-JSON/link skip counts parse through the same seam, present non-array lists and foreign-code collapse are named, and Double counts degrade like the store.
- **Wire Parity:** `HostModels.kt` (`ExternalEngineInfo`), `HostProtocol.kt` (`AUTH_URL`), `HostRejected.kt` (`data`), and `HostClient.kt` (`engineList`, `installEngine`, `loginEngine`, `uninstallEngine`, `openRpc(engine = ..., allowBackground = ...)`) MUST stay aligned with Rust `src/interfaces/host/` and TS `android/host/src/helper/` (`HostModelsWireContractTest.kt`).
- **Background Launch Gate (`HostClient.kt`):** Default launches (`allowBackground = false`) MUST continue waiting for foreground UI so background refreshes never wake Termux unexpectedly. Only explicit `openRpc(..., allowBackground = true)` calls may bypass the foreground wait, and ONLY while the suspending `canLaunchInBackground()` (`KeepAlive.awaitActiveApplied()`) confirms an active `KeepAliveMode.Active` foreground service (awaiting any in-flight `drain()`); otherwise they MUST fail fast with `HostFailure.Background` rather than stalling a wake lock.

## Work Guidance
- Never invoke raw Termux shell commands from UI screens; route file, git, browse, and utility operations through `FileHost`, `GitHost`, `FolderBrowser`, or `HostClient`.
- Update `HostModelsWireContractTest.kt` / `HelperProtocolTest.kt` whenever adding wire fields or modes.

## Verification
- `cd android && gradle :app:testDebugUnitTest --tests "app.oopbot.host.*"`
- Rust wire counterpart: `cargo test --locked --test host_binary_wire`

## Child graph Index
- None (leaf domain; paired with `src/host/AGENTS.md`, `src/AGENTS.md` [`ffi.rs`], and `android/host/AGENTS.md`).
