import java.io.IOException
import java.net.URI
import java.security.MessageDigest
import java.time.Duration
import javax.inject.Inject

plugins {
  id("com.android.application")
  id("org.jetbrains.kotlin.plugin.compose")
  id("org.jlleitschuh.gradle.ktlint")
  id("dev.detekt")
}

val hostDir = rootProject.layout.projectDirectory.dir("host")

/** esbuild bundle of the Termux host; AGP picks the output directory and wires the dependency. */
abstract class HostBundle : Exec() {
  @get:OutputDirectory
  abstract val outputDir: DirectoryProperty

  override fun exec() {
    val out = outputDir.get().asFile
    // A bundle that was renamed or removed would otherwise stay behind and ship in the APK.
    out.deleteRecursively()
    environment("OUT", out.absolutePath)
    super.exec()
  }
}

// The Termux-side host is a TypeScript package; its bundle ships as an APK asset.
val hostInstall = tasks.register<Exec>("hostInstall") {
  description = "Installs the host package's pinned toolchain."
  workingDir = hostDir.asFile
  inputs.files(hostDir.file("package.json"), hostDir.file("pnpm-lock.yaml"), hostDir.file("pnpm-workspace.yaml"))
  outputs.file(hostDir.file("node_modules/.modules.yaml"))
  commandLine("pnpm", "install", "--frozen-lockfile")
}

val hostBuild = tasks.register<HostBundle>("hostBuild") {
  description = "Bundles the Termux helper daemon and setup scripts into APK assets."
  dependsOn(hostInstall)
  workingDir = hostDir.asFile
  inputs.dir(hostDir.dir("src"))
  inputs.files(
    hostDir.file("package.json"),
    hostDir.file("pnpm-lock.yaml"),
    hostDir.file("tsconfig.json"),
    hostDir.file("build.ts"),
  )
  commandLine("pnpm", "run", "build")
}

val hostCheck = tasks.register<Exec>("hostCheck") {
  description = "Typechecks, lints and tests the Termux host."
  dependsOn(hostInstall)
  workingDir = hostDir.asFile
  inputs.dir(hostDir.dir("src"))
  inputs.dir(hostDir.dir("test"))
  inputs.files(
    hostDir.file("package.json"),
    hostDir.file("pnpm-lock.yaml"),
    hostDir.file("tsconfig.json"),
    hostDir.file(".oxlintrc.json"),
    hostDir.file("vitest.config.ts"),
    hostDir.file("build.ts"),
  )
  outputs.upToDateWhen { false }
  commandLine("pnpm", "run", "check")
}

/** A task that downloads source archives pinned by SHA-256, refusing any whose bytes changed. */
abstract class PinnedSources : DefaultTask() {
  @get:Inject
  abstract val archives: ArchiveOperations

  @get:Inject
  abstract val files: FileSystemOperations

  /** Downloads the tar.gz at [url], checks it against [sha256], and extracts it into [target]. */
  protected fun extract(
    name: String,
    url: String,
    sha256: String,
    target: Provider<Directory>,
    dropTopDirectory: Boolean,
  ) {
    val archive = temporaryDir.resolve("$name.tar.gz")
    var lastError: Exception? = null
    var downloaded = false
    val releaseRegex = Regex("""https://github\.com/([^/]+)/([^/]+)/releases/download/([^/]+)/(.*)""")
    val releaseMatch = releaseRegex.matchEntire(url)
    for (attempt in 1..5) {
      try {
        if (releaseMatch != null) {
          val (owner, repo, tag, asset) = releaseMatch.destructured
          try {
            val pb = ProcessBuilder(
              "gh",
              "release",
              "download",
              tag,
              "-R",
              "$owner/$repo",
              "-p",
              asset,
              "-O",
              archive.absolutePath,
              "--clobber",
            )
            val proc = pb.start()
            if (proc.waitFor() == 0 && archive.exists() && archive.length() > 0) {
              downloaded = true
              break
            }
          } catch (_: Exception) {
            // gh CLI may not be available; fall back to standard HTTP stream
          }
        }
        URI(url).toURL().openStream().use { input -> archive.outputStream().use { input.copyTo(it) } }
        downloaded = true
        break
      } catch (e: Exception) {
        lastError = e
        Thread.sleep(attempt * 2000L)
      }
    }
    if (!downloaded) {
      throw lastError ?: IOException("Failed to download $url")
    }
    val digest = MessageDigest.getInstance("SHA-256").digest(archive.readBytes())
    val actual = digest.joinToString("") { "%02x".format(it) }
    check(actual == sha256) { "$url has SHA-256 $actual, not the pinned $sha256" }
    files.copy {
      from(archives.tarTree(archives.gzip(archive)))
      into(target)
      includeEmptyDirs = false
      // Some release tarballs list a file twice; as with tar itself, the later entry wins.
      duplicatesStrategy = DuplicatesStrategy.INCLUDE
      if (dropTopDirectory) {
        eachFile { relativePath = RelativePath(true, *relativePath.segments.drop(1).toTypedArray()) }
      }
    }
    archive.delete()
  }
}

