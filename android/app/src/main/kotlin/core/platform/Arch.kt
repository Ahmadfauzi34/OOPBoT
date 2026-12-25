package app.oopbot.core.platform

/**
 * One architecture table, mirrored from the engine's `common::arch`: which machine this is and which release asset
 * belongs to it is answered here, not by assumptions scattered through setup. The Linux rows are foundation data for a
 * future remote host server; they are not built yet, and adding them later must not change this shape. The APK
 * itself ships arm64-v8a only; the x86_64 row exists for the Termux engine binary an emulator runs natively.
 */
internal enum class Arch(
  val unameNames: List<String>,
  val targetTriple: String,
  val engineAsset: String,
  val jniAbi: String?,
  /** ELF e_machine as the two little-endian bytes at offset 18, concatenated decimal (1830 = aarch64, 620 = x86_64). */
  val elfMachineBytes: String,
  val llamaAvailable: Boolean,
) {
  Aarch64Android(
    listOf("aarch64", "arm64"),
    "aarch64-linux-android",
    "oopbot-aarch64-linux-android",
    "arm64-v8a",
    "1830",
    true,
  ),
  X86Android(
    listOf("x86_64", "amd64"),
    "x86_64-linux-android",
    "oopbot-x86_64-linux-android",
    "x86_64",
    "620",
    true,
  ),
  X86Linux(
    listOf("x86_64", "amd64"),
    "x86_64-unknown-linux-musl",
    "oopbot-x86_64-linux",
    null,
    "620",
    false,
  ),
  Aarch64Linux(
    listOf("aarch64", "arm64"),
    "aarch64-unknown-linux-musl",
    "oopbot-aarch64-linux",
    null,
    "1830",
    false,
  ),
  ;

  companion object {
    /** The Android row for a Termux `uname -m`, or null: unknown architecture must refuse before any download. */
    fun androidFromUname(uname: String): Arch? =
      entries.firstOrNull { it.jniAbi != null && uname.trim() in it.unameNames }

    /** The row for this app process (`os.arch`), used only where the app itself is the machine in question. */
    fun currentProcess(): Arch? = androidFromUname(System.getProperty("os.arch").orEmpty())

    /**
     * Shell fragment (no single quotes or backslashes, so it survives [app.oopbot.termux.TermuxSetup.inBash]) that reads
     * Termux's own `uname -m` — not the app's ABI, which translation can make differ — and sets `asset` and `elf` from
     * this table, or fails honestly naming the architecture it found.
     */
    fun shellSelectAsset(): String {
      val cases = entries.filter { it.jniAbi != null }.joinToString(" ") { row ->
        "${row.unameNames.joinToString("|")}) asset=${row.engineAsset}; elf=${row.elfMachineBytes};;"
      }
      return "a=\"\$(uname -m)\" && case \"\$a\" in $cases *) echo \"OOPBoT does not support architecture \$a " +
        "(supported: aarch64, x86_64)\"; false;; esac"
    }

    /**
     * Shell fragment refusing a downloaded ELF whose machine bytes are not the selected row's, before any exec. A
     * non-ELF file is left to the version check that follows.
     */
    fun shellCheckElf(fileVar: String): String =
      "m=\"\$(od -An -tu1 -N 4 \"\$$fileVar\" 2>/dev/null | tr -d \" \")\" && " +
        "e=\"\$(od -An -tu1 -j 18 -N 2 \"\$$fileVar\" 2>/dev/null | tr -d \" \")\" && " +
        "{ [ \"\$m\" != 127697670 ] || [ \"\$e\" = \"\$elf\" ] || " +
        "{ echo \"Downloaded OOPBoT engine is for the wrong architecture (ELF \$e, need \$elf for \$a)\"; false; }; }"
  }
}
