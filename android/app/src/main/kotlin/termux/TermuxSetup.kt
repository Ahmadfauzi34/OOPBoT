package app.oopbot.termux

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.PersistableBundle
import app.oopbot.core.platform.AppEntry
import app.oopbot.core.platform.Arch
import app.oopbot.core.platform.TermuxBuild

/**
 * One-paste Termux preparation. Every part checks before it acts, so pasting a command again after a failure (no
 * network, a package mirror outage, a closed Termux) finishes the setup instead of breaking it.
 */
internal object TermuxSetup {
  const val DEFAULT_OOPBOT_VERSION = "0.5.39"
  private const val RELEASE_BASE = "https://github.com/Ahmadfauzi34/OOPBoT/releases"
  internal val INTERNET_PACKAGES = listOf(
    "aria2",
    "wget",
    "jq",
    "dnsutils",
    "netcat-openbsd",
    "openssh",
    "git",
    "ripgrep",
  )

  // Library dependencies declared by name, never a global upgrade: a present tool can still fail to link after a
  // partial Termux upgrade (aria2c vs missing libssl, node vs stale libc++ symbols on the x86_64 emulator).
  internal val LIBRARY_PACKAGES = listOf("openssl", "libc++")
  private val INTERNET_TOOL_SPECS = listOf(
    "aria2:aria2c",
    "wget:wget",
    "jq:jq",
    "dnsutils:dig",
    "netcat-openbsd:nc",
    "openssh:ssh",
    "git:git",
    "ripgrep:rg",
  )
  private val SAFE_VERSION = Regex("""^\d+\.\d+\.\d+(?:[-+.][0-9A-Za-z._+-]+)?$""")

  internal fun sanitizeVersion(raw: String): String = raw.trim().takeIf(SAFE_VERSION::matches) ?: DEFAULT_OOPBOT_VERSION