/**
 * Downloads each of [urls] into [sourcesDir]/<name>, checked against [sha256s]; GitHub's tag and commit
 * archives wrap their files in one directory, which is dropped. Each grammar's highlight query, its
 * [queries] files joined in order, and every source's licence go to [assetsDir] as APK assets, with the
 * [notices] of third-party code inside a source that its own licence doesn't cover.
 */
abstract class SyntaxSources : PinnedSources() {
  @get:Input
  abstract val urls: MapProperty<String, String>

  @get:Input
  abstract val sha256s: MapProperty<String, String>

  @get:Input
  abstract val queries: MapProperty<String, List<String>>

  /** A licence asset name to the file under [sourcesDir] holding it; a C header gives its leading comment. */
  @get:Input
  abstract val notices: MapProperty<String, String>

  @get:OutputDirectory
  abstract val sourcesDir: DirectoryProperty

  @get:OutputDirectory
  abstract val assetsDir: DirectoryProperty

  @TaskAction
  fun fetch() {
    files.delete { delete(sourcesDir, assetsDir) }
    val licenses = assetsDir.dir("syntax/licenses").get().asFile.apply { mkdirs() }
    for ((name, url) in urls.get()) {
      extract(name, url, sha256s.get().getValue(name), sourcesDir.dir(name), dropTopDirectory = "/archive/" in url)
      // Lua's licence is LICENSE.md.
      val licenseFiles = listOf("LICENSE", "LICENSE.md").map { sourcesDir.file("$name/$it").get().asFile }
      licenseFiles.first { it.exists() }.copyTo(licenses.resolve("$name.txt"))
    }
    val sources = sourcesDir.get().asFile
    for ((name, path) in notices.get()) {
      val text = sources.resolve(path).readText()
      val notice = if (path.endsWith(".h")) text.substringBefore("*/") + "*/\n" else text
      licenses.resolve("$name.txt").writeText(notice)
    }
    for ((grammar, paths) in queries.get()) {
      val query = paths.joinToString("\n") { sources.resolve(it).readText() }
      assetsDir.file("syntax/$grammar.scm").get().asFile.writeText(query)
    }
  }
}

/** A pinned source archive of tree-sitter or one of its grammars. */
class SyntaxSource(val name: String, val url: String, val sha256: String)

