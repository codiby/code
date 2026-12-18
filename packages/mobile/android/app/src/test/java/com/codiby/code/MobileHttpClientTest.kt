package com.codiby.code

import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class MobileHttpClientTest {
    @Test fun configuresHttpClientWithPingsTimeoutsAndSharedPool() {
        val client = MobileHttpClient.configureHttp(OkHttpClient.Builder()).build()

        assertSame(MobileHttpClient.connectionPool, client.connectionPool)
        assertEquals(MobileHttpClient.HTTP_PING_INTERVAL_SECONDS * 1_000L, client.pingIntervalMillis.toLong())
        assertEquals(MobileHttpClient.HTTP_CONNECT_TIMEOUT_SECONDS * 1_000L, client.connectTimeoutMillis.toLong())
        assertEquals(MobileHttpClient.HTTP_WRITE_TIMEOUT_SECONDS * 1_000L, client.writeTimeoutMillis.toLong())
        assertEquals(MobileHttpClient.HTTP_READ_TIMEOUT_SECONDS * 1_000L, client.readTimeoutMillis.toLong())
        assertTrue(client.retryOnConnectionFailure)
    }

    @Test fun configuresWebSocketClientWithKeepAlivePings() {
        val client = MobileHttpClient.configureWebSocket(OkHttpClient.Builder()).build()

        assertEquals(MobileHttpClient.WS_PING_INTERVAL_SECONDS * 1_000L, client.pingIntervalMillis.toLong())
    }

    @Test fun evictIdleSafelyClearsEmptyPool() {
        MobileHttpClient.evictIdle()
        assertEquals(0, MobileHttpClient.connectionPool.idleConnectionCount())
    }
}
