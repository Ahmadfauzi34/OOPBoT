package io.jeph.oopbot.ui

import android.content.Context
import io.jeph.oopbot.app.AppGraph
import io.jeph.oopbot.ui.chat.ChatViews
import io.jeph.oopbot.ui.files.ExplorerTrees
import io.jeph.oopbot.ui.git.GitWorkspaces

/**
 * Long-lived UI-layer state holders (Compose scroll/draft/tree caches) owned by the application alongside [AppGraph],
 * keeping `app/AppGraph` free of `ui/` dependencies.
 */
internal class UiGraph(graph: AppGraph) {
  /** What the chat screens keep of each chat, such as unsent drafts, backed by SQLite across process restarts. */
  val chatViews = ChatViews(graph.database)
  val explorerTrees = ExplorerTrees(graph.fileHost, graph.explorerCache, graph.scope)
  val gitWorkspaces = GitWorkspaces(graph.gitHost, graph.explorerCache, graph.scope)
}

internal interface UiGraphOwner {
  val uiGraph: UiGraph
}

internal val Context.uiGraph: UiGraph get() = (applicationContext as UiGraphOwner).uiGraph