// Each project's latest release (Dart has none), plus the older JavaScript and C releases whose
// highlight queries the TypeScript and C++ queries extend.
val syntaxSourcePins = listOf(
  SyntaxSource(
    "tree-sitter",
    "https://github.com/tree-sitter/tree-sitter/archive/refs/tags/v0.27.1.tar.gz",
    "982cd3d4d9eb7be18c243240a622423fd2e4ecb4bec2cd98832c2f3fa1f0f333",
  ),
  SyntaxSource(
    "bash",
    "https://github.com/tree-sitter/tree-sitter-bash/releases/download/v0.25.1/tree-sitter-bash.tar.gz",
    "bd0d72814c6512de190439ce6562635c69ce27fa8bc59eaf381d44263579df36",
  ),
  SyntaxSource(
    "c",
    "https://github.com/tree-sitter/tree-sitter-c/releases/download/v0.24.2/tree-sitter-c.tar.gz",
    "f3a2cdfbca39c79f60baf2ef62b42084c609782c76485de457ba36ff65d51baf",
  ),
  SyntaxSource(
    "c-0.23",
    "https://github.com/tree-sitter/tree-sitter-c/releases/download/v0.23.6/tree-sitter-c.tar.gz",
    "590a05b500236d6695ad47741364cae1fce5a4fa89388361aab78b0d5b46c267",
  ),
  SyntaxSource(
    "c-sharp",
    "https://github.com/tree-sitter/tree-sitter-c-sharp/releases/download/v0.23.5/tree-sitter-c-sharp.tar.gz",
    "d7e9db699ad8ebd234cb6922d285efe128a408db3737d4fa0bab6c668e0fc5e6",
  ),
  SyntaxSource(
    "cpp",
    "https://github.com/tree-sitter/tree-sitter-cpp/archive/refs/tags/v0.23.4.tar.gz",
    "7a2c55afe3028f4105f25762ea58cc16537d1f5a1dcd9cca90410b3cd5d46051",
  ),
  SyntaxSource(
    "css",
    "https://github.com/tree-sitter/tree-sitter-css/releases/download/v0.25.0/tree-sitter-css.tar.gz",
    "6e34c5a7f7a829a2f2077b782653bf3233db91b71f78f297797ec4ad20a0a494",
  ),
  SyntaxSource(
    "dart",
    "https://github.com/UserNobody14/tree-sitter-dart/archive/be07cf7118d3dba06236a3f19541685a68209934.tar.gz",
    "b126efb8dfeeba8b71f0c6ae1f0cd09cf8b205560786b31d44cc16b283e782f2",
  ),
  SyntaxSource(
    "dockerfile",
    "https://github.com/camdencheek/tree-sitter-dockerfile/archive/refs/tags/v0.2.0.tar.gz",
    "8cbdf50838cc55e841aa9585a1a09e5b8c41454ae30ce0a93a7bd71adb140818",
  ),
  SyntaxSource(
    "go",
    "https://github.com/tree-sitter/tree-sitter-go/releases/download/v0.25.0/tree-sitter-go.tar.gz",
    "ac412018d59f7cd5bb72fbde557e9ebf9fdfac12c5853f2bb03669f980a953bb",
  ),
  SyntaxSource(
    "html",
    "https://github.com/tree-sitter/tree-sitter-html/archive/refs/tags/v0.23.2.tar.gz",
    "21fa4f2d4dcb890ef12d09f4979a0007814f67f1c7294a9b17b0108a09e45ef7",
  ),
  SyntaxSource(
    "ini",
    "https://github.com/justinmk/tree-sitter-ini/archive/refs/tags/v1.4.0.tar.gz",
    "300adc8b5db7604dff2b156a3962c1fbc955d89dc8be6da90e6dfe2adc950d9b",
  ),
  SyntaxSource(
    "java",
    "https://github.com/tree-sitter/tree-sitter-java/archive/refs/tags/v0.23.5.tar.gz",
    "cb199e0faae4b2c08425f88cbb51c1a9319612e7b96315a174a624db9bf3d9f0",
  ),
  SyntaxSource(
    "javascript",
    "https://github.com/tree-sitter/tree-sitter-javascript/releases/download/v0.25.0/tree-sitter-javascript.tar.gz",
    "3385229430f686c6ff6e756168d7e05a01da4c45acb7708239edc9fa9ee41514",
  ),
  SyntaxSource(
    "javascript-0.23",
    "https://github.com/tree-sitter/tree-sitter-javascript/archive/refs/tags/v0.23.1.tar.gz",
    "fc5b8f5a491a6db33ca4854b044b89363ff7615f4291977467f52c1b92a0c032",
  ),
  SyntaxSource(
    "json",
    "https://github.com/tree-sitter/tree-sitter-json/archive/refs/tags/v0.24.8.tar.gz",
    "acf6e8362457e819ed8b613f2ad9a0e1b621a77556c296f3abea58f7880a9213",
  ),
  SyntaxSource(
    "kotlin",
    "https://github.com/fwcd/tree-sitter-kotlin/archive/refs/tags/0.3.8.tar.gz",
    "7dd60975786bf9cb4be6a5176f5ccb5fed505f9929a012da30762505b1015669",
  ),
  SyntaxSource(
    "lua",
    "https://github.com/tree-sitter-grammars/tree-sitter-lua/releases/download/v0.5.0/tree-sitter-lua.tar.gz",
    "dd6d995634ea7dc2eac687f4890f995f03c421e0c42c34b3cfcfc81c47e48d7e",
  ),
  SyntaxSource(
    "make",
    "https://github.com/tree-sitter-grammars/tree-sitter-make/archive/refs/tags/v1.1.1.tar.gz",
    "31affca06041623cfa5f6a728cb3f0f2a8eb7fd01607e1a2681ea1f318367211",
  ),
  SyntaxSource(
    "perl",
    "https://github.com/tree-sitter-perl/tree-sitter-perl/releases/download/v2.0.4/tree-sitter-perl.tar.gz",
    "5a2b2ea7e5c3899d65337f1a893e32bf6e1d1aee7650e393df04dc0ca96bfe4c",
  ),
  SyntaxSource(
    "php",
    "https://github.com/tree-sitter/tree-sitter-php/releases/download/v0.25.1/tree-sitter-php.tar.gz",
    "27857429849698a958824e6e5899cb2871f978f57e0523c7015ec454d5fbd5a7",
  ),
  SyntaxSource(
    "python",
    "https://github.com/tree-sitter/tree-sitter-python/releases/download/v0.25.0/tree-sitter-python.tar.gz",
    "7bce887eb2f33e94bf74a69645cf5138d4096720e54fd3269a6124c06b93c584",
  ),
  SyntaxSource(
    "ruby",
    "https://github.com/tree-sitter/tree-sitter-ruby/archive/refs/tags/v0.23.1.tar.gz",
    "e7e49577ddc1f2de8e42d42353b477e338c15bbb95b2558e123ddc13d88789f0",
  ),
  SyntaxSource(
    "rust",
    "https://github.com/tree-sitter/tree-sitter-rust/releases/download/v0.24.2/tree-sitter-rust.tar.gz",
    "953d7a7122cc004d3ad516ae193dde408e633c2da59356ba67e713f3e52d73fc",
  ),
  SyntaxSource(
    "swift",
    "https://github.com/alex-pinkus/tree-sitter-swift/releases/download/0.7.3/tree-sitter-swift.tar.gz",
    "c595b41459b0816f246ec27f60e08392ff453135e12ef47a1852ed37fe6705fe",
  ),
  SyntaxSource(
    "toml",
    "https://github.com/tree-sitter-grammars/tree-sitter-toml/archive/refs/tags/v0.7.0.tar.gz",
    "7d52a7d4884f307aabc872867c69084d94456d8afcdc63b0a73031a8b29036dc",
  ),
  SyntaxSource(
    "typescript",
    "https://github.com/tree-sitter/tree-sitter-typescript/archive/refs/tags/v0.23.2.tar.gz",
    "2c4ce711ae8d1218a3b2f899189298159d672870b5b34dff5d937bed2f3e8983",
  ),
  SyntaxSource(
    "xml",
    "https://github.com/tree-sitter-grammars/tree-sitter-xml/archive/refs/tags/v0.7.0.tar.gz",
    "4330a6b3685c2f66d108e1df0448eb40c468518c3a66f2c1607a924c262a3eb9",
  ),
  SyntaxSource(
    "cmake",
    "https://github.com/uyha/tree-sitter-cmake/archive/a3ec2b2144daf7132e7ee824d8cab9610523d10f.tar.gz",
    "06abc122b27af1a04fc4269705ec9c296c0457a796ecd7177f66deff5574432e",
  ),
  SyntaxSource(
    "diff",
    "https://github.com/the-mikedavis/tree-sitter-diff/archive/ada384ac7bfc1307f32de474620120add29998fb.tar.gz",
    "e11ccb2f6a5bd966170ccba7d160d832e002e64006a101d7339137795158e73b",
  ),
  SyntaxSource(
    "elixir",
    "https://github.com/elixir-lang/tree-sitter-elixir/archive/refs/tags/v0.3.5.tar.gz",
    "7d8bf37949e2bea75a19d38491d7680ed1c9f0f5a41a5235832d718ec174c7c4",
  ),
  SyntaxSource(
    "graphql",
    "https://github.com/bkegley/tree-sitter-graphql/archive/5e66e961eee421786bdda8495ed1db045e06b5fe.tar.gz",
    "ff542fddb51b1f1c110bb36fa16703d2212eeae0c0d12a2e1bf813c5f5db9507",
  ),
  SyntaxSource(
    "haskell",
    "https://github.com/tree-sitter/tree-sitter-haskell/archive/refs/tags/v0.24.1.tar.gz",
    "d0d6807bd9dc3098e230e947e07974f1aa7defadfccc95f5dad67bcf4fdf2f90",
  ),
  SyntaxSource(
    "markdown",
    "https://github.com/tree-sitter-grammars/tree-sitter-markdown/archive/refs/tags/v0.5.4.tar.gz",
    "481ce2c1cce7b1130bc8455c186052bd0fa461f1ff488666994c6a3da7fca2ac",
  ),
  SyntaxSource(
    "proto",
    "https://github.com/mitchellh/tree-sitter-proto/archive/42d82fa18f8afe59b5fc0b16c207ee4f84cb185f.tar.gz",
    "da29ec953f6a3f9c551fc0417a03ba41ab62973eb92b2a7467439e1bdc4ffcfb",
  ),
  SyntaxSource(
    "scala",
    "https://github.com/tree-sitter/tree-sitter-scala/archive/refs/tags/v0.26.15.tar.gz",
    "40b2094d65a3e6244c68fbd2ceaac2b1692b76fa022f71d566aabb207b3295fe",
  ),
  SyntaxSource(
    "scss",
    "https://github.com/tree-sitter-grammars/tree-sitter-scss/archive/5da5ba71a558b007b352c505bfcd9095ae337022.tar.gz",
    "627afb90b403a81a979d12a7210beb402b5cd10f253eb56b0860afbd4b836d4a",
  ),
  SyntaxSource(
    "sql",
    "https://github.com/DerekStride/tree-sitter-sql/releases/download/v0.3.13/tree-sitter-sql-v0.3.13.tar.gz",
    "4c1c0317d44eaea101f37e15f32f4ce49fe06185642558fba4cec56b7c4c6f7a",
  ),
  SyntaxSource(
    "vue",
    "https://github.com/tree-sitter-grammars/tree-sitter-vue/archive/ce8011a414fdf8091f4e4071752efc376f4afb08.tar.gz",
    "e62913c5709ed1e68616bb85aedb2641a0c35c6b6709986ab71487d54b16ad0d",
  ),
  SyntaxSource(
    "zig",
    "https://github.com/maxxnino/tree-sitter-zig/archive/a80a6e9be81b33b182ce6305ae4ea28e29211bd5.tar.gz",
    "9112230bc26d9f4a65623a1cd0c20538fd47c9554c8312c60e62070b17d22c18",
  ),
  SyntaxSource(
    "yaml",
    "https://github.com/tree-sitter-grammars/tree-sitter-yaml/releases/download/v0.7.2/tree-sitter-yaml.tar.gz",
    "2707d9ff0556ee6c36a77299b4c08e5b2dcbd0d35f0b9688bb2ac8e276025f72",
  ),
)

