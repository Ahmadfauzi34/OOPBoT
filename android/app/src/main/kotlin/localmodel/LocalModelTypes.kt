package app.oopbot.localmodel

import app.oopbot.localmodel.engine.Backend
import app.oopbot.localmodel.engine.EngineKind
import java.io.File

/**
 * One downloadable file of a [CatalogModel]: the same model built for one engine and backend. [socModels] lists the
 * `Build.SOC_MODEL` values an NPU build was compiled for; it's empty for files that run on any phone.
 */
internal data class ModelArtifact(
  val engine: EngineKind,
  val backend: Backend,
  val url: String,
  val sha256: String,
  val sizeBytes: Long,
  val fileName: String,
  /**
   * The most context the engine can start this build with: fixed when the build is compiled for one, as NPU builds are.
   * [EngineChoice][app.oopbot.localmodel.catalog.EngineChoice] decides how much of it this phone gets.
   */
  val contextLimit: Int,
  val socModels: Set<String> = emptySet(),
)

/**
 * A model OOPBoT offers, with every build of it; [id] is its model id under the `oopbot-local` provider in the engine.
 * [cacheBytesPerToken] is what its attention cache takes per token of context at 16 bits, which decides whether a phone
 * has the memory for a longer context.
 */
internal data class CatalogModel(
  val id: String,
  val name: String,
  val reasoning: Boolean,
  val cacheBytesPerToken: Long,
  val artifacts: List<ModelArtifact>,
)

/**
 * A model whose chosen [artifact] is downloaded and verified at [file], run with [contextSize] tokens of context, which
 * The engine is told as the model's context window.
 */
internal data class InstalledModel(
  val model: CatalogModel,
  val artifact: ModelArtifact,
  val file: File,
  val contextSize: Int,
)

/** What the `:inference` process is doing. */
internal sealed interface RuntimeState {
  data object Stopped : RuntimeState

  /** [progress] is from 0 to 1, or null until the engine reports some: LiteRT-LM never does. */
  data class Loading(val modelId: String, val progress: Float?) : RuntimeState

  data class Ready(val modelId: String, val engine: EngineKind, val backend: Backend, val contextSize: Int) :
    RuntimeState

  data class Failed(val modelId: String, val message: String) : RuntimeState
}

/** Where one engine session's request to a local model stands, for the chat to show while it waits. */
internal sealed interface SessionActivity {
  /** Behind [position] other requests; [waitingFor] is the model another chat holds, when that's what it waits on. */
  data class Queued(val modelId: String, val waitingFor: String?, val position: Int) : SessionActivity

  /** [progress] is from 0 to 1, or null when unknown, as for [RuntimeState.Loading]. */
  data class Loading(val modelId: String, val progress: Float?) : SessionActivity

  data class ReadingPrompt(val processed: Int, val total: Int, val cached: Int) : SessionActivity

  data class Writing(val tokens: Int, val tokensPerSecond: Float) : SessionActivity
}
