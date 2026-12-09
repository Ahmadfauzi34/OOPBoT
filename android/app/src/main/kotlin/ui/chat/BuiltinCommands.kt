package app.oopbot.ui.chat

import app.oopbot.R
import app.oopbot.agent.AgentProcessState
import app.oopbot.agent.RpcError
import app.oopbot.agent.cloneSession
import app.oopbot.agent.compact
import app.oopbot.agent.exportHtml
import app.oopbot.agent.fork
import app.oopbot.agent.forkMessages
import app.oopbot.agent.lastAssistantText
import app.oopbot.agent.sessionStats
import app.oopbot.ui.sidebar.joinPath
import app.oopbot.ui.sidebar.tildePath
import kotlinx.coroutines.launch

/** What built-in commands open beyond the chat's own controller. */
internal interface ChatNavigator {
  fun openSheet(sheet: ChatSheet)

  /** A new chat in this chat's project. */
  fun newChat()

  /** The tab menu of the chats in this chat's workspace. */
  fun openTabs()

  fun openSettings()
}

/** Runs the engine's interactive commands with OOPBoT's own screens and the engine's RPC equivalents. */
internal class BuiltinCommands(private val controller: ChatController, private val navigator: ChatNavigator) {
  private val process get() = controller.process

  fun run(invocation: BuiltinInvocation) {
    val argument = invocation.argument
    when (invocation.command) {
      BuiltinCommand.Settings, BuiltinCommand.Login, BuiltinCommand.Logout -> navigator.openSettings()

      BuiltinCommand.Model -> model(argument)

      BuiltinCommand.Thinking -> thinking(argument)

      BuiltinCommand.Export -> controller.launchRpc {
        controller.show(R.string.chat_exported, displayPath(process.exportHtml(exportPath(argument))))
      }

      BuiltinCommand.Copy -> controller.launchRpc {
        val text = process.lastAssistantText()
        if (text.isNullOrBlank()) controller.show(R.string.chat_copy_nothing) else controller.copy(text)
      }

      BuiltinCommand.Name -> if (argument.isEmpty()) {
        navigator.openSheet(
          ChatSheet.Rename,
        )
      } else {
        controller.rename(argument)
      }

      BuiltinCommand.Session -> controller.launchRpc {
        navigator.openSheet(ChatSheet.SessionInfo(process.sessionStats()))
      }

      BuiltinCommand.Fork -> controller.launchRpc {
        val messages = process.forkMessages()
        if (messages.isEmpty()) {
          controller.show(
            R.string.chat_fork_nothing,
          )
        } else {
          navigator.openSheet(ChatSheet.Fork(messages))
        }
      }

      BuiltinCommand.Clone -> controller.launchRpc {
        controller.show(if (process.cloneSession()) R.string.chat_cloned else R.string.chat_cancelled_by_extension)
      }

      BuiltinCommand.New -> navigator.newChat()

      BuiltinCommand.Compact -> compact(argument)

      BuiltinCommand.Resume -> navigator.openTabs()

      BuiltinCommand.Reload ->
        if (process.holdsEngine.value) navigator.openSheet(ChatSheet.ConfirmReload) else controller.reload()
    }
  }

  /**
   * Once the engine starts compacting it reports a failure in the stream as well as in its answer, so only a
   * The engine that never got the command (not running) gets a snackbar.
   */
  private fun compact(instructions: String) {
    controller.scope.launch {
      try {
        process.compact(instructions)
      } catch (error: RpcError) {
        if (process.state.value != AgentProcessState.Ready) controller.show(error.message)
      }
    }
  }

  /** Forks from the user message [entryId] and puts its text in the composer to edit and resend. */
  fun fork(entryId: String) = controller.launchRpc {
    val text = process.fork(entryId)
    if (text == null) {
      controller.show(R.string.chat_cancelled_by_extension)
    } else {
      controller.setDraftText(text)
      controller.show(R.string.chat_forked)
    }
  }

  /** `/model provider/id` (or a bare id) switches when exactly one model matches; otherwise the picker opens on it. */
  private fun model(query: String) {
    if (query.isEmpty()) return navigator.openSheet(ChatSheet.Model())
    controller.launchRpc {
      val match = process.availableModels().singleOrNull { model ->
        val id = model.optString("id")
        id.equals(query, ignoreCase = true) || "${model.optString("provider")}/$id".equals(query, ignoreCase = true)
      }
      if (match == null) {
        navigator.openSheet(ChatSheet.Model(query))
      } else {
        controller.setModel(match.optString("provider"), match.optString("id"))
      }
    }
  }

  /** `/thinking level` sets a level the model offers; `/thinking` alone opens the model sheet, which lists them. */
  private fun thinking(level: String) {
    if (level.isEmpty()) return navigator.openSheet(ChatSheet.Model())
    controller.launchRpc {
      val levels = process.availableThinkingLevels()
      val match = levels.firstOrNull { it.equals(level, ignoreCase = true) }
      if (match == null) {
        controller.show(R.string.chat_thinking_levels, levels.joinToString())
      } else {
        controller.setThinkingLevel(match)
      }
    }
  }

  /** Where `/export` [argument] writes; see [remoteExportPath]. */
  private fun exportPath(argument: String): String {
    val names = controller.folderNames
    if (!names.isRemote(process.cwd)) return argument
    return remoteExportPath(argument, names.home, process.sessionFile.value)
  }

  /** The engine resolves a relative export path against the chat's cwd; shown `~`-relative like other paths. */
  private fun displayPath(path: String): String {
    val absolute = if (path.startsWith("/")) path else "${process.cwd.trimEnd('/')}/$path"
    val home = controller.home ?: return absolute
    return tildePath(absolute, home)
  }
}

/**
 * Where `/export` [argument] writes in a remote workspace. The engine puts a blank or relative path in its cwd, which there is
 * the stand-in folder on the phone that the user never sees, so it goes to the Termux [home] instead, a blank one under
 * the name the engine would give it from the [sessionFile]. The file stays on the phone either way, as the engine runs there. The engine
 * expands only `~` and `~/…` itself; an in-memory session (no [sessionFile]) is left for the engine to refuse.
 */
internal fun remoteExportPath(argument: String, home: String, sessionFile: String?): String {
  if (argument.startsWith('/') || argument == "~" || argument.startsWith("~/")) return argument
  val name = argument.ifBlank {
    sessionFile ?: return argument
    "engine-session-" + sessionFile.substringAfterLast('/').removeSuffix(".jsonl") + ".html"
  }
  return joinPath(home, name)
}
