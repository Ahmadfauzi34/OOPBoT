package app.oopbot.core.platform

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ArchTest {
  @Test
  fun unameMapsToAndroidAssetAndUnknownRefuses() {
    assertEquals("oopbot-aarch64-linux-android", Arch.androidFromUname("aarch64")?.engineAsset)
    assertEquals("oopbot-x86_64-linux-android", Arch.androidFromUname("x86_64")?.engineAsset)
    assertNull(Arch.androidFromUname("armv7l"))
    assertNull(Arch.androidFromUname("i686"))
  }

  @Test
  fun shellSelectReadsTermuxUnameAndNamesBothAssets() {
    val shell = Arch.shellSelectAsset()
    assertTrue(shell.contains("uname -m"))
    assertTrue(shell.contains("oopbot-aarch64-linux-android"))
    assertTrue(shell.contains("oopbot-x86_64-linux-android"))
    assertTrue(shell.contains("does not support architecture"))
    assertTrue(Arch.shellCheckElf("t").contains("od -An -tu1 -j 18 -N 2"))
  }
}
