package app.oopbot.ui

import android.app.Application
import android.content.Context
import app.oopbot.app.AppGraph
import app.oopbot.ui.chat.ChatViews
import app.oopbot.ui.files.ExplorerTrees
import app.oopbot.ui.files.TreePersistence
import app.oopbot.ui.git.GitWorkspaces
import java.util.Collections
import java.util.WeakHashMap

/**
 * Long-lived UI-layer state holders (Compose scroll/draft/tree caches) owned by the application alongside [AppGraph],
 * keeping `app/AppGraph` free of `ui/` dependencies.
 */
internal class UiGraph(graph: AppGraph) {
  /** What the chat screens keep of each chat, such as unsent drafts, backed by SQLite across process restarts. */
  val chatViews = ChatViews(graph.database)
  val explorerTrees = ExplorerTrees(graph.fileHost, TreePersistence(graph.explorerCache, graph.scope))
  val gitWorkspaces = GitWorkspaces(graph.gitHost, graph.explorerCache, graph.scope)

  companion object {
    private val graphs = Collections.synchronizedMap(WeakHashMap<Application, UiGraph>())

    fun attach(application: Application, uiGraph: UiGraph) {
      graphs[application] = uiGraph
    }

    fun of(context: Context): UiGraph = checkNotNull(graphs[context.applicationContext as Application]) {
      "UiGraph not attached to ${context.applicationContext}"
    }
  }
}

internal val Context.uiGraph: UiGraph get() = UiGraph.of(this)
