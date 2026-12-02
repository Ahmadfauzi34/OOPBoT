package io.jeph.oopbot.host

import org.json.JSONArray

/** Host RPC operations needed by session persistence, abstracted from [HostClient] for unit tests. */
internal interface SessionHost {
  suspend fun sessions(): List<SessionInfo>

  suspend fun deleteSessions(paths: List<String>)

  suspend fun sessionMessages(path: String): JSONArray
}