val syntaxSourcesDir = layout.buildDirectory.dir("syntax/sources")

val syntaxSources = tasks.register<SyntaxSources>("syntaxSources") {
  description = "Fetches tree-sitter and its grammars for the native build, and their queries as assets."
  urls.set(syntaxSourcePins.associate { it.name to it.url })
  sha256s.set(syntaxSourcePins.associate { it.name to it.sha256 })
  // Each grammar's highlights in its tree-sitter.json order, since the later pattern wins a node. TSX
  // puts the JSX queries after the JavaScript ones, as the JavaScript grammar itself does, so that their
  // `(identifier) @variable` doesn't override JSX tags and attributes.
  queries.set(
    mapOf(
      "bash" to listOf("bash/queries/highlights.scm"),
      "c" to listOf("c/queries/highlights.scm"),
      "c_sharp" to listOf("c-sharp/queries/highlights.scm"),
      "cpp" to listOf("c-0.23/queries/highlights.scm", "cpp/queries/highlights.scm"),
      "css" to listOf("css/queries/highlights.scm"),
      "dart" to listOf("dart/queries/highlights.scm"),
      "dockerfile" to listOf("dockerfile/queries/highlights.scm"),
      "go" to listOf("go/queries/highlights.scm"),
      "html" to listOf("html/queries/highlights.scm"),
      "ini" to listOf("ini/queries/highlights.scm"),
      "java" to listOf("java/queries/highlights.scm"),
      "javascript" to
        listOf(
          "javascript/queries/highlights.scm",
          "javascript/queries/highlights-jsx.scm",
          "javascript/queries/highlights-params.scm",
        ),
      "json" to listOf("json/queries/highlights.scm"),
      "kotlin" to listOf("kotlin/queries/highlights.scm"),
      "lua" to listOf("lua/queries/highlights.scm"),
      "make" to listOf("make/queries/highlights.scm"),
      "perl" to listOf("perl/queries/highlights.scm"),
      "php" to listOf("php/queries/highlights.scm"),
      "python" to listOf("python/queries/highlights.scm"),
      "ruby" to listOf("ruby/queries/highlights.scm"),
      "rust" to listOf("rust/queries/highlights.scm"),
      "swift" to listOf("swift/queries/highlights.scm"),
      "toml" to listOf("toml/queries/highlights.scm"),
      "tsx" to
        listOf(
          "typescript/queries/highlights.scm",
          "javascript-0.23/queries/highlights.scm",
          "javascript-0.23/queries/highlights-jsx.scm",
        ),
      "typescript" to listOf("typescript/queries/highlights.scm", "javascript-0.23/queries/highlights.scm"),
      "xml" to listOf("xml/queries/xml/highlights.scm"),
      "cmake" to listOf("cmake/queries/highlights.scm"),
      "diff" to listOf("diff/queries/highlights.scm"),
      "elixir" to listOf("elixir/queries/highlights.scm"),
      "graphql" to listOf("graphql/queries/graphql/highlights.scm"),
      "haskell" to listOf("haskell/queries/highlights.scm"),
      "markdown" to listOf("markdown/tree-sitter-markdown/queries/highlights.scm"),
      "proto" to listOf("proto/queries/highlights.scm"),
      "scala" to listOf("scala/queries/highlights.scm"),
      "scss" to listOf("scss/queries/highlights.scm"),
      "sql" to listOf("sql/queries/highlights.scm"),
      "vue" to listOf("vue/queries/vue/highlights.scm"),
      "zig" to listOf("zig/queries/highlights.scm"),
      "yaml" to listOf("yaml/queries/highlights.scm"),
    ),
  )
  // tree-sitter compiles ICU's UTF-8 and UTF-16 macros in, and the Perl scanner a BSD-licensed bsearch from libiberty.
  notices.set(mapOf("tree-sitter-icu" to "tree-sitter/lib/src/unicode/LICENSE", "perl-bsearch" to "perl/src/bsearch.h"))
  sourcesDir.set(syntaxSourcesDir)
}

