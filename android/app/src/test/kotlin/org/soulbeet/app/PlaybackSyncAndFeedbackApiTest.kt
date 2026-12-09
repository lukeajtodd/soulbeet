package org.soulbeet.app

import kotlinx.coroutines.runBlocking
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.PlaybackFeedbackSignal
import org.soulbeet.app.data.PlaybackQueueTrackDto
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.util.concurrent.atomic.AtomicReference

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class PlaybackSyncAndFeedbackApiTest {

    private val testCfg = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "test-jwt-token",
        username = "listener",
    )

    private fun fakeClient(
        responseJson: String,
        capturedRequest: AtomicReference<Request>,
        capturedBody: AtomicReference<String>,
    ): SoulbeetApiClient {
        val okHttp = OkHttpClient.Builder()
            .addInterceptor { chain ->
                val req = chain.request()
                capturedRequest.set(req)
                val buf = Buffer()
                req.body?.writeTo(buf)
                capturedBody.set(buf.readUtf8())
                Response.Builder()
                    .request(req)
                    .protocol(Protocol.HTTP_1_1)
                    .code(200)
                    .message("OK")
                    .body(responseJson.toResponseBody("application/json; charset=utf-8".toMediaType()))
                    .build()
            }
            .build()
        return SoulbeetApiClient(httpClient = okHttp)
    }

    @Test
    fun getPlaybackSessionParsesPopulatedAndNullResponses() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "session": {
                "queue": [
                  {
                    "id": "s1",
                    "title": "Midnight Run",
                    "artist": "Synth Artist",
                    "album": "Night LP",
                    "album_id": "al-1",
                    "cover_art": "al-1",
                    "duration": 215,
                    "genre": "Synthwave",
                    "rating": 5,
                    "starred": true
                  }
                ],
                "current_index": 0,
                "position_ms": 48200,
                "is_playing": false,
                "source_label": "Drive Mix",
                "device_name": "Desktop",
                "updated_at": 1733764754000
              }
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val session = client.getPlaybackSession(testCfg).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("GET", req.method)
        assertEquals("/api/playback/session", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        assertNotNull(session)
        assertEquals(1, session!!.queue.size)
        assertEquals("s1", session.queue[0].id)
        assertEquals("al-1", session.queue[0].albumId)
        assertEquals("Synthwave", session.queue[0].genre)
        assertEquals(5, session.queue[0].rating)
        assertTrue(session.queue[0].starred)
        assertEquals(48_200L, session.positionMs)
        assertFalse(session.isPlaying)
        assertEquals("Drive Mix", session.sourceLabel)
        assertEquals("Desktop", session.deviceName)
        assertEquals(1_733_764_754_000L, session.updatedAt)

        val nullClient = fakeClient("""{"session":null}""", capturedRequest, capturedBody)
        assertNull(nullClient.getPlaybackSession(testCfg).getOrThrow())
    }

    @Test
    fun putPlaybackSessionSerializesQueueAndDeviceName() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val client = fakeClient("""{"ok":true,"ignored":false}""", capturedRequest, capturedBody)

        val tracks = listOf(
            PlaybackQueueTrackDto(
                id = "s1",
                title = "Track One",
                artist = "Artist One",
                album = "Album One",
                albumId = "al-1",
                coverArt = "cov-1",
                duration = 180L,
                genre = "Electronic",
                rating = 4,
                starred = true,
            ),
        )

        val ok = client.putPlaybackSession(
            config = testCfg,
            queue = tracks,
            currentIndex = 0,
            positionMs = 12_345L,
            isPlaying = true,
            sourceLabel = "Morning Mix",
            deviceName = "Android",
            updatedAt = 1_733_764_800_000L,
        ).getOrThrow()

        assertTrue(ok)
        val req = capturedRequest.get()
        assertEquals("PUT", req.method)
        assertEquals("/api/playback/session", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        val body = JSONObject(capturedBody.get())
        assertEquals("Android", body.getString("device_name"))
        assertEquals("Morning Mix", body.getString("source_label"))
        assertEquals(12_345L, body.getLong("position_ms"))
        assertTrue(body.getBoolean("is_playing"))
        assertEquals(1_733_764_800_000L, body.getLong("updated_at"))
        val qArr = body.getJSONArray("queue")
        assertEquals(1, qArr.length())
        assertEquals("s1", qArr.getJSONObject(0).getString("id"))
        assertEquals(180L, qArr.getJSONObject(0).getLong("duration"))
    }

    @Test
    fun postPlaybackHistorySerializesPayload() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val client = fakeClient("""{"ok":true}""", capturedRequest, capturedBody)

        val ok = client.postPlaybackHistory(
            config = testCfg,
            songId = "s42",
            title = "Neon Skyline",
            artist = "Night Cruiser",
            album = "After Hours",
            albumId = "al-42",
            coverArt = "cov-42",
            durationSecs = 240L,
            playedAt = 1_733_764_900_000L,
        ).getOrThrow()

        assertTrue(ok)
        val req = capturedRequest.get()
        assertEquals("POST", req.method)
        assertEquals("/api/playback/history", req.url.encodedPath)
        val body = JSONObject(capturedBody.get())
        assertEquals("s42", body.getString("song_id"))
        assertEquals("Neon Skyline", body.getString("title"))
        assertEquals("Night Cruiser", body.getString("artist"))
        assertEquals("After Hours", body.getString("album"))
        assertEquals("al-42", body.getString("album_id"))
        assertEquals("cov-42", body.getString("cover_art"))
        assertEquals(240L, body.getLong("duration"))
        assertEquals(1_733_764_900_000L, body.getLong("played_at"))
    }

    @Test
    fun postPlaybackFeedbackSerializesSignalAndParsesQueueRefinement() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "ok": true,
              "remove_song_ids": ["s2", "s4"],
              "replacement_tracks": [
                {
                  "id": "s9",
                  "title": "Fresh Track",
                  "artist": "Good Act",
                  "album": "New LP",
                  "album_id": "al-9",
                  "cover_art": "cov-9",
                  "duration": 205,
                  "genre": "Electronic",
                  "rating": 5,
                  "starred": false
                }
              ]
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val resp = client.postPlaybackFeedback(
            config = testCfg,
            songId = "s1",
            artist = "Skipped Artist",
            track = "Bad Track",
            genre = "Electronic",
            signal = PlaybackFeedbackSignal.QUICK_SKIP,
            remainingQueueIds = listOf("s2", "s3", "s4"),
        ).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("POST", req.method)
        assertEquals("/api/playback/feedback", req.url.encodedPath)
        val body = JSONObject(capturedBody.get())
        assertEquals("s1", body.getString("song_id"))
        assertEquals("Skipped Artist", body.getString("artist"))
        assertEquals("Bad Track", body.getString("track"))
        assertEquals("Electronic", body.getString("genre"))
        assertEquals("quick_skip", body.getString("signal"))
        assertEquals(listOf("s2", "s3", "s4"), (0 until body.getJSONArray("remaining_queue_ids").length()).map {
            body.getJSONArray("remaining_queue_ids").getString(it)
        })

        assertTrue(resp.ok)
        assertEquals(listOf("s2", "s4"), resp.removeSongIds)
        assertEquals(1, resp.replacementTracks.size)
        assertEquals("s9", resp.replacementTracks[0].id)
        assertEquals("Fresh Track", resp.replacementTracks[0].title)
    }
}