  /**
   * F-Droid: OOPBoT native binary, CLI toolkit (aria2c, wget, jq, dnsutils/dig, netcat, openssh, git, ripgrep/rg),
   * allow-external-apps, then back to OOPBoT, the build with [packageName]: the debug build has its own package
   * beside the release. `dpkg --configure -a` finishes an install an earlier paste left half done, and `pkg update`
   * refreshes repo metadata without upgrading unrelated user-installed packages (e.g., golang, rust). Storage access
   * is its own setup step.
   */
  fun fdroidCommand(packageName: String, expectedVersion: String = DEFAULT_OOPBOT_VERSION): String {
    val version = sanitizeVersion(expectedVersion)
    // The asset is chosen inside Termux from its own uname -m (Arch table): the app's ABI can differ under
    // translation, as the x86_64 emulator with the arm64 APK proved.
    val tagUrl = "$RELEASE_BASE/download/v$version/\$asset"
    val latestUrl = "$RELEASE_BASE/latest/download/\$asset"
    val rootBin = "${'$'}HOME/.local/share/${TermuxBuild.NAME}/bin/oopbot"
    val netSpecs = INTERNET_TOOL_SPECS.joinToString(" ")
    val ariaArgs = "-x 8 -s 8 -k 1M --connect-timeout=15 --timeout=60 --max-tries=2 " +
      "--allow-overwrite=true --auto-file-renaming=false --summary-interval=0"
    val ariaTag = "command -v aria2c >/dev/null 2>&1 && " +
      "aria2c $ariaArgs -d \"${'$'}{t%/*}\" -o \"${'$'}{t##*/}\" \"$tagUrl\""
    val ariaLatest = "command -v aria2c >/dev/null 2>&1 && " +
      "aria2c $ariaArgs -d \"${'$'}{t%/*}\" -o \"${'$'}t_name\" \"$latestUrl\""
    val curlTag = "rm -f \"${'$'}t\" \"${'$'}t.aria2\" && curl -fsSL -m 120 \"$tagUrl\" -o \"${'$'}t\""
    val curlLatest = "rm -f \"${'$'}t\" \"${'$'}t.aria2\" && curl -fsSL -m 120 \"$latestUrl\" -o \"${'$'}t\""
    return inBash(
      Arch.shellSelectAsset() + " && u=0 && { command -v curl >/dev/null 2>&1 || " +
        "{ dpkg --configure -a; pkg update && u=1 && pkg install -y curl; }; } && " +
        "m=\"\" && for p in $netSpecs; do command -v \"${'$'}{p#*:}\" >/dev/null 2>&1 || " +
        "m=\"${'$'}m ${'$'}{p%:*}\"; done && { [ -z \"${'$'}m\" ] || " +
        "{ { [ \"${'$'}u\" = 1 ] || { dpkg --configure -a || true; pkg update || true; }; } && " +
        "{ pkg install -y ${'$'}m || for p in ${'$'}m; do " +
        "pkg install -y \"${'$'}p\" || true; done; }; }; } && " +
        "{ { curl --version >/dev/null 2>&1 && { ! command -v aria2c >/dev/null 2>&1 || " +
        "aria2c --version >/dev/null 2>&1; }; } || " +
        "{ { [ \"${'$'}u\" = 1 ] || pkg update || true; } && " +
        "pkg install -y ${LIBRARY_PACKAGES.joinToString(" ")} curl aria2; }; } && " +
        "{ curl --version >/dev/null 2>&1 || echo \"WARNING: curl still cannot run. Cause: its libraries " +
        "(openssl/libc++) do not match this Termux after a partial upgrade. OOPBoT will not run a global " +
        "pkg upgrade for you. Manual choice: run pkg upgrade yourself in Termux, then paste this setup " +
        "command again.\"; } && " +
        "{ { command -v oopbot >/dev/null 2>&1 && case \"${'$'}(oopbot --version 2>/dev/null)\" in " +
        "\"oopbot $version\"|\"oopbot $version \"*) true;; *) false;; esac; } || " +
        "{ mkdir -p \"${'$'}PREFIX/bin\" && t=\"${'$'}PREFIX/bin/oopbot.tmp\" && t_name=\"${'$'}{t##*/}\" && " +
        "rm -f \"${'$'}t\" \"${'$'}t.aria2\" && " +
        "{ { $ariaTag; } || { $curlTag; } || " +
        "{ rm -f \"${'$'}t\" \"${'$'}t.aria2\" && $ariaLatest; } || { $curlLatest; }; } && " +
        "chmod 755 \"${'$'}t\" && " + Arch.shellCheckElf("t") + " && " +
        "case \"${'$'}(\"${'$'}t\" --version 2>/dev/null)\" in " +
        "\"oopbot $version\"|\"oopbot $version \"*) true;; *) false;; esac && " +
        "mv -f \"${'$'}t\" \"${'$'}PREFIX/bin/oopbot\" || " +
        "{ rm -f \"${'$'}PREFIX/bin/oopbot.tmp\" \"${'$'}PREFIX/bin/oopbot.tmp.aria2\"; false; }; }; } && " +
        "{ [ ! -e \"$rootBin\" ] || { cp -f \"${'$'}PREFIX/bin/oopbot\" \"$rootBin.tmp\" && " +
        "chmod 755 \"$rootBin.tmp\" && mv -f \"$rootBin.tmp\" \"$rootBin\"; } || rm -f \"$rootBin.tmp\"; } && " +
        "mkdir -p ~/.termux && { grep -qx allow-external-apps=true ~/.termux/termux.properties 2>/dev/null " +
        "|| echo allow-external-apps=true >> ~/.termux/termux.properties; } && termux-reload-settings " +
        "&& echo \"OOPBoT setup done\" && am start -n $packageName/${AppEntry.MAIN_ACTIVITY_CLASS} >/dev/null " +
        "|| echo \"OOPBoT setup did not finish. Check your internet connection, then paste the command again.\"",
    )
  }

  /**
   * Shell command run in a foreground F-Droid Termux session to show `termux-setup-storage` and return to OOPBoT once
   * shared storage is writable (or after a minute / declined prompt).
   */
  fun fdroidStorageCommand(packageName: String): String =
    "echo \"OOPBoT: waiting for storage access. Switch back to OOPBoT any time.\"; sleep 1; " +
      "termux-setup-storage && " +
      "for i in $(seq 60); do [ -w \"${'$'}{EXTERNAL_STORAGE:-/sdcard}\" ] && break; sleep 1; done; " +
      "am start -n $packageName/${AppEntry.MAIN_ACTIVITY_CLASS} >/dev/null"

  /**
   * A command that runs [script] with bash, so it works in whichever shell Termux runs, fish included. [script] has
   * no single quotes or backslashes: fish reads `\'` and `\\` inside single quotes as escapes and POSIX shells don't,
   * so neither could be written the same way for both.
   */
  fun inBash(script: String): String = "bash -c '$script'"

  /** Puts [command] on the clipboard and opens Termux so the user can paste it. */
  fun copyAndOpen(context: Context, command: String) {
    copy(context, command)
    TermuxInstall.openTermux(context)
  }

  /**
   * Copies [command]; marked sensitive so Android 13+ doesn't preview it, since the Play build's carries a pairing
   * token.
   */
  fun copy(context: Context, command: String) {
    val clip = ClipData.newPlainText("Termux command", command)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    }
    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
  }
}