/**
 * Downloads each of [urls] into [sourcesDir]/<name>, checked against [sha256s]; every archive wraps its files in one
 * directory, which is dropped. The licences of what the native libraries build in are static assets under
 * `src/main/assets/licenses`: llama-cpp.txt, kleidiai.txt, opencl-headers.txt, and llama.cpp's vendored
 * cpp-httplib.txt, nlohmann-json.txt, stb-image.txt, miniaudio.txt and rotate-bits.txt; update them with the pins.
 */
abstract class LlamaSources : PinnedSources() {
  @get:Input
  abstract val urls: MapProperty<String, String>

  @get:Input
  abstract val sha256s: MapProperty<String, String>

  @get:OutputDirectory
  abstract val sourcesDir: DirectoryProperty

  @TaskAction
  fun fetch() {
    files.delete { delete(sourcesDir) }
    for ((name, url) in urls.get()) {
      extract(name, url, sha256s.get().getValue(name), sourcesDir.dir(name), dropTopDirectory = true)
    }
  }
}

val llamaSourcesDir = layout.buildDirectory.dir("llama/sources")

// The llama.cpp release the local models run on, the KleidiAI release its CPU backend pins (ggml's
// KLEIDIAI_COMMIT_TAG), which ggml would otherwise download, unchecked, while CMake configures, and Khronos's OpenCL
// headers, which its OpenCL backend and the OpenCL probe compile against.
val llamaSources = tasks.register<LlamaSources>("llamaSources") {
  description = "Fetches llama.cpp, the KleidiAI kernels and the OpenCL headers for the local models' native build."
  urls.set(
    mapOf(
      "llama.cpp" to "https://github.com/ggml-org/llama.cpp/archive/refs/tags/v0.8.0.tar.gz",
      "kleidiai" to "https://github.com/ARM-software/kleidiai/releases/download/v1.32.0/kleidiai-v1.32.0-src.tar.gz",
      "opencl-headers" to "https://github.com/KhronosGroup/OpenCL-Headers/archive/refs/tags/v2026.05.29.tar.gz",
    ),
  )
  sha256s.set(
    mapOf(
      "llama.cpp" to "51b1e025d7b12e83fa55736e65bc254acd9d23e49f546be7531368fef82210ee",
      "kleidiai" to "a48d373e7c5d721a0aecbf5ddaf0bdf245bc8064e6b84086f13db0e102b553a6",
      "opencl-headers" to "d9e6c48357de5002da11ce45de600e0c3ffe6ab4f628a3b9fe2b38603161658a",
    ),
  )
  sourcesDir.set(llamaSourcesDir)
}

