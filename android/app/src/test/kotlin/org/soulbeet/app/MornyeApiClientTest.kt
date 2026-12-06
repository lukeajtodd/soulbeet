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
import org.soulbeet.app.data.MornyeAcquireBackend
import org.soulbeet.app.data.MornyeAcquireBatchRequest
import org.soulbeet.app.data.MornyeAcquireQuality
import org.soulbeet.app.data.MornyeAcquireTrackInput
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.util.concurrent.atomic.AtomicReference

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class MornyeApiClientTest {

    private val testCfg = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "test-jwt-token",
        username = "todd",
    )

    private fun fakeClient(
        responseJson: String,
        statusCode: Int = 200,
        capturedRequest: AtomicReference<Request> = AtomicReference(),
        capturedBody: AtomicReference<String> = AtomicReference(),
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
                    .code(statusCode)
                    .message(if (statusCode == 202) "Accepted" else "OK")
                    .body(responseJson.toResponseBody("application/json; charset=utf-8".toMediaType()))
                    .build()
            }
            .build()
        return SoulbeetApiClient(httpClient = okHttp)
    }

    @Test
    fun looksLikeMusicUrlRecognizesSupportedPlatformsAndRejectsPlainQueries() {
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("  https://open.spotify.com/track/12345?si=abc  "))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("spotify:album:4aawyAB9vmqN3uQ7FjRGTy"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://music.apple.com/us/album/outrun/654321"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://music.youtube.com/playlist?list=PL123"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://www.youtube.com/watch?v=dQw4w9WgXcQ"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://youtu.be/dQw4w9WgXcQ"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://www.deezer.com/album/302127"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://listen.tidal.com/album/77610756"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://play.qobuz.com/album/0060254728859"))
        assertTrue(SoulbeetApiClient.looksLikeMusicUrl("https://listenbrainz.org/playlist/abc"))

        assertFalse(SoulbeetApiClient.looksLikeMusicUrl(""))
        assertFalse(SoulbeetApiClient.looksLikeMusicUrl("   "))
        assertFalse(SoulbeetApiClient.looksLikeMusicUrl("daft punk discovery"))
        assertFalse(SoulbeetApiClient.looksLikeMusicUrl("https://open.spotify.com/playlist/abc extra"))
        assertFalse(SoulbeetApiClient.looksLikeMusicUrl("https://music.example.com/album/1"))
        assertFalse(SoulbeetApiClient.looksLikeMusicUrl("https://www.youtube.com/@artist"))
        assertFalse(SoulbeetApiClient.looksLikeMusicUrl("spotify:"))
    }

    @Test
    fun fetchMornyeSourcesParsesProvidersAndDownloadSources() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val json = """
            {
              "available": true,
              "search_providers": [
                {"id": "spotify", "name": "Spotify", "enabled": true},
                {"id": "apple_music", "name": "Apple Music", "enabled": true},
                {"id": "youtube_music", "name": "YT Music", "enabled": true},
                {"id": "deezer", "name": "Deezer", "enabled": false}
              ],
              "download_sources": ["tidal", "qobuz", "deezer"]
            }
        """.trimIndent()

        val client = fakeClient(json, capturedRequest = capturedRequest)
        val res = client.fetchMornyeSources(testCfg).getOrThrow()

        val req = capturedRequest.get()
        assertNotNull(req)
        assertEquals("GET", req.method)
        assertEquals("/api/mornye/sources", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        assertTrue(res.available)
        assertEquals(4, res.searchProviders.size)
        assertEquals("spotify", res.searchProviders[0].id)
        assertEquals("Spotify", res.searchProviders[0].name)
        assertTrue(res.searchProviders[0].enabled)
        assertFalse(res.searchProviders[3].enabled)
        assertEquals(listOf("tidal", "qobuz", "deezer"), res.downloadSources)
    }

    @Test
    fun searchMornyeSendsQueryParamsAndParsesTracksAlbumsPlaylistsAndErrors() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val json = """
            {
              "query": "nightcall",
              "sources": ["spotify", "apple_music"],
              "tracks": [
                {
                  "id": "sp-tr-1",
                  "title": "Nightcall",
                  "artist": "Kavinsky",
                  "album": "OutRun",
                  "duration_ms": 258000,
                  "cover_url": "https://cdn.example.com/nightcall.jpg",
                  "external_url": "https://open.spotify.com/track/1",
                  "isrc": "FRZ011000010",
                  "source": "spotify",
                  "in_library": true
                }
              ],
              "albums": [
                {
                  "id": "am-al-1",
                  "title": "OutRun",
                  "artist": "Kavinsky",
                  "release_date": "2013-02-22",
                  "cover_url": "https://cdn.example.com/outrun.jpg",
                  "external_url": "https://music.apple.com/us/album/outrun/1",
                  "source": "apple_music",
                  "in_library": false
                }
              ],
              "playlists": [
                {
                  "id": "sp-pl-1",
                  "title": "Synthwave Classics",
                  "owner": "Editorial",
                  "track_count": 42,
                  "cover_url": "https://cdn.example.com/pl.jpg",
                  "external_url": "https://open.spotify.com/playlist/abc",
                  "source": "spotify"
                }
              ],
              "provider_errors": {
                "deezer": "timeout"
              }
            }
        """.trimIndent()

        val client = fakeClient(json, capturedRequest = capturedRequest)
        val res = client.searchMornye(
            config = testCfg,
            query = "nightcall",
            sources = listOf("spotify", "apple_music"),
            limit = 15,
        ).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("GET", req.method)
        assertEquals("/api/mornye/search", req.url.encodedPath)
        assertEquals("nightcall", req.url.queryParameter("q"))
        assertEquals("spotify,apple_music", req.url.queryParameter("sources"))
        assertEquals("15", req.url.queryParameter("limit"))
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        assertEquals("nightcall", res.query)
        assertEquals(listOf("spotify", "apple_music"), res.sources)
        assertEquals(1, res.tracks.size)
        assertEquals(258L, res.tracks[0].durationSecs)
        assertTrue(res.tracks[0].inLibrary)
        assertEquals("FRZ011000010", res.tracks[0].isrc)
        assertEquals(1, res.albums.size)
        assertEquals("apple_music", res.albums[0].source)
        assertFalse(res.albums[0].inLibrary)
        assertEquals(1, res.playlists.size)
        assertEquals(42, res.playlists[0].trackCount)
        assertEquals("Editorial", res.playlists[0].owner)
        assertEquals(mapOf("deezer" to "timeout"), res.providerErrors)
    }

    @Test
    fun resolveMornyeUrlPostsUrlAndParsesResolvedTracks() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val json = """
            {
              "title": "Drive Soundtrack",
              "kind": "playlist",
              "source": "spotify",
              "cover_url": "https://cdn.example.com/drive.jpg",
              "track_count": 2,
              "tracks": [
                {
                  "index": 0,
                  "title": "Nightcall",
                  "artist": "Kavinsky",
                  "album": "OutRun",
                  "duration_s": 258,
                  "track_number": 1,
                  "disc_number": 1,
                  "external_url": "https://open.spotify.com/track/1",
                  "isrc": "FRZ011000010",
                  "in_library": true,
                  "matched_song_id": "song-99"
                },
                {
                  "index": 1,
                  "title": "A Real Hero",
                  "artist": "College",
                  "album": "Drive",
                  "duration_ms": 267000,
                  "in_library": false
                }
              ]
            }
        """.trimIndent()

        val client = fakeClient(json, capturedRequest = capturedRequest, capturedBody = capturedBody)
        val res = client.resolveMornyeUrl(
            testCfg,
            "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
        ).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("POST", req.method)
        assertEquals("/api/mornye/resolve", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))
        assertEquals(
            "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            JSONObject(capturedBody.get()).getString("url"),
        )

        assertEquals("Drive Soundtrack", res.title)
        assertEquals("playlist", res.kind)
        assertEquals("spotify", res.source)
        assertEquals(2, res.trackCount)
        assertEquals(2, res.tracks.size)
        assertTrue(res.tracks[0].inLibrary)
        assertEquals("song-99", res.tracks[0].matchedSongId)
        assertEquals(258L, res.tracks[0].durationSecs)
        assertFalse(res.tracks[1].inLibrary)
        assertNull(res.tracks[1].matchedSongId)
        assertEquals(267L, res.tracks[1].durationSecs)
    }

    @Test
    fun acquireMornyeBatchSerializesRequestAndParses202Accepted() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """{"job_id":"job-mornye-42","queued_count":1}"""

        val client = fakeClient(
            responseJson = responseJson,
            statusCode = 202,
            capturedRequest = capturedRequest,
            capturedBody = capturedBody,
        )

        val reqModel = MornyeAcquireBatchRequest(
            tracks = listOf(
                MornyeAcquireTrackInput(
                    title = "Nightcall",
                    artist = "Kavinsky",
                    album = "OutRun",
                    durationSecs = 258L,
                    externalUrl = "https://open.spotify.com/track/1",
                    isrc = "FRZ011000010",
                    inLibrary = true,
                ),
                MornyeAcquireTrackInput(
                    title = "A Real Hero",
                    artist = "College",
                    album = "Drive",
                    durationSecs = 267L,
                    externalUrl = null,
                    isrc = null,
                    inLibrary = false,
                ),
            ),
            backend = MornyeAcquireBackend.YOUTUBE_MUSIC,
            quality = MornyeAcquireQuality.BEST,
            createPlaylist = true,
            playlistName = "Drive Soundtrack",
            skipInLibrary = true,
        )

        val resp = client.acquireMornyeBatch(testCfg, reqModel).getOrThrow()

        val req = capturedRequest.get()
        assertEquals("POST", req.method)
        assertEquals("/api/mornye/acquire-batch", req.url.encodedPath)
        assertEquals("Bearer test-jwt-token", req.header("Authorization"))

        val bodyJson = JSONObject(capturedBody.get())
        assertEquals("youtube_music", bodyJson.getString("backend"))
        assertEquals("best", bodyJson.getString("quality"))
        assertTrue(bodyJson.getBoolean("create_playlist"))
        assertEquals("Drive Soundtrack", bodyJson.getString("playlist_name"))
        assertTrue(bodyJson.getBoolean("skip_in_library"))

        val tracksArr = bodyJson.getJSONArray("tracks")
        assertEquals(2, tracksArr.length())
        assertEquals("Nightcall", tracksArr.getJSONObject(0).getString("title"))
        assertEquals(258L, tracksArr.getJSONObject(0).getLong("duration_s"))
        assertTrue(tracksArr.getJSONObject(0).getBoolean("in_library"))
        assertFalse(tracksArr.getJSONObject(1).has("external_url"))
        assertFalse(tracksArr.getJSONObject(1).getBoolean("in_library"))

        assertEquals("job-mornye-42", resp.jobId)
        assertEquals(1, resp.queuedCount)
    }
}
