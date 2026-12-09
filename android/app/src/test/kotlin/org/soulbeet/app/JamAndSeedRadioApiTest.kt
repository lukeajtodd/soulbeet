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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AcquireCandidateGroup
import org.soulbeet.app.data.JamClientMessage
import org.soulbeet.app.data.JamPlaybackAction
import org.soulbeet.app.data.JamQueueItemInputUi
import org.soulbeet.app.data.JamRole
import org.soulbeet.app.data.JamServerEvent
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.util.concurrent.atomic.AtomicReference

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class JamAndSeedRadioApiTest {

    private val testCfg = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "test-jwt-token",
        username = "todd",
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
    fun startSeedRadioWrapsReqAndParsesOwnedAndPrefetchTracks() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "radio_id": "rad-1",
              "seed_label": "Kavinsky — Nightcall",
              "owned_tracks": [
                {
                  "song_id": "s1",
                  "title": "Nightcall",
                  "artist": "Kavinsky",
                  "album": "OutRun",
                  "duration": 258,
                  "rating": 5,
                  "starred": true,
                  "reason": {"kind": "radio_seed", "seed_artist": "Kavinsky"}
                }
              ],
              "prefetch_candidates": [
                {
                  "artist": "College",
                  "track": "A Real Hero",
                  "album": "Drive",
                  "mbid": "mbid-hero",
                  "score": 0.9,
                  "signals": ["similar_artist"],
                  "source": "labs",
                  "artist_mbid": "ar-mbid",
                  "reason": {"kind": "similar_artist", "seed_artist": "Kavinsky", "artist": "College"}
                }
              ]
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val res = client.startSeedRadio(
            config = testCfg,
            seedSongId = "s1",
            seedArtist = "Kavinsky",
            seedTrack = "Nightcall",
            limit = 25,
        ).getOrThrow()

        val req = capturedRequest.get()
        assertNotNull(req)
        assertEquals("POST", req.method)
        assertEquals("/api/radio/start", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        val envelope = JSONObject(capturedBody.get())
        val inner = envelope.getJSONObject("req")
        assertEquals("s1", inner.getString("seed_song_id"))
        assertEquals("Kavinsky", inner.getString("seed_artist"))
        assertEquals("Nightcall", inner.getString("seed_track"))
        assertEquals(25, inner.getInt("limit"))

        assertEquals("rad-1", res.radioId)
        assertEquals("Kavinsky — Nightcall", res.seedLabel)
        assertEquals(1, res.ownedTracks.size)
        assertEquals(258L, res.ownedTracks[0].durationSecs)
        assertEquals(5, res.ownedTracks[0].rating)
        assertTrue(res.ownedTracks[0].starred)
        assertEquals("Radio seed", res.ownedTracks[0].reasonLabel)
        assertEquals(1, res.prefetchCandidates.size)
        assertEquals("College", res.prefetchCandidates[0].artist)
        assertEquals("A Real Hero", res.prefetchCandidates[0].track)
        assertEquals("Similar to Kavinsky", res.prefetchCandidates[0].reasonLabel)
    }

    @Test
    fun jamHttpEndpointsSendExpectedPayloadsAndParseRoomSnapshots() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val roomJson = """
            {
              "room_id": "room-1",
              "code": "ABC234",
              "host_user_id": "u1",
              "is_public": true,
              "guests_can_control": false,
              "members": [
                {"user_id": "u1", "username": "todd", "role": "host", "listening_locally": false}
              ],
              "queue": [
                {
                  "id": "q1",
                  "song_id": "s1",
                  "title": "Song",
                  "artist": "Artist",
                  "album": "Album",
                  "duration_secs": 180,
                  "cover_art_url": "/api/cover-art/c1",
                  "added_by_user_id": "u1",
                  "added_by_username": "todd"
                }
              ],
              "playback": {
                "current_index": 0,
                "is_playing": true,
                "position_ms": 5000,
                "server_time_ms": 1732560000000
              }
            }
        """.trimIndent()

        val client = fakeClient(roomJson, capturedRequest, capturedBody)
        val created = client.createJam(testCfg, isPublic = true, guestsCanControl = false).getOrThrow()
        assertEquals("/api/jam", capturedRequest.get().url.encodedPath)
        val createBody = JSONObject(capturedBody.get())
        assertTrue(createBody.getBoolean("is_public"))
        assertEquals(false, createBody.getBoolean("guests_can_control"))
        assertEquals("ABC234", created.code)
        assertTrue(created.isHost("todd"))
        assertEquals(JamRole.HOST, created.members[0].role)
        assertEquals(1, created.queue.size)
        assertEquals("todd", created.queue[0].addedByUsername)

        val joined = client.joinJam(testCfg, "ABC234").getOrThrow()
        assertEquals("/api/jam/ABC234/join", capturedRequest.get().url.encodedPath)
        assertEquals("room-1", joined.roomId)

        client.leaveJam(testCfg, "room-1").getOrThrow()
        assertEquals("/api/jam/room-1/leave", capturedRequest.get().url.encodedPath)

        client.endJam(testCfg, "room-1").getOrThrow()
        assertEquals("/api/jam/room-1/end", capturedRequest.get().url.encodedPath)
    }

    @Test
    fun jamWsMessagesSerializeAndParseMatchingRustSerdeContract() {
        val pingJson = JSONObject(JamClientMessage.Ping(1234L).toJson())
        assertEquals("ping", pingJson.getString("type"))
        assertEquals(1234L, pingJson.getLong("client_ts_ms"))

        val addJson = JSONObject(
            JamClientMessage.QueueAdd(
                JamQueueItemInputUi(
                    songId = "song-1",
                    title = "Track",
                    artist = "Artist",
                    album = "Album",
                    durationSecs = 215L,
                    coverArtUrl = "/api/cover-art/al-1",
                ),
            ).toJson(),
        )
        assertEquals("queue_add", addJson.getString("type"))
        assertEquals("song-1", addJson.getJSONObject("item").getString("song_id"))

        val seekJson = JSONObject(
            JamClientMessage.PlaybackControl(JamPlaybackAction.Seek(42_000L)).toJson(),
        )
        assertEquals("playback_control", seekJson.getString("type"))
        assertEquals("seek", seekJson.getJSONObject("action").getString("type"))
        assertEquals(42_000L, seekJson.getJSONObject("action").getLong("position_ms"))

        val pongEvent = JamServerEvent.parse("""{"type":"pong","client_ts_ms":100,"server_ts_ms":200}""")
        assertEquals(JamServerEvent.Pong(100L, 200L), pongEvent)

        val closedEvent = JamServerEvent.parse("""{"type":"room_closed","reason":"Host ended"}""")
        assertEquals(JamServerEvent.RoomClosed("Host ended"), closedEvent)

        val playbackEvent = JamServerEvent.parse(
            """{"type":"playback_updated","current_index":1,"is_playing":true,"position_ms":9000,"server_time_ms":50000}""",
        ) as JamServerEvent.PlaybackUpdated
        assertEquals(1, playbackEvent.playback.currentIndex)
        assertTrue(playbackEvent.playback.isPlaying)
        assertEquals(9000L, playbackEvent.playback.positionMs)
    }

    @Test
    fun queueManualDownloadPostsWrappedDownloadRequestToDownloadsQueue() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val client = fakeClient("""[]""", capturedRequest, capturedBody)

        val candidate = AcquireCandidateGroup(
            source = "peer42",
            groupId = "grp-42",
            title = "Acid Rain",
            artist = "Masami",
            itemCount = 1,
            totalSizeBytes = 30_000_000L,
            quality = "FLAC",
            score = 0.61,
            itemsJson = """[{"id":"file-42","backend":"slskd","source":"peer42"}]""",
        )

        val res = client.queueManualDownload(testCfg, searchId = "srch-42", candidate = candidate)
        assertTrue(res.isSuccess)
        assertEquals("/api/downloads/queue", capturedRequest.get().url.encodedPath)
        val reqBody = JSONObject(capturedBody.get()).getJSONObject("req")
        assertEquals("srch-42", reqBody.getString("search_id"))
        assertEquals(1, reqBody.getJSONArray("items").length())
        assertEquals("file-42", reqBody.getJSONArray("items").getJSONObject(0).getString("id"))
    }

    @Test
    fun startEntityRadioSendsSeedTypeAndSeedIdInsideReqEnvelope() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "radio_id": "rad-album-99",
              "seed_label": "OutRun",
              "owned_tracks": [
                {
                  "song_id": "s10",
                  "title": "ProtoVision",
                  "artist": "Kavinsky",
                  "album": "OutRun",
                  "duration": 206,
                  "rating": 4,
                  "starred": false
                }
              ],
              "prefetch_candidates": []
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val res = client.startEntityRadio(
            config = testCfg,
            seedType = "album",
            seedId = "al-99",
            label = "OutRun",
            limit = 20,
        ).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("POST", req.method)
        assertEquals("/api/radio/start", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        val inner = JSONObject(capturedBody.get()).getJSONObject("req")
        assertEquals("album", inner.getString("seed_type"))
        assertEquals("al-99", inner.getString("seed_id"))
        assertEquals(20, inner.getInt("limit"))

        assertEquals("rad-album-99", res.radioId)
        assertEquals("OutRun", res.seedLabel)
        assertEquals(1, res.ownedTracks.size)
        assertEquals("s10", res.ownedTracks[0].songId)
    }

    @Test
    fun continueQueuePostsUnwrappedJsonAndParsesPlaybackQueueTracks() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "ok": true,
              "seed_summary": "Synthwave & Outrun",
              "tracks": [
                {
                  "id": "s21",
                  "title": "Pacific Coast Highway",
                  "artist": "Kavinsky",
                  "album": "Nightcall EP",
                  "album_id": "al-21",
                  "cover_art": "cov-21",
                  "duration": 222,
                  "genre": "Synthwave",
                  "rating": 5,
                  "starred": true
                },
                {
                  "id": "s22",
                  "title": "Turbo Killer",
                  "artist": "Carpenter Brut",
                  "album": "Trilogy",
                  "duration": 208
                }
              ]
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val res = client.continueQueue(
            config = testCfg,
            recentSongIds = listOf("s1", "s2"),
            excludeSongIds = listOf("s1", "s2", "s3"),
            limit = 12,
        ).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("POST", req.method)
        assertEquals("/api/radio/continue", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        val body = JSONObject(capturedBody.get())
        assertEquals(listOf("s1", "s2"), List(body.getJSONArray("recent_song_ids").length()) {
            body.getJSONArray("recent_song_ids").getString(it)
        })
        assertEquals(listOf("s1", "s2", "s3"), List(body.getJSONArray("exclude_song_ids").length()) {
            body.getJSONArray("exclude_song_ids").getString(it)
        })
        assertEquals(12, body.getInt("limit"))

        assertTrue(res.ok)
        assertEquals("Synthwave & Outrun", res.seedSummary)
        assertEquals(2, res.tracks.size)
        assertEquals("s21", res.tracks[0].id)
        assertEquals("al-21", res.tracks[0].albumId)
        assertEquals(5, res.tracks[0].rating)
        assertTrue(res.tracks[0].starred)
        assertEquals("s22", res.tracks[1].id)
        assertEquals("Carpenter Brut", res.tracks[1].artist)
    }
}