// The native build reads the fetched sources; AGP names its CMake tasks per variant and ABI.
tasks.matching { it.name.startsWith("configureCMake") || it.name.startsWith("buildCMake") }.configureEach {
  dependsOn(syntaxSources, llamaSources)
}

android {
  namespace = "app.oopbot"
  compileSdk = 37

  defaultConfig {
    applicationId = "app.oopbot"
    minSdk = 29
    targetSdk = 37
    // Release builds get both from .github/workflows/release.yml; local builds keep these placeholders.
    versionCode = providers.gradleProperty("oopbot.versionCode").map(String::toInt).getOrElse(1)
    versionName = providers.gradleProperty("oopbot.versionName").getOrElse("0.0.0-dev")
    ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    externalNativeBuild {
      cmake {
        arguments += "-DTREE_SITTER_SOURCES=${syntaxSourcesDir.get().asFile}"
        arguments += "-DLLAMA_SOURCES=${llamaSourcesDir.get().asFile}"
        arguments += "-DOPENCL_HEADERS=${llamaSourcesDir.get().dir("opencl-headers").asFile}"
        // Only the app's libraries: llama.cpp's tools and examples would build for nothing.
        targets += listOf("oopbot-syntax", "oopbot-llama", "oopbot-opencl-probe")
      }
    }
  }

  ndkVersion = "30.0.16248370"

  externalNativeBuild {
    cmake {
      path = file("src/main/cpp/CMakeLists.txt")
      version = "4.1.2"
    }
  }

  // The grammars' parse tables compress about tenfold, so the APK stores them compressed.
  packaging { jniLibs { useLegacyPackaging = true } }

  buildFeatures {
    aidl = true
    compose = true
  }

  // Android 13 and later list OOPBoT under Settings › Apps › Language with every locale it has strings for, read from
  // the values-* folders; src/main/res/resources.properties names the locale of the unqualified values folder.
  androidResources { generateLocaleConfig = true }

  // Debug builds carry the en-XA and ar-XB pseudolocales: switched to one, any text that skips the string resources
  // stays plain English, and layouts show how they take longer or right-to-left text.
  //
  // Debug builds are OOPBoT Dev, installable beside the release: their own package here, and in src/debug their own
  // name and folders in Termux and helper ports (TermuxBuild, with the release's in src/release), so both can share one
  // Termux without touching each other's state.
  buildTypes {
    debug {
      isPseudoLocalesEnabled = true
      applicationIdSuffix = ".debug"
    }
    // Google Play requires at least 25% shrinking, optimization and obfuscation of apps with over 10 MB of DEX code.
    // Only the release is minified, so test that build on an emulator before cutting a release (AGENTS.md).
    release {
      isMinifyEnabled = true
      isShrinkResources = true
      // LiteRT-LM's AAR ships no consumer rules, and its native code calls back into its Kotlin classes by name.
      proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro", "litertlm-rules.pro")
    }
  }

  // Production classes log through android.util.Log, whose JVM stub otherwise throws in unit tests.
  testOptions {
    unitTests.isReturnDefaultValues = true
    // Compose UI tests under Robolectric read real resources (strings, drawables).
    unitTests.isIncludeAndroidResources = true
    unitTests.all { test ->
      // A hung test must fail visibly, not hold the CI job until the runner gives up.
      test.timeout.set(Duration.ofMinutes(10))
      providers.systemProperty("robolectric.dependency.repo.url").orNull?.let { url ->
        test.systemProperty("robolectric.dependency.repo.url", url)
      }
      providers.systemProperty("robolectric.dependency.repo.id").orNull?.let { id ->
        test.systemProperty("robolectric.dependency.repo.id", id)
      }
    }
  }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_21
    targetCompatibility = JavaVersion.VERSION_21
  }
}

