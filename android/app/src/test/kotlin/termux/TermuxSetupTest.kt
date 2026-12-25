package app.oopbot.termux

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TermuxSetupTest {
  @Test
  fun fdroidCommandRunsInAnyShell() {
    assertRunsInAnyShell(TermuxSetup.fdroidCommand("app.oopbot.debug"))
  }

  @Test
  fun fdroidCommandChecksExactExpectedVersionAndRunsInAnyShell() {
    val cmd = TermuxSetup.fdroidCommand("app.oopbot.debug", "0.5.9")
    assertTrue(cmd.contains("\"oopbot 0.5.9\""))
    assertTrue(cmd.contains("/releases/download/v0.5.9/\$asset"))
    assertTrue(cmd.contains("uname -m"))
    assertTrue(cmd.contains("oopbot-x86_64-linux-android"))
    assertRunsInAnyShell(cmd)
  }

  @Test
  fun fdroidCommandInstallsInternetCliToolsAndUsesAria2cWithCurlFallback() {
    val cmd = TermuxSetup.fdroidCommand("app.oopbot.debug", "0.5.13")
    for (pkg in TermuxSetup.INTERNET_PACKAGES) {
      assertTrue("Missing Termux internet package $pkg", cmd.contains(pkg))
    }
    assertTrue(TermuxSetup.INTERNET_PACKAGES.contains("ripgrep"))
    assertTrue(cmd.contains("ripgrep:rg"))
    assertFalse("setup must never run pkg upgrade", cmd.contains("pkg upgrade &&"))
    assertFalse(cmd.contains("pkg upgrade;"))
    assertTrue(cmd.contains("WARNING: curl still cannot run"))
    assertTrue(cmd.contains("Manual choice: run pkg upgrade yourself"))
    assertTrue(cmd.contains("pkg update"))
    assertTrue(cmd.contains("pkg install -y \$m"))
    assertTrue(TermuxSetup.LIBRARY_PACKAGES.containsAll(listOf("openssl", "libc++")))
    assertTrue(cmd.contains("pkg install -y openssl libc++ curl aria2"))
    assertTrue(cmd.contains("curl --version"))
    assertTrue(cmd.contains("aria2c --version"))
    assertTrue(cmd.contains("aria2c -x 8 -s 8 -k 1M"))
    assertTrue(cmd.contains("curl -fsSL -m 120"))
    assertRunsInAnyShell(cmd)
  }
}

/**
 * [command] is one line that bash runs from a single-quoted argument, with nothing inside that bash, zsh and fish
 * would read differently there.
 */
internal fun assertRunsInAnyShell(command: String) {
  assertTrue(command, command.startsWith("bash -c '") && command.endsWith("'"))
  val script = command.removePrefix("bash -c '").removeSuffix("'")
  assertFalse(command, script.any { it == '\'' || it == '\\' || it == '\n' })
}
