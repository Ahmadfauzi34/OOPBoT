package app.oopbot.agent

import app.oopbot.host.HostRejected
import java.io.IOException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class RpcClientTest {
  private val sent = Channel<JSONObject>(Channel.UNLIMITED)
  private val rpc = RpcClient(send = { sent.send(it) }, timeoutMillis = 200)

  @Test
  fun responsesResolveTheirOwnRequestsInAnyOrder() = runBlocking {
    val state = async { rpc.call("get_state") }
    val model = async { rpc.call("set_model", JSONObject().put("provider", "p").put("modelId", "m")) }
    val first = sent.receive()
    val second = sent.receive()

    assertEquals("get_state", first.getString("type"))
    assertEquals("r1", first.getString("id"))
    assertEquals("set_model", second.getString("type"))
    assertEquals("r2", second.getString("id"))
    assertEquals("m", second.getString("modelId"))

    rpc.onResponse(response("r2", "set_model", JSONObject().put("id", "m")))
    rpc.onResponse(response("r1", "get_state", JSONObject().put("messages", JSONArray())))

    assertEquals("m", model.await().getString("id"))
    assertTrue(state.await().has("messages"))
  }

  @Test
  fun missingDataIsAnEmptyObject() = runBlocking {
    val abort = async { rpc.call("abort") }
    rpc.onResponse(JSONObject().put("id", sent.receive().getString("id")).put("type", "response").put("success", true))

    assertEquals(0, abort.await().length())
  }

  @Test
  fun unsuccessfulResponseThrowsRpcError() = runBlocking {
    val call = async { rpcError { rpc.call("set_model") } }
    val id = sent.receive().getString("id")
    rpc.onResponse(
      JSONObject().put("id", id).put("type", "response").put("success", false).put("error", "Model not found: x/y"),
    )

    val error = call.await()
    assertEquals("set_model", error.command)
    assertEquals(RpcError.Reason.Rejected, error.reason)
    assertEquals("Model not found: x/y", error.message)
  }

  @Test
  fun unansweredRequestTimesOutAndALateResponseIsIgnored() = runBlocking {
    val error = rpcError { rpc.call("get_messages") }
    val id = sent.receive().getString("id")
    rpc.onResponse(response(id, "get_messages", JSONObject()))

    assertEquals("get_messages", error.command)
    assertEquals(RpcError.Reason.TimedOut, error.reason)
  }

  @Test
  fun closeFailsWaitingAndLaterCallsWithTheFirstReason() = runBlocking {
    val waiting = async { rpcError { rpc.call("get_state") } }
    sent.receive()
    val refusal = HostRejected("oopbot_version", "OOPBoT 1.0.0 is installed")
    rpc.close(refusal)
    rpc.close()

    assertSame(refusal, waiting.await().cause)
    val later = rpcError { rpc.call("get_messages") }
    assertEquals("get_messages", later.command)
    assertEquals(RpcError.Reason.HostRefused, later.reason)
    assertSame(refusal, later.cause)
  }

  @Test
  fun sendFailureMeansNotRunning() = runBlocking {
    val broken = RpcClient(send = { throw IOException("Socket closed") })

    val error = rpcError { broken.call("prompt") }

    assertEquals(RpcError.Reason.NotRunning, error.reason)
    assertTrue(error.cause is IOException)
  }

  @Test
  fun hangingSendTimesOutInsteadOfWaitingForever() = runBlocking {
    val hanging = RpcClient(send = { awaitCancellation() }, timeoutMillis = 200)

    val error = rpcError { hanging.call("get_state") }

    assertEquals("get_state", error.command)
    assertEquals(RpcError.Reason.TimedOut, error.reason)
  }

  @Test
  fun slowSendWithinTimeoutStillSucceeds() = runBlocking {
    val slow = RpcClient(
      send = {
        delay(50)
        sent.send(it)
      },
      timeoutMillis = 500,
    )
    val call = async { slow.call("get_state") }
    val sentMessage = sent.receive()
    slow.onResponse(response(sentMessage.getString("id"), "get_state", JSONObject().put("messages", JSONArray())))

    assertTrue(call.await().has("messages"))
  }

  private fun response(id: String, command: String, data: JSONObject) = JSONObject()
    .put("id", id)
    .put("type", "response")
    .put("command", command)
    .put("success", true)
    .put("data", data)

  private suspend fun rpcError(block: suspend () -> Unit): RpcError {
    try {
      block()
    } catch (error: RpcError) {
      return error
    }
    throw AssertionError("Expected RpcError")
  }
}