val composeReportsEnabled = providers.gradleProperty("oopbot.composeReports").map(String::toBoolean).getOrElse(false)

composeCompiler {
  if (composeReportsEnabled) {
    val reportsDir = layout.buildDirectory.dir("compose_compiler")
    reportsDestination.set(reportsDir)
    metricsDestination.set(reportsDir)
  }
}

tasks.matching { it.name == "compileDebugKotlin" || it.name == "compileReleaseKotlin" }.configureEach {
  inputs.property("oopbot.composeReports", composeReportsEnabled)
  if (composeReportsEnabled) {
    outputs.dir(layout.buildDirectory.dir("compose_compiler"))
  }
}

androidComponents {
  onVariants { variant ->
    variant.sources.assets?.addGeneratedSourceDirectory(hostBuild, HostBundle::outputDir)
    variant.sources.assets?.addGeneratedSourceDirectory(syntaxSources, SyntaxSources::assetsDir)
  }
}

java {
  toolchain {
    languageVersion = JavaLanguageVersion.of(21)
  }
}

detekt {
  buildUponDefaultConfig.set(true)
  config.setFrom(rootProject.file("config/detekt.yml"))
  failOnSeverity.set(dev.detekt.gradle.extensions.FailOnSeverity.Info)
}

// detekt only prints a count when the code it analyzes doesn't compile against its classpath, then skips the rules that
// need types there; that silently weakens the check, so it fails the task instead.
tasks.withType<dev.detekt.gradle.Detekt>().configureEach {
  jvmTarget.set("21")
  val analysisErrors = StringBuilder()
  logging.addStandardOutputListener { text ->
    if ("compiler errors found during analysis" in text) analysisErrors.append(text)
  }
  doLast {
    if (analysisErrors.isEmpty()) return@doLast
    throw GradleException("detekt couldn't analyze all of $name's sources: ${analysisErrors.trim()}")
  }
}

