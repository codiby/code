package com.codiby.code

import android.content.Context
import com.facebook.react.modules.network.OkHttpClientProvider
import com.facebook.react.modules.websocket.WebSocketModule
import okhttp3.ConnectionPool
import okhttp3.OkHttpClient
import java.util.concurrent.TimeUnit

/**
 * Configures React Native's OkHttp clients so cellular NAT idle drops behind
 * Cloudflare (HTTP/2) cannot wedge `fetch()` or silently stall `/ws`.
 *
 * React Native's default `OkHttpClientProvider` sets `connectTimeout(0)`,
 * `readTimeout(0)`, `writeTimeout(0)`, no `pingInterval`, and OkHttp's default
 * 5-minute `ConnectionPool`. On 5G, carrier NAT often drops idle TCP flows in
 * 60–180 s without sending FIN/RST. An HTTP/2 connection then looks healthy in
 * the pool while every `fetch` multiplexed onto it hangs until JS's
 * `AbortController` fires — and cancelling an HTTP/2 call only sends
 * `RST_STREAM`, leaving the dead TCP connection wedged in the pool.
 */
object MobileHttpClient {
    const val HTTP_KEEP_ALIVE_SECONDS = 25L
    const val HTTP_PING_INTERVAL_SECONDS = 15L
    const val HTTP_CONNECT_TIMEOUT_SECONDS = 10L
    const val HTTP_WRITE_TIMEOUT_SECONDS = 15L
    const val HTTP_READ_TIMEOUT_SECONDS = 45L
    const val WS_PING_INTERVAL_SECONDS = 25L

    /** Shared across React Native's NetworkingModule so we can evict idle sockets on resume / network change / probe failure. */
    val connectionPool = ConnectionPool(5, HTTP_KEEP_ALIVE_SECONDS, TimeUnit.SECONDS)

    @Volatile
    private var installed = false

    private val networkListener: (NetworkWatcher.State) -> Unit = { _ -> evictIdle() }

    /**
     * Installs the custom OkHttp factory and WebSocket ping builder.
     * Must run in [MainApplication.onCreate] before React Native initializes.
     */
    @Synchronized
    fun install(context: Context) {
        if (installed) return
        val appContext = context.applicationContext
        OkHttpClientProvider.setOkHttpClientFactory {
            configureHttp(OkHttpClientProvider.createClientBuilder(appContext)).build()
        }
        WebSocketModule.setCustomClientBuilder { builder ->
            configureWebSocket(builder)
        }
        NetworkWatcher.start(appContext)
        NetworkWatcher.addListener(networkListener)
        installed = true
    }

    /** Applies mobile-safe pool, HTTP/2 ping, and socket timeouts to an HTTP builder. */
    fun configureHttp(builder: OkHttpClient.Builder): OkHttpClient.Builder = builder
        .connectionPool(connectionPool)
        .pingInterval(HTTP_PING_INTERVAL_SECONDS, TimeUnit.SECONDS)
        .connectTimeout(HTTP_CONNECT_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        .writeTimeout(HTTP_WRITE_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        .readTimeout(HTTP_READ_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)

    /** Keeps frontend `/ws` sockets alive through Cloudflare / NAT idle timeouts and detects dead links. */
    fun configureWebSocket(builder: OkHttpClient.Builder): OkHttpClient.Builder = builder
        .pingInterval(WS_PING_INTERVAL_SECONDS, TimeUnit.SECONDS)

    /**
     * Closes idle pooled sockets (active in-flight requests are untouched).
     * Safe to call from any thread: closing a TLS socket writes close_notify,
     * which Android refuses on the main thread, so it runs on its own thread.
     */
    fun evictIdle() {
        Thread({ runCatching { connectionPool.evictAll() } }, "codiby-evict-idle").start()
    }
}