// The debug variant's tasks rather than detektMain and detektTest, so that src/debug is checked too. The variant's
// classpath lacks the Java that AIDL generates for the :inference process's binder, which kotlinc compiles from source,
// so detektDebug also gets javac's classes; without them it can't resolve InferenceProcess and InferenceService. The
// plugin sets the classpath as a convention, which adding to would drop, so this sets the plugin's entries again.
tasks.withType<dev.detekt.gradle.Detekt>().named { it == "detektDebug" }.configureEach {
  val kotlinCompile = tasks.named<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>("compileDebugKotlin")
  classpath.setFrom(
    kotlinCompile.map { it.destinationDirectory },
    kotlinCompile.map { it.libraries },
    tasks.named("compileDebugJavaWithJavac"),
  )
}

tasks.named("check") {
  dependsOn("detektDebug", "detektDebugUnitTest", hostCheck)
}

dependencies {
  implementation(platform("androidx.compose:compose-bom:2026.09.00"))
  implementation("androidx.activity:activity-compose:1.13.0")
  implementation("androidx.compose.material3:material3")
  implementation("androidx.core:core-ktx:1.19.1")
  implementation("androidx.lifecycle:lifecycle-process:2.11.0")
  implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
  // Runs .litertlm models in the :inference process (localmodel/engine/litert).
  implementation("com.google.ai.edge.litertlm:litertlm-android:0.19.0")
  implementation("com.mikepenz:multiplatform-markdown-renderer-m3:0.46.0")
  implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
  // Lint ranks the 0.1.0-20260909 main snapshot above alpha02 by name, but that snapshot is the older build.
  //noinspection GradleDependency
  implementation("io.github.sagernet:libghostty-android:0.1.0-alpha02")
  //noinspection GradleDependency
  implementation("io.github.sagernet:libghostty-android-compose:0.1.0-alpha02")
  testImplementation("androidx.test:core:1.7.0")
  // Compose harness spike (E3 layer 2): leaf-sheet UI tests under Robolectric, version from the BOM.
  testImplementation("androidx.compose.ui:ui-test-junit4")
  // Declares ComponentActivity in the debug manifest so createComposeRule can launch it under Robolectric.
  debugImplementation("androidx.compose.ui:ui-test-manifest")
  testImplementation("junit:junit:4.13.2")
  testImplementation("org.json:json:20260814")
  // Real Android SQLiteOpenHelper + FTS4 verification on API 29 and 35 without an emulator.
  testImplementation("org.robolectric:robolectric:4.16.1")
  // Real SQLite WAL + FTS4 execution in JVM tests against the production schema and queries.
  testImplementation("org.xerial:sqlite-jdbc:3.54.1.0")
  // Virtual time for the local model scheduler's reservations and idle unload.
  testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")
}
