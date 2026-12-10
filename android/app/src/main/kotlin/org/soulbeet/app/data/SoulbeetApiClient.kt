package org.soulbeet.app.data

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject
import org.soulbeet.app.BuildConfig
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.PersistedTrackMetadata
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.MessageDigest
import java.util.Calendar
import java.util.Locale
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume

data class LoginResult(
    val authKind: StoredAuthKind,
    val token: String,
    val username: String,
    val passwordChangeRequired: Boolean = false,
)

data class OidcExchangeResult(
    val token: String,
    val username: String,
)

data class ParsedTokenInput(
    val authKind: StoredAuthKind,
    val token: String,
)

data class AppUpdateInfo(
    val version: String,
    val versionCode: Int,
    val url: String,
    val sha256: String,
)

enum class CultureSteeringOption(val wireValue: String, val shortLabel: String) {
    MORE_LOCAL("more_local", "More Local"),
    BALANCED("balanced", "Balanced"),
    MORE_INTERNATIONAL("more_international", "More Intl"),
    ;

    companion object {
        fun fromWire(raw: String?): CultureSteeringOption = when (raw?.trim()?.lowercase()) {
            "more_local", "local" -> MORE_LOCAL
            "more_international", "international", "intl" -> MORE_INTERNATIONAL
            else -> BALANCED
        }
    }
}

data class ContextualMixUi(
    val slug: String,
    val kind: String,
    val i18nKey: String,
    val title: String,
    val subtitle: String,
    val countryCode: String?,
    val localPct: Int?,
    val ownedPct: Int,
    val offlinePriority: Boolean,
    val excludeFromCoreTaste: Boolean,
    val steering: CultureSteeringOption,
    val activeFrom: String?,
    val activeUntil: String?,
    val expiresAt: String?,
    val navidromePlaylistId: String?,
    val trackCount: Int,
    val targetTracks: Int,
)

data class ContextualMixTrackUi(
    val songId: String,
    val discoveryTrackId: String?,
    val artist: String,
    val title: String,
    val album: String?,
    val durationSecs: Long?,
    val owned: Boolean,
    val rating: Int = 0,
    val starred: Boolean = false,
)

data class UserCultureProfileUi(
    val homeCountry: String?,
    val preferredLanguages: List<String>,
    val localCultureRatio: Float,
    val inferredAreaWeights: List<Pair<String, Float>>,
    val inferredLocalTags: List<String>,
    val weatherCity: String? = null,
)

data class PlaylistMutationResultUi(
    val id: String,
    val name: String,
    val comment: String,
    val public: Boolean,
    val songCount: Int,
    val duration: Int,
)

data class ListenerProtectionUi(
    val kind: String,
    val summary: String,
) {
    val isHouseholdListenerProtection: Boolean
        get() = kind == "other_listener_mark" || kind == "other_listener_playlist"
}

data class DeleteGuardPreviewUi(
    val songId: String,
    val trackTitle: String,
    val trackArtist: String,
    val isPendingDiscovery: Boolean,
    val discoveryTrackId: String?,
    val canDelete: Boolean,
    val soleOwner: Boolean,
    val otherListeners: List<ListenerProtectionUi>,
    val ownPlaylists: List<String>,
    val blockReason: String?,
    val offlineFallback: Boolean = false,
) {
    val hasHouseholdListenerProtection: Boolean
        get() = otherListeners.any { it.isHouseholdListenerProtection }

    fun toPendingDropMode(): PendingDropMode = when {
        isPendingDiscovery -> PendingDropMode.DropDiscovery
        canDelete && soleOwner && !offlineFallback -> PendingDropMode.DeleteFromLibrary
        else -> PendingDropMode.UnstarAndHide
    }
}

data class AlbumDeleteGuardPreviewUi(
    val albumId: String,
    val albumName: String,
    val artist: String,
    val totalTracks: Int,
    val deletableTracks: Int,
    val pendingDiscoveryTracks: Int,
    val protectedTracks: Int,
    val hardBlockedTracks: Int,
    val deletableBytes: Long,
    val otherListeners: List<ListenerProtectionUi>,
    val ownPlaylists: List<String>,
    val blockReasons: List<String>,
) {
    val removableTracks: Int get() = deletableTracks + pendingDiscoveryTracks
    val isDeleteAll: Boolean get() = removableTracks > 0 && protectedTracks == 0 && hardBlockedTracks == 0
    val isPartialDelete: Boolean get() = removableTracks > 0 && (protectedTracks > 0 || hardBlockedTracks > 0)
    val isProtectAll: Boolean get() = removableTracks == 0 && protectedTracks > 0
    val isHardBlocked: Boolean get() = removableTracks == 0 && protectedTracks == 0
}

data class AlbumCurationResultUi(
    val albumId: String,
    val albumName: String,
    val deletedTracks: Int,
    val droppedDiscoveryTracks: Int,
    val protectedTracks: Int,
    val blockedTracks: Int,
    val deletedSongIds: List<String>,
    val protectedSongIds: List<String>,
    val blockedSongIds: List<String>,
    val message: String,
)

data class AcquireCandidateGroup(
    val source: String,
    val groupId: String,
    val title: String,
    val artist: String?,
    val itemCount: Int,
    val totalSizeBytes: Long,
    val quality: String,
    val score: Double,
    val itemsJson: String,
)

sealed interface AcquireAndPlayOutcome {
    data class AlreadyOwned(val songId: String, val codec: String?) : AcquireAndPlayOutcome
    data class Queued(val requestId: String, val stage: String) : AcquireAndPlayOutcome
    data class Failed(val message: String) : AcquireAndPlayOutcome
}

sealed interface AcquireWsEvent {
    data class Progress(
        val stageLabel: String,
        val isDownloading: Boolean = false,
        val source: String? = null,
    ) : AcquireWsEvent

    data class Ready(val songId: String?, val codec: String?) : AcquireWsEvent

    data class NeedsManualChoice(
        val searchId: String,
        val bestScore: Double = 0.0,
        val threshold: Double = 0.0,
        val candidates: List<AcquireCandidateGroup> = emptyList(),
    ) : AcquireWsEvent

    data class Failed(val message: String) : AcquireWsEvent
}

data class SeedRadioTrackUi(
    val songId: String,
    val title: String,
    val artist: String,
    val album: String?,
    val durationSecs: Long?,
    val rating: Int,
    val starred: Boolean,
    val reasonLabel: String?,
)

data class SeedRadioCandidateUi(
    val artist: String,
    val track: String,
    val album: String?,
    val mbid: String?,
    val artistMbid: String?,
    val reasonLabel: String?,
)

data class SeedRadioResponseUi(
    val radioId: String,
    val seedLabel: String,
    val ownedTracks: List<SeedRadioTrackUi>,
    val prefetchCandidates: List<SeedRadioCandidateUi>,
)

data class ContinueQueueResponseUi(
    val ok: Boolean,
    val tracks: List<PlaybackQueueTrackDto>,
    val seedSummary: String,
)

data class MornyeProviderInfo(
    val id: String,
    val name: String,
    val enabled: Boolean = true,
)

data class MornyeSourcesResponse(
    val available: Boolean = false,
    val searchProviders: List<MornyeProviderInfo> = emptyList(),
    val downloadSources: List<String> = emptyList(),
)

data class MornyeSearchTrack(
    val id: String,
    val title: String,
    val artist: String,
    val album: String? = null,
    val durationMs: Long? = null,
    val durationSecs: Long? = null,
    val coverUrl: String? = null,
    val externalUrl: String? = null,
    val isrc: String? = null,
    val source: String,
    val inLibrary: Boolean = false,
)

data class MornyeSearchAlbum(
    val id: String,
    val title: String,
    val artist: String,
    val releaseDate: String? = null,
    val coverUrl: String? = null,
    val externalUrl: String? = null,
    val source: String,
    val inLibrary: Boolean = false,
)

data class MornyeSearchPlaylist(
    val id: String,
    val title: String,
    val owner: String? = null,
    val trackCount: Int? = null,
    val coverUrl: String? = null,
    val externalUrl: String? = null,
    val source: String,
)

data class MornyeSearchResponse(
    val query: String,
    val sources: List<String> = emptyList(),
    val tracks: List<MornyeSearchTrack> = emptyList(),
    val albums: List<MornyeSearchAlbum> = emptyList(),
    val playlists: List<MornyeSearchPlaylist> = emptyList(),
    val providerErrors: Map<String, String> = emptyMap(),
)

data class MornyeResolvedTrack(
    val index: Int,
    val title: String,
    val artist: String,
    val album: String? = null,
    val durationMs: Long? = null,
    val durationSecs: Long? = null,
    val trackNumber: Int? = null,
    val discNumber: Int? = null,
    val coverUrl: String? = null,
    val externalUrl: String? = null,
    val isrc: String? = null,
    val inLibrary: Boolean = false,
    val matchedSongId: String? = null,
)

data class MornyeResolveResponse(
    val title: String,
    val kind: String,
    val source: String,
    val coverUrl: String? = null,
    val trackCount: Int = 0,
    val tracks: List<MornyeResolvedTrack> = emptyList(),
)

enum class MornyeAcquireBackend(val wireValue: String, val label: String, val subtitle: String) {
    AUTO("auto", "Mornye Lossless Auto", "Lossless + Soulseek fallback"),
    MORNYE("mornye", "Mornye Direct", "Lossless providers only"),
    YOUTUBE_MUSIC("youtube_music", "YouTube Music", "Opus / M4A fast stream"),
    SLSKD("slskd", "Soulseek", "P2P network direct"),
}

enum class MornyeAcquireQuality(val wireValue: String, val label: String, val subtitle: String) {
    LOSSLESS("lossless", "FLAC Lossless", "16-bit / 24-bit FLAC"),
    BEST("best", "Best Audio (Opus/M4A)", "Highest lossy / stream"),
}

data class MornyeAcquireTrackInput(
    val title: String,
    val artist: String,
    val album: String? = null,
    val durationSecs: Long? = null,
    val externalUrl: String? = null,
    val isrc: String? = null,
    val inLibrary: Boolean = false,
)

data class MornyeAcquireBatchRequest(
    val tracks: List<MornyeAcquireTrackInput>,
    val backend: MornyeAcquireBackend = MornyeAcquireBackend.AUTO,
    val quality: MornyeAcquireQuality = MornyeAcquireQuality.LOSSLESS,
    val createPlaylist: Boolean = false,
    val playlistName: String? = null,
    val skipInLibrary: Boolean = true,
)

data class MornyeAcquireBatchResponse(
    val jobId: String,
    val queuedCount: Int,
)

enum class PlaybackFeedbackSignal(val wireValue: String) {
    DROP("drop"),
    QUICK_SKIP("quick_skip"),
    LOW_RATING("low_rating"),
}

data class PlaybackQueueTrackDto(
    val id: String,
    val title: String,
    val artist: String,
    val album: String = "",
    val albumId: String? = null,
    val coverArt: String? = null,
    val duration: Long = 0L,
    val genre: String? = null,
    val rating: Int? = null,
    val starred: Boolean = false,
) {
    fun toFfiTrack(): FfiTrack = FfiTrack(
        id = id,
        title = title.ifBlank { id },
        artistId = null,
        artistName = artist,
        albumId = albumId,
        albumName = album,
        trackNumber = null,
        discNumber = null,
        durationSecs = duration.coerceAtLeast(0L),
        year = null,
        genre = genre,
        bitRate = null,
        suffix = null,
        contentType = null,
        sizeBytes = null,
        coverArtId = coverArt ?: id.takeIf { it.isNotBlank() },
        path = null,
        starred = starred,
        userRating = (rating ?: 0).toLong(),
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        updatedAt = 0L,
    )

    fun toPersistedTrackMetadata(): PersistedTrackMetadata = PersistedTrackMetadata(
        id = id,
        title = title.ifBlank { id },
        artist = artist,
        album = album,
        albumId = albumId,
        coverArtId = coverArt ?: id.takeIf { it.isNotBlank() },
        durationSecs = duration.coerceAtLeast(0L),
        genre = genre,
        userRating = rating ?: 0,
        starred = starred,
        isDiscovery = false,
    )

    companion object {
        fun fromPersistedMetadata(meta: PersistedTrackMetadata): PlaybackQueueTrackDto =
            PlaybackQueueTrackDto(
                id = meta.id,
                title = meta.title,
                artist = meta.artist,
                album = meta.album,
                albumId = meta.albumId,
                coverArt = meta.coverArtId ?: meta.id.takeIf { it.isNotBlank() },
                duration = meta.durationSecs.coerceAtLeast(0L),
                genre = meta.genre,
                rating = meta.userRating.takeIf { it > 0 },
                starred = meta.starred,
            )

        fun fromFfiTrack(track: FfiTrack): PlaybackQueueTrackDto =
            PlaybackQueueTrackDto(
                id = track.id,
                title = track.title,
                artist = track.artistName,
                album = track.albumName,
                albumId = track.albumId,
                coverArt = track.coverArtId ?: track.id.takeIf { it.isNotBlank() },
                duration = track.durationSecs.coerceAtLeast(0L),
                genre = track.genre,
                rating = track.userRating.toInt().takeIf { it > 0 },
                starred = track.starred,
            )
    }
}

data class ServerPlaybackSessionUi(
    val queue: List<PlaybackQueueTrackDto>,
    val currentIndex: Int,
    val positionMs: Long,
    val isPlaying: Boolean,
    val sourceLabel: String?,
    val deviceName: String?,
    val updatedAt: Long,
)

data class PlaybackFeedbackResponseUi(
    val ok: Boolean,
    val removeSongIds: List<String>,
    val replacementTracks: List<PlaybackQueueTrackDto>,
)

/**
 * Lightweight OkHttp client for Soulbeet REST & WebSocket endpoints complementing `lib/client-core`:
 * auth login/logout, structured lyrics, Multi-Listener Delete Guard preview, 1-tap Acquire & Play
 * (with live `/api/downloads/updates` WebSocket stage tracking), contextual mix playlist resolution,
 * seasonal culture steering, and Taste DNA culture profile.
 */
class SoulbeetApiClient(
    private val httpClient: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(12, TimeUnit.SECONDS)
        .readTimeout(25, TimeUnit.SECONDS)
        .pingInterval(20, TimeUnit.SECONDS)
        .build(),
) {
    private val jsonMediaType = "application/json; charset=utf-8".toMediaType()

    suspend fun login(
        baseUrl: String,
        username: String,
        password: String,
    ): Result<LoginResult> = withContext(Dispatchers.IO) {
        runCatching {
            val normalizedBase = normalizeBaseUrl(baseUrl)
            val bodyJson = JSONObject()
                .put("username", username.trim())
                .put("password", password)
                .toString()

            val request = Request.Builder()
                .url("$normalizedBase/api/auth/login")
                .post(bodyJson.toRequestBody(jsonMediaType))
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException("Sign-in failed: $detail")
                }

                val parsedObj = runCatching { JSONObject(rawBody) }.getOrNull()
                val passwordChangeRequired = parsedObj?.optBoolean("password_change_required", false) ?: false
                if (passwordChangeRequired) {
                    throw IOException(
                        "Password change required: sign in on the Soulbeet web app or update your password from Settings.",
                    )
                }

                val setCookies = response.headers("Set-Cookie")
                val authCookie = extractAuthTokenFromCookies(setCookies)
                    ?: throw IOException("Server succeeded but did not issue an auth_token session cookie.")

                val parsedUser = parsedObj?.optNonNullString("username") ?: username.trim()

                LoginResult(
                    authKind = StoredAuthKind.COOKIE,
                    token = authCookie,
                    username = parsedUser,
                    passwordChangeRequired = false,
                )
            }
        }
    }

    suspend fun fetchSsoProvider(baseUrl: String): String? = withContext(Dispatchers.IO) {
        runCatching {
            val normalizedBase = normalizeBaseUrl(baseUrl)
            val request = Request.Builder()
                .url("$normalizedBase/api/auth/options")
                .get()
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) return@runCatching null
                JSONObject(rawBody).optNonNullString("sso_provider")
            }
        }.getOrNull()
    }

    suspend fun fetchAndroidUpdate(
        baseUrl: String,
        currentVersionCode: Int,
        configuredManifestUrl: String = BuildConfig.OTA_MANIFEST_URL,
    ): AppUpdateInfo? = withContext(Dispatchers.IO) {
        runCatching {
            val manifestUrl = configuredManifestUrl.trim().takeIf { it.isNotEmpty() }
                ?: "${normalizeBaseUrl(baseUrl)}/downloads/version.json"
            val request = Request.Builder()
                .url(manifestUrl)
                .get()
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) return@runCatching null
                val androidObj = JSONObject(rawBody).optJSONObject("android") ?: return@runCatching null
                val versionCode = androidObj.optInt("version_code", -1)
                if (versionCode <= currentVersionCode) return@runCatching null
                val version = androidObj.optNonNullString("version") ?: return@runCatching null
                val url = androidObj.optNonNullString("url") ?: return@runCatching null
                val sha256 = androidObj.optNonNullString("sha256")?.lowercase(Locale.ROOT) ?: return@runCatching null
                if (!url.startsWith("https://")) return@runCatching null
                if (sha256.length != 64 || !sha256.all { it in '0'..'9' || it in 'a'..'f' }) {
                    return@runCatching null
                }
                AppUpdateInfo(
                    version = version,
                    versionCode = versionCode,
                    url = url,
                    sha256 = sha256,
                )
            }
        }.getOrNull()
    }

    suspend fun downloadAndVerifyApk(
        url: String,
        expectedSha256: String,
        destFile: File,
        onProgress: (downloadedBytes: Long, totalBytes: Long) -> Unit = { _, _ -> },
    ): Unit = withContext(Dispatchers.IO) {
        if (!url.startsWith("https://")) {
            throw IOException("Refusing insecure update URL")
        }
        val normalizedExpected = expectedSha256.trim().lowercase(Locale.ROOT)
        if (normalizedExpected.length != 64 || !normalizedExpected.all { it in '0'..'9' || it in 'a'..'f' }) {
            throw IOException("Invalid expected SHA-256 digest")
        }

        destFile.parentFile?.mkdirs()
        destFile.delete()

        val request = Request.Builder()
            .url(url)
            .get()
            .build()

        try {
            httpClient.newCall(request).execute().use { response ->
                if (!response.isSuccessful) {
                    throw IOException("Update download failed (HTTP ${response.code})")
                }
                val body = response.body ?: throw IOException("Empty update response body")
                val totalBytes = body.contentLength()
                val digest = MessageDigest.getInstance("SHA-256")
                val buffer = ByteArray(8192)
                var downloadedBytes = 0L
                var lastProgressEmitMs = 0L
                onProgress(0L, totalBytes)
                body.byteStream().use { input ->
                    FileOutputStream(destFile).use { output ->
                        while (true) {
                            coroutineContext.ensureActive()
                            val read = input.read(buffer)
                            if (read == -1) break
                            digest.update(buffer, 0, read)
                            output.write(buffer, 0, read)
                            downloadedBytes += read
                            val now = System.currentTimeMillis()
                            if (now - lastProgressEmitMs >= 150L) {
                                lastProgressEmitMs = now
                                onProgress(downloadedBytes, totalBytes)
                            }
                        }
                        output.flush()
                    }
                }
                onProgress(downloadedBytes, totalBytes)
                val actualSha256 = digest.digest().joinToString("") { "%02x".format(Locale.ROOT, it) }
                if (!MessageDigest.isEqual(
                        actualSha256.toByteArray(Charsets.US_ASCII),
                        normalizedExpected.toByteArray(Charsets.US_ASCII),
                    )
                ) {
                    destFile.delete()
                    throw IOException("Update SHA-256 verification failed")
                }
            }
        } catch (t: Throwable) {
            destFile.delete()
            throw t
        }
    }

    suspend fun exchangeOidcCode(
        baseUrl: String,
        code: String,
        codeVerifier: String,
        redirectUri: String,
    ): OidcExchangeResult = withContext(Dispatchers.IO) {
        val normalizedBase = normalizeBaseUrl(baseUrl)
        val bodyJson = JSONObject()
            .put("code", code)
            .put("code_verifier", codeVerifier)
            .put("redirect_uri", redirectUri)
            .toString()

        val request = Request.Builder()
            .url("$normalizedBase/api/auth/oidc/exchange")
            .post(bodyJson.toRequestBody(jsonMediaType))
            .header("Accept", "application/json")
            .build()

        httpClient.newCall(request).execute().use { response ->
            val rawBody = response.body?.string().orEmpty()
            if (!response.isSuccessful) {
                val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                throw IOException("OIDC sign-in failed: $detail")
            }

            val parsedObj = JSONObject(rawBody)
            val token = parsedObj.optNonNullString("token")
                ?: throw IOException("Server succeeded but did not return an OIDC session token.")
            val username = parsedObj.optNonNullString("username").orEmpty()

            OidcExchangeResult(
                token = token,
                username = username,
            )
        }
    }

    suspend fun logout(config: PersistedAppConfig): Unit = withContext(Dispatchers.IO) {
        if (!config.isConfigured) return@withContext
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/auth/logout")
                .post("{}".toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()
            httpClient.newCall(request).execute().close()
        }
    }

    suspend fun fetchLyrics(
        config: PersistedAppConfig,
        songId: String,
        artist: String?,
        title: String?,
    ): Result<TrackLyricsData?> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val urlBuilder = "$base/api/client/lyrics".toHttpUrlOrNull()?.newBuilder()
                ?: throw IOException("Invalid Soulbeet server URL")
            urlBuilder.addQueryParameter("song_id", songId)
            if (!artist.isNullOrBlank()) urlBuilder.addQueryParameter("artist", artist)
            if (!title.isNullOrBlank()) urlBuilder.addQueryParameter("title", title)

            val request = Request.Builder()
                .url(urlBuilder.build())
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Lyrics HTTP ${response.code}")
                }
                parseLyricsResponse(raw)
            }
        }
    }

    suspend fun fetchGuardPreview(
        config: PersistedAppConfig,
        songId: String,
        trackTitle: String,
        trackArtist: String,
    ): Result<DeleteGuardPreviewUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/curation/guard-preview".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(songId)
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Guard preview HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val listeners = mutableListOf<ListenerProtectionUi>()
                val listenersArr = obj.optJSONArray("other_listeners") ?: JSONArray()
                for (i in 0 until listenersArr.length()) {
                    val item = listenersArr.optJSONObject(i) ?: continue
                    listeners.add(
                        ListenerProtectionUi(
                            kind = item.optNonNullString("kind") ?: "other",
                            summary = item.optNonNullString("summary") ?: "Shared listener",
                        ),
                    )
                }
                val ownPlaylists = mutableListOf<String>()
                val plArr = obj.optJSONArray("own_playlists") ?: JSONArray()
                for (i in 0 until plArr.length()) {
                    if (!plArr.isNull(i)) {
                        plArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { ownPlaylists.add(it) }
                    }
                }
                DeleteGuardPreviewUi(
                    songId = obj.optNonNullString("song_id") ?: songId,
                    trackTitle = trackTitle,
                    trackArtist = trackArtist,
                    isPendingDiscovery = obj.optBoolean("is_pending_discovery", false),
                    discoveryTrackId = obj.optNonNullString("discovery_track_id"),
                    canDelete = obj.optBoolean("can_delete", false),
                    soleOwner = obj.optBoolean("sole_owner", false),
                    otherListeners = listeners,
                    ownPlaylists = ownPlaylists,
                    blockReason = obj.optNonNullString("block_reason"),
                )
            }
        }
    }

    suspend fun fetchAlbumGuardPreview(
        config: PersistedAppConfig,
        albumId: String,
        fallbackName: String,
        fallbackArtist: String,
    ): Result<AlbumDeleteGuardPreviewUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/curation/album-guard-preview".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(albumId)
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Album guard preview HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val listeners = mutableListOf<ListenerProtectionUi>()
                val listenersArr = obj.optJSONArray("other_listeners") ?: JSONArray()
                for (i in 0 until listenersArr.length()) {
                    val item = listenersArr.optJSONObject(i) ?: continue
                    listeners.add(
                        ListenerProtectionUi(
                            kind = item.optNonNullString("kind") ?: "other",
                            summary = item.optNonNullString("summary") ?: "Shared listener",
                        ),
                    )
                }
                val ownPlaylists = mutableListOf<String>()
                val plArr = obj.optJSONArray("own_playlists") ?: JSONArray()
                for (i in 0 until plArr.length()) {
                    if (!plArr.isNull(i)) {
                        plArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { ownPlaylists.add(it) }
                    }
                }
                val blockReasons = mutableListOf<String>()
                val blkArr = obj.optJSONArray("block_reasons") ?: JSONArray()
                for (i in 0 until blkArr.length()) {
                    if (!blkArr.isNull(i)) {
                        blkArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { blockReasons.add(it) }
                    }
                }
                AlbumDeleteGuardPreviewUi(
                    albumId = obj.optNonNullString("album_id") ?: albumId,
                    albumName = obj.optNonNullString("album_name") ?: fallbackName,
                    artist = obj.optNonNullString("artist") ?: fallbackArtist,
                    totalTracks = obj.optInt("total_tracks", 0),
                    deletableTracks = obj.optInt("deletable_tracks", 0),
                    pendingDiscoveryTracks = obj.optInt("pending_discovery_tracks", 0),
                    protectedTracks = obj.optInt("protected_tracks", 0),
                    hardBlockedTracks = obj.optInt("hard_blocked_tracks", 0),
                    deletableBytes = obj.optLong("deletable_bytes", 0L),
                    otherListeners = listeners,
                    ownPlaylists = ownPlaylists,
                    blockReasons = blockReasons,
                )
            }
        }
    }

    suspend fun dropAlbum(
        config: PersistedAppConfig,
        albumId: String,
        idempotencyKey: String,
        protectOnly: Boolean = false,
    ): Result<AlbumCurationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            // Dioxus 0.7 `#[post("/api/curation/drop-album")]` server function wraps its single
            // `req: DropAlbumRequest` parameter under the `"req"` JSON key.
            val reqBody = JSONObject().apply {
                put("album_id", albumId)
                put("confirm_delete", true)
                put("protect_only", protectOnly)
            }
            val payload = JSONObject().apply {
                put("req", reqBody)
            }
            val request = Request.Builder()
                .url("$base/api/curation/drop-album")
                .post(payload.toString().toRequestBody(jsonMediaType))
                .header("X-Idempotency-Key", idempotencyKey)
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Album delete HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                fun parseIdArray(key: String): List<String> {
                    val arr = obj.optJSONArray(key) ?: return emptyList()
                    val out = mutableListOf<String>()
                    for (i in 0 until arr.length()) {
                        if (!arr.isNull(i)) {
                            arr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { out.add(it) }
                        }
                    }
                    return out
                }
                AlbumCurationResultUi(
                    albumId = obj.optNonNullString("album_id") ?: albumId,
                    albumName = obj.optNonNullString("album_name") ?: "",
                    deletedTracks = obj.optInt("deleted_tracks", 0),
                    droppedDiscoveryTracks = obj.optInt("dropped_discovery_tracks", 0),
                    protectedTracks = obj.optInt("protected_tracks", 0),
                    blockedTracks = obj.optInt("blocked_tracks", 0),
                    deletedSongIds = parseIdArray("deleted_song_ids"),
                    protectedSongIds = parseIdArray("protected_song_ids"),
                    blockedSongIds = parseIdArray("blocked_song_ids"),
                    message = obj.optNonNullString("message") ?: "Album updated",
                )
            }
        }
    }

    suspend fun acquireAndPlay(
        config: PersistedAppConfig,
        artist: String,
        title: String,
        album: String?,
        recordingMbid: String?,
        durationSecs: Long?,
    ): AcquireAndPlayOutcome = withContext(Dispatchers.IO) {
        try {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("artist", artist)
                .put("title", title)
                .put("prefer_fast", true)
            if (!album.isNullOrBlank()) inner.put("album", album)
            if (!recordingMbid.isNullOrBlank()) inner.put("recording_mbid", recordingMbid)
            if (durationSecs != null && durationSecs > 0L) inner.put("duration_s", durationSecs)

            val payload = JSONObject().put("req", inner).toString()
            val request = Request.Builder()
                .url("$base/api/acquire-and-play")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    return@use AcquireAndPlayOutcome.Failed(
                        extractErrorMessage(raw) ?: "Acquire failed (HTTP ${response.code})",
                    )
                }
                val obj = JSONObject(raw)
                val requestId = obj.optNonNullString("request_id").orEmpty()
                val statusObj = obj.optJSONObject("status")
                val kind = statusObj?.optNonNullString("kind").orEmpty()
                if (kind == "already_owned") {
                    val songId = statusObj?.optNonNullString("navidrome_song_id").orEmpty()
                    val codec = statusObj?.optNonNullString("codec")
                    if (songId.isNotBlank()) {
                        return@use AcquireAndPlayOutcome.AlreadyOwned(songId = songId, codec = codec)
                    }
                }
                AcquireAndPlayOutcome.Queued(
                    requestId = requestId,
                    stage = kind.ifBlank { "acquiring" },
                )
            }
        } catch (e: Exception) {
            AcquireAndPlayOutcome.Failed(e.localizedMessage ?: "Acquisition request failed")
        }
    }

    /**
     * Subscribes to `/api/downloads/updates` over WebSocket and streams live
     * `DownloadEvent::AcquireAndPlay` stages for [requestId] until a terminal event
     * (`Ready`, `NeedsManualChoice`, or `Failed`) arrives or [timeoutMs] elapses.
     */
    suspend fun observeAcquireAndPlay(
        config: PersistedAppConfig,
        requestId: String,
        timeoutMs: Long = 90_000L,
        onStage: (String) -> Unit,
    ): AcquireWsEvent = withTimeoutOrNull(timeoutMs) {
        suspendCancellableCoroutine { cont ->
            val base = runCatching { normalizeBaseUrl(config.serverUrl) }.getOrNull()
            val wsUrl = base?.let {
                val httpUrl = "$it/api/downloads/updates".toHttpUrlOrNull()?.newBuilder()
                    ?.addQueryParameter("build_frame", "false")
                    ?.addQueryParameter("snapshot", "false")
                    ?.build()
                    ?.toString()
                httpUrl?.replaceFirst("https://", "wss://")
                    ?.replaceFirst("http://", "ws://")
            }

            if (wsUrl == null) {
                cont.resume(AcquireWsEvent.Failed("Invalid server URL"))
                return@suspendCancellableCoroutine
            }

            val req = Request.Builder()
                .url(wsUrl)
                .applyAuth(config)
                .build()

            val terminal = CompletableDeferred<AcquireWsEvent>()
            val socket = httpClient.newWebSocket(
                req,
                object : WebSocketListener() {
                    override fun onMessage(webSocket: WebSocket, text: String) {
                        val ev = parseAcquireAndPlayWsFrame(text, requestId) ?: return
                        when (ev) {
                            is AcquireWsEvent.Progress -> onStage(ev.stageLabel)
                            is AcquireWsEvent.Ready,
                            is AcquireWsEvent.NeedsManualChoice,
                            is AcquireWsEvent.Failed -> {
                                if (terminal.complete(ev)) {
                                    webSocket.close(1000, "done")
                                    if (cont.isActive) cont.resume(ev)
                                }
                            }
                        }
                    }

                    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                        val err = AcquireWsEvent.Failed(t.localizedMessage ?: "Download updates socket closed")
                        if (terminal.complete(err) && cont.isActive) {
                            cont.resume(err)
                        }
                    }

                    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                        if (!terminal.isCompleted && cont.isActive) {
                            val err = AcquireWsEvent.Failed("Acquisition stream closed before ready")
                            if (terminal.complete(err)) cont.resume(err)
                        }
                    }
                },
            )

            cont.invokeOnCancellation {
                socket.cancel()
            }
        }
    } ?: AcquireWsEvent.Failed("Acquisition timed out — check Activity on server")

    /**
     * Opens a shared `/api/downloads/updates` WebSocket and waits briefly for handshake completion
     * so subsequent `POST /api/acquire-and-play` calls do not miss early server-pushed stages.
     */
    suspend fun connectAcquireUpdatesSocket(
        config: PersistedAppConfig,
        onEvent: (requestId: String, event: AcquireWsEvent) -> Unit,
        onDisconnected: (reason: String?) -> Unit,
    ): WebSocket? = withContext(Dispatchers.IO) {
        val base = runCatching { normalizeBaseUrl(config.serverUrl) }.getOrNull() ?: return@withContext null
        val wsUrl = "$base/api/downloads/updates".toHttpUrlOrNull()?.newBuilder()
            ?.addQueryParameter("build_frame", "false")
            ?.addQueryParameter("snapshot", "false")
            ?.build()
            ?.toString()
            ?.replaceFirst("https://", "wss://")
            ?.replaceFirst("http://", "ws://")
            ?: return@withContext null

        val req = Request.Builder()
            .url(wsUrl)
            .applyAuth(config)
            .build()

        val opened = CompletableDeferred<Boolean>()
        val socket = httpClient.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    opened.complete(true)
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    val (reqId, ev) = parseAcquireAndPlayWsEventWithId(text) ?: return
                    onEvent(reqId, ev)
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    opened.complete(false)
                    onDisconnected(t.localizedMessage ?: "Download updates socket closed")
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    opened.complete(false)
                    onDisconnected(reason.takeIf { it.isNotBlank() })
                }
            },
        )
        val isOpen = withTimeoutOrNull(4_000L) { opened.await() } ?: false
        if (!isOpen) {
            socket.cancel()
            return@withContext null
        }
        socket
    }

    /**
     * Queues a user-selected candidate group for an `acquire_and_play` or Soulseek search that
     * paused in `NeedsManualChoice`.
     */
    suspend fun queueManualDownload(
        config: PersistedAppConfig,
        searchId: String,
        candidate: AcquireCandidateGroup,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val itemsArray = JSONArray(candidate.itemsJson)
            val inner = JSONObject()
                .put("items", itemsArray)
                .put("search_id", searchId)
            val payload = JSONObject().put("req", inner).toString()
            val request = Request.Builder()
                .url("$base/api/downloads/queue")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Queue failed (HTTP ${response.code})")
                }
            }
        }
    }

    suspend fun fetchContextualMixes(
        config: PersistedAppConfig,
        localHour: Int,
        localWeekday: Int = currentIsoWeekday(),
        lat: Double? = null,
        lon: Double? = null,
    ): Result<List<ContextualMixUi>> = withContext(Dispatchers.IO) {
        runCatching {
            val url = buildContextualMixesUrl(
                serverUrl = config.serverUrl,
                localHour = localHour,
                localWeekday = localWeekday,
                lat = lat,
                lon = lon,
            )

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Mixes HTTP ${response.code}")
                }
                val arr = JSONArray(raw)
                buildList {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { add(parseContextualMix(it)) }
                    }
                }
            }
        }
    }

    suspend fun fetchContextualMixPlaylist(
        config: PersistedAppConfig,
        slug: String,
    ): Result<List<ContextualMixTrackUi>> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/discovery/contextual-mixes/playlist".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addQueryParameter("slug", slug)
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Mix playlist HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
                buildList {
                    for (i in 0 until tracksArr.length()) {
                        val t = tracksArr.optJSONObject(i) ?: continue
                        val songId = t.optNonNullString("song_id") ?: continue
                        val dur = if (t.has("duration_s") && !t.isNull("duration_s")) {
                            t.optLong("duration_s")
                        } else {
                            null
                        }
                        val rating = if (t.has("rating") && !t.isNull("rating")) {
                            t.optInt("rating", 0).coerceIn(0, 5)
                        } else {
                            0
                        }
                        val starred = t.optBoolean("starred", false)
                        add(
                            ContextualMixTrackUi(
                                songId = songId,
                                discoveryTrackId = t.optNonNullString("discovery_track_id"),
                                artist = t.optNonNullString("artist").orEmpty(),
                                title = t.optNonNullString("title").orEmpty(),
                                album = t.optNonNullString("album"),
                                durationSecs = dur,
                                owned = t.optBoolean("owned", true),
                                rating = rating,
                                starred = starred,
                            ),
                        )
                    }
                }
            }
        }
    }

    suspend fun steerSeasonalPack(
        config: PersistedAppConfig,
        slug: String,
        steering: CultureSteeringOption,
    ): Result<ContextualMixUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("slug", slug)
                .put("steering", steering.wireValue)
            val payload = JSONObject().put("req", inner).toString()

            val request = Request.Builder()
                .url("$base/api/discovery/seasonal/steer")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Steer HTTP ${response.code}")
                }
                parseContextualMix(JSONObject(raw))
            }
        }
    }

    suspend fun fetchCultureProfile(config: PersistedAppConfig): Result<UserCultureProfileUi> =
        withContext(Dispatchers.IO) {
            runCatching {
                val base = normalizeBaseUrl(config.serverUrl)
                val request = Request.Builder()
                    .url("$base/api/discovery/culture-profile")
                    .get()
                    .applyAuth(config)
                    .build()

                httpClient.newCall(request).execute().use { response ->
                    val raw = response.body?.string().orEmpty()
                    if (!response.isSuccessful) {
                        throw IOException(extractErrorMessage(raw) ?: "Profile HTTP ${response.code}")
                    }
                    parseCultureProfile(JSONObject(raw))
                }
            }
        }

    suspend fun updateCultureProfile(
        config: PersistedAppConfig,
        homeCountry: String?,
        localCultureRatio: Float,
        weatherCity: String? = null,
    ): Result<UserCultureProfileUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("home_country", homeCountry.orEmpty().trim().uppercase())
                .put("local_culture_ratio", localCultureRatio.coerceIn(0f, 1f).toDouble())
            if (weatherCity != null) {
                inner.put("weather_city", weatherCity.trim())
            }
            val payload = JSONObject().put("req", inner).toString()

            val request = Request.Builder()
                .url("$base/api/discovery/culture-profile")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Update profile HTTP ${response.code}")
                }
                parseCultureProfile(JSONObject(raw))
            }
        }
    }

    suspend fun createPlaylist(
        config: PersistedAppConfig,
        name: String,
        comment: String? = null,
        public: Boolean? = null,
        songIds: List<String>? = null,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("name", name.trim())
                .put("comment", comment?.trim()?.takeIf { it.isNotEmpty() } ?: JSONObject.NULL)
                .put("public", public ?: JSONObject.NULL)
                .put("song_ids", if (songIds != null) JSONArray(songIds) else JSONObject.NULL)
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/create")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Create playlist HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    suspend fun updatePlaylist(
        config: PersistedAppConfig,
        playlistId: String,
        name: String? = null,
        comment: String? = null,
        public: Boolean? = null,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .put("name", name?.trim() ?: JSONObject.NULL)
                .put("comment", comment?.trim() ?: JSONObject.NULL)
                .put("public", public ?: JSONObject.NULL)
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/update")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Update playlist HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    suspend fun deletePlaylist(
        config: PersistedAppConfig,
        playlistId: String,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/delete")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Delete playlist HTTP ${response.code}")
                }
            }
        }
    }

    suspend fun addPlaylistTracks(
        config: PersistedAppConfig,
        playlistId: String,
        songIds: List<String>,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .put("song_ids", JSONArray(songIds))
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/add-tracks")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Add tracks HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    suspend fun removePlaylistTracks(
        config: PersistedAppConfig,
        playlistId: String,
        songIds: List<String>,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .put("song_ids", JSONArray(songIds))
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/remove-tracks")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Remove tracks HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    internal fun parsePlaylistMutationResult(obj: JSONObject): PlaylistMutationResultUi =
        PlaylistMutationResultUi(
            id = obj.optNonNullString("id").orEmpty(),
            name = obj.optNonNullString("name").orEmpty(),
            comment = obj.optNonNullString("comment").orEmpty(),
            public = obj.optBoolean("public", false),
            songCount = obj.optInt("song_count", 0).coerceAtLeast(0),
            duration = obj.optInt("duration", 0).coerceAtLeast(0),
        )

    /**
     * Starts an on-demand hybrid Seed Radio (`POST /api/radio/start`) returning owned library
     * matches for zero-wait playback plus unowned `prefetch_candidates` for background acquisition.
     */
    suspend fun startSeedRadio(
        config: PersistedAppConfig,
        seedSongId: String? = null,
        seedArtist: String? = null,
        seedTrack: String? = null,
        seedArtistMbid: String? = null,
        limit: Int = 25,
        seedType: String? = null,
        seedId: String? = null,
    ): Result<SeedRadioResponseUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject().apply {
                if (!seedType.isNullOrBlank()) put("seed_type", seedType.trim())
                if (!seedId.isNullOrBlank()) put("seed_id", seedId.trim())
                if (!seedSongId.isNullOrBlank()) put("seed_song_id", seedSongId.trim())
                if (!seedArtist.isNullOrBlank()) put("seed_artist", seedArtist.trim())
                if (!seedTrack.isNullOrBlank()) put("seed_track", seedTrack.trim())
                if (!seedArtistMbid.isNullOrBlank()) put("seed_artist_mbid", seedArtistMbid.trim())
                put("limit", limit.coerceIn(1, 50))
            }
            val payload = JSONObject().put("req", inner).toString()

            val request = Request.Builder()
                .url("$base/api/radio/start")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Seed radio HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val ownedArr = obj.optJSONArray("owned_tracks") ?: JSONArray()
                val ownedTracks = buildList(ownedArr.length()) {
                    for (i in 0 until ownedArr.length()) {
                        val item = ownedArr.optJSONObject(i) ?: continue
                        val songId = item.optNonNullString("song_id") ?: continue
                        val duration = if (item.has("duration") && !item.isNull("duration")) {
                            item.optLong("duration").takeIf { it > 0L }
                        } else {
                            null
                        }
                        val rating = if (item.has("rating") && !item.isNull("rating")) {
                            item.optInt("rating", 0).coerceIn(0, 5)
                        } else {
                            0
                        }
                        add(
                            SeedRadioTrackUi(
                                songId = songId,
                                title = item.optNonNullString("title").orEmpty(),
                                artist = item.optNonNullString("artist").orEmpty(),
                                album = item.optNonNullString("album"),
                                durationSecs = duration,
                                rating = rating,
                                starred = item.optBoolean("starred", false),
                                reasonLabel = parseCandidateReasonLabel(item.optJSONObject("reason")),
                            ),
                        )
                    }
                }
                val prefetchArr = obj.optJSONArray("prefetch_candidates") ?: JSONArray()
                val prefetchCandidates = buildList(prefetchArr.length()) {
                    for (i in 0 until prefetchArr.length()) {
                        val item = prefetchArr.optJSONObject(i) ?: continue
                        val artist = item.optNonNullString("artist") ?: continue
                        val track = item.optNonNullString("track") ?: continue
                        add(
                            SeedRadioCandidateUi(
                                artist = artist,
                                track = track,
                                album = item.optNonNullString("album"),
                                mbid = item.optNonNullString("mbid"),
                                artistMbid = item.optNonNullString("artist_mbid"),
                                reasonLabel = parseCandidateReasonLabel(item.optJSONObject("reason")),
                            ),
                        )
                    }
                }
                SeedRadioResponseUi(
                    radioId = obj.optNonNullString("radio_id").orEmpty(),
                    seedLabel = obj.optNonNullString("seed_label") ?: seedArtist.orEmpty(),
                    ownedTracks = ownedTracks,
                    prefetchCandidates = prefetchCandidates,
                )
            }
        }
    }

    /**
     * Starts an entity-seeded Radio (`POST /api/radio/start`) from an album, artist, playlist, or track.
     */
    suspend fun startEntityRadio(
        config: PersistedAppConfig,
        seedType: String,
        seedId: String,
        label: String? = null,
        limit: Int = 20,
    ): Result<SeedRadioResponseUi> = startSeedRadio(
        config = config,
        seedType = seedType,
        seedId = seedId,
        limit = limit,
    ).map { response ->
        if (response.seedLabel.isNotBlank() || label.isNullOrBlank()) {
            response
        } else {
            response.copy(seedLabel = label.trim())
        }
    }

    /**
     * Requests follow-up tracks for infinite queue auto-continuation (`POST /api/radio/continue`).
     */
    suspend fun continueQueue(
        config: PersistedAppConfig,
        recentSongIds: List<String>,
        excludeSongIds: List<String>,
        limit: Int = 12,
    ): Result<ContinueQueueResponseUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val body = JSONObject().apply {
                val recentArr = JSONArray()
                for (id in recentSongIds) {
                    val clean = id.trim()
                    if (clean.isNotEmpty()) recentArr.put(clean)
                }
                val excludeArr = JSONArray()
                for (id in excludeSongIds) {
                    val clean = id.trim()
                    if (clean.isNotEmpty()) excludeArr.put(clean)
                }
                put("recent_song_ids", recentArr)
                put("exclude_song_ids", excludeArr)
                put("limit", limit.coerceIn(1, 50))
            }.toString()

            val request = Request.Builder()
                .url("$base/api/radio/continue")
                .post(body.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Continue queue HTTP ${response.code}")
                }
                parseContinueQueueResponse(raw)
            }
        }
    }

    suspend fun listActiveJams(config: PersistedAppConfig): Result<List<JamSummaryUi>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val base = normalizeBaseUrl(config.serverUrl)
                val request = Request.Builder()
                    .url("$base/api/jam/active")
                    .get()
                    .applyAuth(config)
                    .build()

                httpClient.newCall(request).execute().use { response ->
                    val raw = response.body?.string().orEmpty()
                    if (!response.isSuccessful) {
                        throw IOException(extractErrorMessage(raw) ?: "List Jams HTTP ${response.code}")
                    }
                    val arr = JSONArray(raw)
                    buildList(arr.length()) {
                        for (i in 0 until arr.length()) {
                            arr.optJSONObject(i)?.let { add(JamJsonParser.parseSummary(it)) }
                        }
                    }
                }
            }
        }

    suspend fun createJam(
        config: PersistedAppConfig,
        isPublic: Boolean = true,
        guestsCanControl: Boolean = true,
    ): Result<JamRoomUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("is_public", isPublic)
                .put("guests_can_control", guestsCanControl)
                .toString()

            val request = Request.Builder()
                .url("$base/api/jam")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Create Jam HTTP ${response.code}")
                }
                JamJsonParser.parseRoomSnapshot(JSONObject(raw))
            }
        }
    }

    suspend fun joinJam(
        config: PersistedAppConfig,
        code: String,
    ): Result<JamRoomUi> = withContext(Dispatchers.IO) {
        runCatching {
            val cleanCode = code.trim()
            if (cleanCode.isEmpty()) throw IOException("Jam join code is required")
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/jam".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(cleanCode)
                ?.addPathSegment("join")
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .post("{}".toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Join Jam HTTP ${response.code}")
                }
                JamJsonParser.parseRoomSnapshot(JSONObject(raw))
            }
        }
    }

    suspend fun leaveJam(
        config: PersistedAppConfig,
        roomId: String,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val cleanRoom = roomId.trim()
            if (cleanRoom.isEmpty()) throw IOException("Jam room ID is required")
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/jam".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(cleanRoom)
                ?.addPathSegment("leave")
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .post("{}".toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Leave Jam HTTP ${response.code}")
                }
            }
        }
    }

    suspend fun endJam(
        config: PersistedAppConfig,
        roomId: String,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val cleanRoom = roomId.trim()
            if (cleanRoom.isEmpty()) throw IOException("Jam room ID is required")
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/jam".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(cleanRoom)
                ?.addPathSegment("end")
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .post("{}".toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "End Jam HTTP ${response.code}")
                }
            }
        }
    }

    fun openJamWebSocket(
        config: PersistedAppConfig,
        roomId: String,
        listener: JamWsListener,
    ): WebSocket = openJamWebSocket(
        baseUrl = config.serverUrl,
        authHeader = buildAuthHeader(config),
        roomId = roomId,
        listener = listener,
    )

    fun openJamWebSocket(
        baseUrl: String,
        authHeader: Pair<String, String>?,
        roomId: String,
        listener: JamWsListener,
    ): WebSocket {
        val normalizedBase = normalizeBaseUrl(baseUrl)
        val httpUrl = "$normalizedBase/api/ws/jam".toHttpUrlOrNull()
            ?.newBuilder()
            ?.addPathSegment(roomId.trim())
            ?.build()
            ?.toString()
            ?: throw IOException("Invalid Soulbeet server URL")
        val wsUrl = httpUrl
            .replaceFirst("https://", "wss://")
            .replaceFirst("http://", "ws://")

        val reqBuilder = Request.Builder()
            .url(wsUrl)
            .header("Accept", "application/json")
        if (authHeader != null && authHeader.first.isNotBlank() && authHeader.second.isNotBlank()) {
            reqBuilder.header(authHeader.first, authHeader.second)
        }

        return httpClient.newWebSocket(
            reqBuilder.build(),
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    listener.onOpen()
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    val ev = JamServerEvent.parse(text) ?: return
                    listener.onEvent(ev)
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    listener.onFailure(t, response?.code)
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    listener.onClosed(code, reason)
                }
            },
        )
    }

    fun sendJamMessage(webSocket: WebSocket, message: JamClientMessage): Boolean =
        webSocket.send(message.toJson())

    fun looksLikeMusicUrl(query: String): Boolean = Companion.looksLikeMusicUrl(query)

    suspend fun fetchMornyeSources(config: PersistedAppConfig): Result<MornyeSourcesResponse> =
        withContext(Dispatchers.IO) {
            runCatching {
                val base = normalizeBaseUrl(config.serverUrl)
                val request = Request.Builder()
                    .url("$base/api/mornye/sources")
                    .get()
                    .applyAuth(config)
                    .build()

                httpClient.newCall(request).execute().use { response ->
                    val raw = response.body?.string().orEmpty()
                    if (!response.isSuccessful) {
                        throw IOException(extractErrorMessage(raw) ?: "Mornye sources HTTP ${response.code}")
                    }
                    parseMornyeSourcesResponse(raw)
                }
            }
        }

    suspend fun searchMornye(
        config: PersistedAppConfig,
        query: String,
        sources: List<String>,
        limit: Int = 15,
    ): Result<MornyeSearchResponse> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val urlBuilder = "$base/api/mornye/search".toHttpUrlOrNull()?.newBuilder()
                ?: throw IOException("Invalid server URL")
            urlBuilder.addQueryParameter("q", query.trim())
            val joinedSources = sources.map { it.trim() }.filter { it.isNotEmpty() }.joinToString(",")
            if (joinedSources.isNotEmpty()) {
                urlBuilder.addQueryParameter("sources", joinedSources)
            }
            urlBuilder.addQueryParameter("limit", limit.coerceIn(1, 50).toString())

            val request = Request.Builder()
                .url(urlBuilder.build())
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Mornye search HTTP ${response.code}")
                }
                parseMornyeSearchResponse(raw)
            }
        }
    }

    suspend fun resolveMornyeUrl(
        config: PersistedAppConfig,
        url: String,
    ): Result<MornyeResolveResponse> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject().put("url", url.trim()).toString()
            val request = Request.Builder()
                .url("$base/api/mornye/resolve")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Resolve link failed (HTTP ${response.code})")
                }
                parseMornyeResolveResponse(raw)
            }
        }
    }

    suspend fun acquireMornyeBatch(
        config: PersistedAppConfig,
        batchRequest: MornyeAcquireBatchRequest,
    ): Result<MornyeAcquireBatchResponse> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = serializeMornyeAcquireBatchRequest(batchRequest).toString()
            val request = Request.Builder()
                .url("$base/api/mornye/acquire-batch")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Batch acquire failed (HTTP ${response.code})")
                }
                parseMornyeAcquireBatchResponse(raw)
            }
        }
    }

    suspend fun getPlaybackSession(
        config: PersistedAppConfig,
    ): Result<ServerPlaybackSessionUi?> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/playback/session")
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Playback session fetch failed (HTTP ${response.code})")
                }
                parsePlaybackSessionResponse(raw)
            }
        }
    }

    suspend fun putPlaybackSession(
        config: PersistedAppConfig,
        queue: List<PlaybackQueueTrackDto>,
        currentIndex: Int,
        positionMs: Long,
        isPlaying: Boolean,
        sourceLabel: String?,
        deviceName: String? = "Android",
        updatedAt: Long = System.currentTimeMillis(),
    ): Result<Boolean> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = serializePutPlaybackSessionRequest(
                queue = queue,
                currentIndex = currentIndex,
                positionMs = positionMs,
                isPlaying = isPlaying,
                sourceLabel = sourceLabel,
                deviceName = deviceName,
                updatedAt = updatedAt,
            ).toString()
            val request = Request.Builder()
                .url("$base/api/playback/session")
                .put(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Playback session update failed (HTTP ${response.code})")
                }
                val obj = runCatching { JSONObject(raw) }.getOrNull()
                obj?.optBoolean("ok", true) ?: true
            }
        }
    }

    suspend fun postPlaybackHistory(
        config: PersistedAppConfig,
        songId: String,
        title: String,
        artist: String,
        album: String,
        albumId: String?,
        coverArt: String?,
        durationSecs: Long,
        playedAt: Long = System.currentTimeMillis(),
    ): Result<Boolean> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val body = JSONObject().apply {
                put("song_id", songId)
                put("title", title)
                put("artist", artist)
                put("album", album)
                put("album_id", albumId?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
                put("cover_art", coverArt?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
                put("duration", durationSecs.coerceAtLeast(0L))
                put("played_at", playedAt)
            }
            val request = Request.Builder()
                .url("$base/api/playback/history")
                .post(body.toString().toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Play history failed (HTTP ${response.code})")
                }
                true
            }
        }
    }

    suspend fun postPlaybackFeedback(
        config: PersistedAppConfig,
        songId: String?,
        artist: String,
        track: String,
        genre: String?,
        signal: PlaybackFeedbackSignal,
        remainingQueueIds: List<String>?,
    ): Result<PlaybackFeedbackResponseUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val body = JSONObject().apply {
                if (!songId.isNullOrBlank()) {
                    put("song_id", songId)
                }
                put("artist", artist)
                put("track", track)
                if (!genre.isNullOrBlank()) {
                    put("genre", genre)
                }
                put("signal", signal.wireValue)
                if (remainingQueueIds != null) {
                    put("remaining_queue_ids", JSONArray(remainingQueueIds))
                }
            }
            val request = Request.Builder()
                .url("$base/api/playback/feedback")
                .post(body.toString().toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Playback feedback failed (HTTP ${response.code})")
                }
                parsePlaybackFeedbackResponse(raw)
            }
        }
    }

    private fun parseCandidateReasonLabel(reasonObj: JSONObject?): String? {
        if (reasonObj == null) return null
        return when (reasonObj.optNonNullString("kind")) {
            "radio_seed" -> "Radio seed"
            "more_from_artist" -> reasonObj.optNonNullString("artist")?.let { "More from $it" }
            "similar_artist" -> reasonObj.optNonNullString("seed_artist")?.let { "Similar to $it" }
            "taste_wildcard" -> reasonObj.optNonNullString("genre")?.let { "Wildcard · $it" }
            "moment_match" -> reasonObj.optNonNullString("mood_tag") ?: reasonObj.optNonNullString("genre")
            "library_match" -> reasonObj.optNonNullString("matched_genre")
            else -> null
        }
    }

    private fun Request.Builder.applyAuth(config: PersistedAppConfig): Request.Builder {
        header("Accept", "application/json")
        when (config.authKind) {
            StoredAuthKind.BEARER -> if (config.authToken.isNotBlank()) {
                header("Authorization", "Bearer ${config.authToken}")
            }
            StoredAuthKind.COOKIE -> if (config.authToken.isNotBlank()) {
                header("Cookie", "auth_token=${config.authToken}")
            }
            StoredAuthKind.NONE -> Unit
        }
        return this
    }

    internal fun parseContextualMix(obj: JSONObject): ContextualMixUi {
        val slug = obj.optNonNullString("slug").orEmpty()
        val i18nKey = obj.optNonNullString("i18n_key").orEmpty()
        val customName = obj.optNonNullString("custom_name")
        val customDesc = obj.optNonNullString("custom_description")
        val country = obj.optNonNullString("country_code")
        val localPct = if (obj.has("local_pct") && !obj.isNull("local_pct")) obj.optInt("local_pct") else null
        val (fallbackTitle, fallbackSub) = defaultMixCopy(slug, i18nKey)
        return ContextualMixUi(
            slug = slug,
            kind = obj.optNonNullString("kind") ?: "rolling",
            i18nKey = i18nKey,
            title = customName ?: fallbackTitle,
            subtitle = customDesc ?: fallbackSub,
            countryCode = country,
            localPct = localPct,
            ownedPct = obj.optInt("owned_pct", 75),
            offlinePriority = obj.optBoolean("offline_priority", false),
            excludeFromCoreTaste = obj.optBoolean("exclude_from_core_taste", false),
            steering = CultureSteeringOption.fromWire(obj.optNonNullString("steering")),
            activeFrom = obj.optNonNullString("active_from"),
            activeUntil = obj.optNonNullString("active_until"),
            expiresAt = obj.optNonNullString("expires_at"),
            navidromePlaylistId = obj.optNonNullString("navidrome_playlist_id"),
            trackCount = obj.optInt("track_count", 0),
            targetTracks = obj.optInt("target_tracks", 25),
        )
    }

    internal fun parseCultureProfile(obj: JSONObject): UserCultureProfileUi {
        val langs = mutableListOf<String>()
        val langsArr = obj.optJSONArray("preferred_languages") ?: JSONArray()
        for (i in 0 until langsArr.length()) {
            if (!langsArr.isNull(i)) {
                langsArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { langs.add(it) }
            }
        }
        val weights = mutableListOf<Pair<String, Float>>()
        val wArr = obj.optJSONArray("inferred_area_weights") ?: JSONArray()
        for (i in 0 until wArr.length()) {
            val pair = wArr.optJSONArray(i) ?: continue
            if (pair.length() >= 2 && !pair.isNull(0)) {
                val code = pair.optString(0).trim()
                val weight = pair.optDouble(1, 0.0).toFloat()
                if (code.isNotBlank() && weight > 0f) weights.add(code to weight)
            }
        }
        val tags = mutableListOf<String>()
        val tagsArr = obj.optJSONArray("inferred_local_tags") ?: JSONArray()
        for (i in 0 until tagsArr.length()) {
            if (!tagsArr.isNull(i)) {
                tagsArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { tags.add(it) }
            }
        }
        return UserCultureProfileUi(
            homeCountry = obj.optNonNullString("home_country"),
            preferredLanguages = langs,
            localCultureRatio = obj.optDouble("local_culture_ratio", 0.45).toFloat().coerceIn(0f, 1f),
            inferredAreaWeights = weights,
            inferredLocalTags = tags,
            weatherCity = obj.optNonNullString("weather_city"),
        )
    }

    companion object {
        private val LRC_TIMESTAMP_REGEX = Regex("""\[\d{1,2}:\d{2}(?:[.:]\d{1,3})?]""")

        fun parseLyricsResponse(raw: String): TrackLyricsData? {
            val arr = JSONArray(raw)
            if (arr.length() == 0) return null

            var chosen: JSONObject? = null
            for (i in 0 until arr.length()) {
                val candidate = arr.optJSONObject(i) ?: continue
                val lineCount = candidate.optJSONArray("lines")?.length() ?: 0
                if (candidate.optBoolean("synced", false) && lineCount > 0) {
                    chosen = candidate
                    break
                }
            }
            if (chosen == null) {
                for (i in 0 until arr.length()) {
                    val candidate = arr.optJSONObject(i) ?: continue
                    val lineCount = candidate.optJSONArray("lines")?.length() ?: 0
                    if (lineCount > 0) {
                        chosen = candidate
                        break
                    }
                }
            }
            val selected = chosen ?: arr.optJSONObject(0) ?: return null
            val linesArr = selected.optJSONArray("lines") ?: JSONArray()
            val lines = buildList {
                for (i in 0 until linesArr.length()) {
                    val obj = linesArr.optJSONObject(i) ?: continue
                    val startMs = if (obj.has("start_ms") && !obj.isNull("start_ms")) {
                        obj.optLong("start_ms")
                    } else {
                        null
                    }
                    val rawText = if (obj.has("text") && !obj.isNull("text")) {
                        obj.optString("text", "")
                    } else {
                        ""
                    }
                    val text = rawText.trim()
                    if (text.isEmpty() && startMs == null) continue
                    add(LyricLine(startMs = startMs, text = text))
                }
            }
            val isWireSynced = selected.optBoolean("synced", false)
            val finalLines = if (
                !isWireSynced &&
                lines.isNotEmpty() &&
                lines.all { it.startMs == null } &&
                lines.any { LRC_TIMESTAMP_REGEX.containsMatchIn(it.text) }
            ) {
                LyricsSync.parseLrc(lines.joinToString("\n") { it.text })
            } else {
                lines
            }
            return TrackLyricsData(
                displayArtist = selected.optNonNullString("display_artist"),
                displayTitle = selected.optNonNullString("display_title"),
                lang = selected.optNonNullString("lang").orEmpty(),
                synced = isWireSynced || finalLines.any { it.startMs != null },
                offsetMs = selected.optLong("offset_ms", 0L),
                lines = finalLines,
            )
        }

        fun normalizeBaseUrl(raw: String): String {
            val trimmed = raw.trim().trimEnd('/')
            if (trimmed.isEmpty()) throw IOException("Server URL is required")
            val withScheme = if (trimmed.startsWith("http://", ignoreCase = true) ||
                trimmed.startsWith("https://", ignoreCase = true)
            ) {
                trimmed
            } else {
                "https://$trimmed"
            }
            return withScheme.trimEnd('/')
        }

        fun buildAuthHeader(config: PersistedAppConfig): Pair<String, String>? = when (config.authKind) {
            StoredAuthKind.BEARER -> config.authToken.takeIf { it.isNotBlank() }?.let {
                "Authorization" to "Bearer $it"
            }
            StoredAuthKind.COOKIE -> config.authToken.takeIf { it.isNotBlank() }?.let {
                "Cookie" to "auth_token=$it"
            }
            StoredAuthKind.NONE -> null
        }

        fun buildAuthHeadersMap(config: PersistedAppConfig): Map<String, String> =
            buildAuthHeader(config)?.let { mapOf(it) } ?: emptyMap()

        fun jamStreamUrl(baseUrl: String, roomId: String, songId: String): String {
            val base = normalizeBaseUrl(baseUrl)
            return "$base/api/jam".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(roomId.trim())
                ?.addPathSegment("stream")
                ?.addPathSegment(songId.trim())
                ?.build()
                ?.toString()
                ?: "$base/api/jam/${roomId.trim()}/stream/${songId.trim()}"
        }

        /**
         * Cleans user-pasted token strings, recognizing `Bearer <tok>` and `auth_token=<tok>` prefixes.
         */
        fun parseTokenInput(rawInput: String, defaultIsBearer: Boolean): ParsedTokenInput {
            val trimmed = rawInput.trim()
            return when {
                trimmed.startsWith("Bearer ", ignoreCase = true) -> ParsedTokenInput(
                    authKind = StoredAuthKind.BEARER,
                    token = trimmed.substring(7).trim(),
                )
                trimmed.startsWith("auth_token=", ignoreCase = true) -> ParsedTokenInput(
                    authKind = StoredAuthKind.COOKIE,
                    token = trimmed.substring(11).substringBefore(';').trim(),
                )
                else -> ParsedTokenInput(
                    authKind = if (defaultIsBearer) StoredAuthKind.BEARER else StoredAuthKind.COOKIE,
                    token = trimmed,
                )
            }
        }

        /**
         * Parses a single JSON text frame from `/api/downloads/updates` matching [expectedRequestId].
         */
        fun parseAcquireAndPlayWsFrame(text: String, expectedRequestId: String): AcquireWsEvent? {
            val (reqId, event) = parseAcquireAndPlayWsEventWithId(text) ?: return null
            return if (reqId == expectedRequestId) event else null
        }

        /**
         * Parses any `AcquireAndPlay` frame from `/api/downloads/updates` returning `(requestId, event)`.
         */
        fun parseAcquireAndPlayWsEventWithId(text: String): Pair<String, AcquireWsEvent>? {
            val root = runCatching { JSONObject(text) }.getOrNull() ?: return null
            val ev = root.optJSONObject("AcquireAndPlay") ?: return null
            val reqId = ev.optNonNullString("request_id") ?: return null
            val stageObj = ev.optJSONObject("stage") ?: return null
            val parsed = when (stageObj.optNonNullString("stage")) {
                "acquiring" -> {
                    val source = stageObj.optNonNullString("source")
                    if (source != null) {
                        AcquireWsEvent.Progress(
                            stageLabel = "DOWNLOADING",
                            isDownloading = true,
                            source = source,
                        )
                    } else {
                        AcquireWsEvent.Progress(
                            stageLabel = "QUEUED",
                            isDownloading = false,
                            source = null,
                        )
                    }
                }
                "importing" -> AcquireWsEvent.Progress(stageLabel = "IMPORTING", isDownloading = true)
                "indexing" -> AcquireWsEvent.Progress(stageLabel = "INDEXING", isDownloading = true)
                "ready" -> AcquireWsEvent.Ready(
                    songId = stageObj.optNonNullString("navidrome_song_id"),
                    codec = stageObj.optNonNullString("codec"),
                )
                "needs_manual_choice" -> {
                    val resultsArr = stageObj.optJSONArray("results") ?: JSONArray()
                    val candidates = buildList {
                        for (idx in 0 until resultsArr.length()) {
                            val g = resultsArr.optJSONObject(idx) ?: continue
                            val items = g.optJSONArray("items") ?: continue
                            if (items.length() == 0) continue
                            add(
                                AcquireCandidateGroup(
                                    source = g.optNonNullString("source") ?: "unknown",
                                    groupId = g.optNonNullString("group_id").orEmpty(),
                                    title = g.optNonNullString("title") ?: "Unknown release",
                                    artist = g.optNonNullString("artist"),
                                    itemCount = g.optInt("item_count", items.length()),
                                    totalSizeBytes = g.optLong("total_size", 0L),
                                    quality = g.optNonNullString("quality").orEmpty(),
                                    score = g.optDouble("score", 0.0),
                                    itemsJson = items.toString(),
                                ),
                            )
                        }
                    }
                    AcquireWsEvent.NeedsManualChoice(
                        searchId = stageObj.optNonNullString("search_id").orEmpty(),
                        bestScore = stageObj.optDouble("best_score", 0.0),
                        threshold = stageObj.optDouble("threshold", 0.0),
                        candidates = candidates,
                    )
                }
                "failed" -> {
                    val failureObj = stageObj.optJSONObject("failure")
                    val msg = failureObj?.optNonNullString("message")
                        ?: failureObj?.optNonNullString("summary")
                        ?: failureObj?.optNonNullString("detail")
                        ?: "Acquisition failed"
                    AcquireWsEvent.Failed(msg)
                }
                else -> null
            } ?: return null
            return reqId to parsed
        }

        internal fun extractAuthTokenFromCookies(setCookieHeaders: List<String>): String? {
            for (header in setCookieHeaders) {
                val firstPart = header.substringBefore(';').trim()
                val eq = firstPart.indexOf('=')
                if (eq > 0) {
                    val name = firstPart.substring(0, eq).trim()
                    val value = firstPart.substring(eq + 1).trim()
                    if (name == "auth_token" && value.isNotEmpty()) {
                        return value
                    }
                }
            }
            return null
        }

        private fun extractErrorMessage(body: String): String? {
            val trimmed = body.trim()
            if (trimmed.isEmpty()) return null
            return runCatching {
                val obj = JSONObject(trimmed)
                obj.optNonNullString("message")
                    ?: obj.optNonNullString("error")
                    ?: obj.optNonNullString("detail")
            }.getOrNull() ?: trimmed.take(160)
        }

        internal fun buildContextualMixesUrl(
            serverUrl: String,
            localHour: Int,
            localWeekday: Int = currentIsoWeekday(),
            lat: Double? = null,
            lon: Double? = null,
        ): HttpUrl {
            val base = normalizeBaseUrl(serverUrl)
            val builder = "$base/api/discovery/contextual-mixes".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addQueryParameter("local_hour", localHour.coerceIn(0, 23).toString())
                ?.addQueryParameter("local_weekday", localWeekday.coerceIn(1, 7).toString())
                ?: throw IOException("Invalid Soulbeet server URL")
            if (lat != null && lon != null) {
                val sanitized = CoarseLocationProvider.sanitizeCoarseCoordinates(lat, lon)
                if (sanitized != null) {
                    builder.addQueryParameter("lat", String.format(Locale.ROOT, "%.1f", sanitized.first))
                    builder.addQueryParameter("lon", String.format(Locale.ROOT, "%.1f", sanitized.second))
                }
            }
            return builder.build()
        }

        internal fun calendarDayOfWeekToIso(dayOfWeek: Int): Int = when (dayOfWeek) {
            Calendar.MONDAY -> 1
            Calendar.TUESDAY -> 2
            Calendar.WEDNESDAY -> 3
            Calendar.THURSDAY -> 4
            Calendar.FRIDAY -> 5
            Calendar.SATURDAY -> 6
            Calendar.SUNDAY -> 7
            else -> 1
        }

        internal fun currentIsoWeekday(): Int =
            calendarDayOfWeekToIso(Calendar.getInstance().get(Calendar.DAY_OF_WEEK))

        internal fun defaultMixCopy(slug: String, i18nKey: String): Pair<String, String> {
            fun lookup(raw: String): Pair<String, String>? =
                when (raw.trim().lowercase(Locale.ROOT)) {
                    "mix.seasonal.winter_holiday", "winter_holiday", "noel", "christmas" ->
                        "Christmas Mix" to "Christmas favorites and festive classics, blended to your taste."
                    "mix.seasonal.new_years_eve", "new_years_eve", "nye" ->
                        "New Year's Eve" to "High-energy dance floor staples and regional party picks to close the year."
                    "mix.seasonal.cozy_winter", "cozy_winter" ->
                        "Cozy Winter" to "Fireside folk, gentle ambient, and acoustic warmth for cold winter days."
                    "mix.seasonal.lunar_new_year", "lunar_new_year" ->
                        "Lunar New Year" to "Celebratory regional pop and fresh festive picks for the new lunar cycle."
                    "mix.seasonal.valentines", "valentines" ->
                        "Date Night" to "Smooth soul, jazz, R&B, and romantic classics set for an intimate evening."
                    "mix.seasonal.carnival", "carnival" ->
                        "Carnival Beats" to "Percussive rhythms, samba, funk, and vibrant carnival energy."
                    "mix.seasonal.celtic_spring", "celtic_spring" ->
                        "Celtic Folk" to "Spirited Irish trad, Celtic folk, and lively acoustic pub anthems."
                    "mix.seasonal.spring", "spring" ->
                        "Spring Awakening" to "Fresh indie, acoustic warmth, and bright new-season discoveries."
                    "mix.seasonal.summer", "summer" ->
                        "Summer Anthems" to "Sun-soaked grooves, upbeat pop, and warm-weather classics."
                    "mix.seasonal.summer_solstice", "summer_solstice" ->
                        "Midsummer Solstice" to "Golden-hour indie, festival electro, and long-evening summer sounds."
                    "mix.seasonal.late_summer_reset", "late_summer_reset" ->
                        "Late Summer Reset" to "Hazy dream pop, indie grooves, and bittersweet September transitions."
                    "mix.seasonal.autumn", "autumn" ->
                        "Autumn Sessions" to "Cozy acoustic textures, folk, jazz, and mellow indie cuts."
                    "mix.seasonal.halloween", "halloween" ->
                        "Darkwave Halloween" to "Atmospheric darkwave, post-punk, and nocturnal synth textures."
                    "mix.moment.drive", "drive" ->
                        "Drive Mix" to "Offline-prioritized favorites and upbeat momentum built for the road."
                    "mix.moment.morning", "morning" ->
                        "Morning Lift" to "Bright grooves and familiar lifts to ease into the day."
                    "mix.moment.focus", "focus" ->
                        "Deep Focus" to "Steady ambient, instrumental, and downtempo cuts for uninterrupted flow."
                    "mix.moment.evening_unwind", "evening_unwind" ->
                        "Evening Unwind" to "Warm soul, acoustic folk, and mellow cuts to ease out of the day."
                    "mix.moment.dinner_groove", "dinner_groove" ->
                        "Dinner Groove" to "Feel-good funk, bossa nova, and nu-disco grooves for cooking and company."
                    "mix.moment.late_night", "late_night" ->
                        "Late Night" to "Low-lit dream pop, trip hop, and midnight library favorites."
                    "mix.moment.rainy_day", "rainy_day" ->
                        "Rainy Day" to "Soft acoustic folk, piano, and warm reflective melodies for rainy weather."
                    "mix.moment.snow_day", "snow_day" ->
                        "Snow Day" to "Hushed Nordic folk, gentle piano, and ambient warmth for snowy skies."
                    "mix.moment.storm_night", "storm_night" ->
                        "Storm & Thunder" to "Brooding post-rock, shoegaze, and moody trip hop built for stormy weather."
                    "mix.moment.sunny_day", "sunny_day" ->
                        "Sunny Vibes" to "Bright funk, soul, indie pop, and sun-drenched grooves for clear skies."
                    "mix.moment.friday_night", "friday_night" ->
                        "Weekend Warmup" to "Upbeat electro, disco, and indie energy for Friday and Saturday nights."
                    "mix.moment.sunday_morning", "sunday_morning" ->
                        "Sunday Morning Coffee" to "Unrushed jazz, warm soul, and acoustic favorites for a slow start."
                    "mix.moment.forgotten_gems", "forgotten_gems" ->
                        "Forgotten Gems" to "Top-rated favorites from your library that you have not spun in months."
                    "mix.moment.fresh_arrivals", "fresh_arrivals" ->
                        "Fresh Arrivals" to "Recently added tracks in your library waiting for their first proper listen."
                    "mix.moment.decade_80s", "decade_80s" ->
                        "80s Wave" to "Your library's finest 1980s synth, new wave, and classic cuts."
                    "mix.moment.decade_90s", "decade_90s" ->
                        "90s Mix" to "Standout 1990s records and golden-era favorites from your collection."
                    "mix.moment.decade_2000s", "decade_2000s" ->
                        "2000s Mix" to "Essential 2000s indie, electronic, and throwback tracks from your library."
                    "mix.rolling.conservative", "mix.rolling.comfort", "conservative", "comfort" ->
                        "Comfort Zone" to "High-rotation favorites and trusted genres from your library."
                    "mix.rolling.balanced", "mix.rolling.weekly_radar", "balanced", "weekly_radar" ->
                        "Fresh Picks" to "Fresh recommendations tuned to your recent listening momentum."
                    "mix.rolling.adventurous", "mix.rolling.deep_cuts", "adventurous", "deep_cuts" ->
                        "Deep Cuts" to "Hidden gems and adventurous tracks beyond your usual rotation."
                    else -> null
                }

            val trimmedKey = i18nKey.trim()
            if (trimmedKey.isNotEmpty()) {
                lookup(trimmedKey)?.let { return it }
            }
            lookup(slug)?.let { return it }

            val fallbackSource = trimmedKey
                .substringAfterLast('.')
                .trim()
                .ifBlank { slug }
            val title = fallbackSource
                .split('_', '-', '.')
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .joinToString(" ") { part -> part.replaceFirstChar { it.titlecase(Locale.ROOT) } }
                .ifBlank { "Curated Mix" }
            return title to "Contextual Soulbeet mix"
        }

        private val MORNYE_URL_HOSTS = setOf(
            "open.spotify.com",
            "spotify.com",
            "www.spotify.com",
            "spotify.link",
            "music.apple.com",
            "itunes.apple.com",
            "music.youtube.com",
            "youtu.be",
            "tidal.com",
            "listen.tidal.com",
            "www.tidal.com",
            "deezer.com",
            "www.deezer.com",
            "deezer.page.link",
            "link.deezer.com",
            "qobuz.com",
            "www.qobuz.com",
            "open.qobuz.com",
            "play.qobuz.com",
            "listenbrainz.org",
        )

        private val YOUTUBE_WEB_HOSTS = setOf(
            "youtube.com",
            "www.youtube.com",
            "m.youtube.com",
        )

        fun looksLikeMusicUrl(query: String): Boolean {
            val trimmed = query.trim()
            if (trimmed.isEmpty() || trimmed.any { it.isWhitespace() }) return false
            val lower = trimmed.lowercase(Locale.ROOT)
            if (lower.startsWith("spotify:")) {
                return lower.length > "spotify:".length
            }
            val afterScheme = when {
                lower.startsWith("https://") -> lower.removePrefix("https://")
                lower.startsWith("http://") -> lower.removePrefix("http://")
                else -> return false
            }
            val hostAndPort = afterScheme.substringBefore('/').substringBefore('?').substringBefore('#')
            val host = hostAndPort.substringAfterLast('@').substringBefore(':')
            if (host in MORNYE_URL_HOSTS) return true
            return host in YOUTUBE_WEB_HOSTS && (
                afterScheme.contains("/playlist") ||
                    afterScheme.contains("list=") ||
                    afterScheme.contains("/watch")
                )
        }

        fun mornyeSourceDisplayName(source: String): String = when (source.trim().lowercase(Locale.ROOT)) {
            "spotify", "spotify-web", "spotify_web" -> "Spotify"
            "apple_music", "apple-music", "apple" -> "Apple Music"
            "youtube_music", "youtube-music", "ytmusic-spotiflac", "yt_music", "ytmusic", "youtube" -> "YT Music"
            "deezer", "deezer-web" -> "Deezer"
            "tidal", "tidal-web", "tidal_web" -> "Tidal"
            "qobuz", "qobuz-web", "qobuz_web" -> "Qobuz"
            "listenbrainz" -> "ListenBrainz"
            "musicbrainz" -> "MusicBrainz"
            else -> source.trim()
        }

        internal fun parseMornyeSourcesResponse(raw: String): MornyeSourcesResponse {
            val obj = JSONObject(raw)
            val providersArr = obj.optJSONArray("search_providers") ?: JSONArray()
            val providers = buildList {
                for (i in 0 until providersArr.length()) {
                    val p = providersArr.optJSONObject(i) ?: continue
                    val id = p.optNonNullString("id") ?: continue
                    val name = p.optNonNullString("name") ?: mornyeSourceDisplayName(id)
                    add(
                        MornyeProviderInfo(
                            id = id,
                            name = name,
                            enabled = p.optBoolean("enabled", true),
                        ),
                    )
                }
            }
            val dlArr = obj.optJSONArray("download_sources") ?: JSONArray()
            val downloadSources = buildList {
                for (i in 0 until dlArr.length()) {
                    if (!dlArr.isNull(i)) {
                        dlArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                    }
                }
            }
            return MornyeSourcesResponse(
                available = obj.optBoolean("available", false),
                searchProviders = providers,
                downloadSources = downloadSources,
            )
        }

        internal fun parseMornyeSearchResponse(raw: String): MornyeSearchResponse {
            val obj = JSONObject(raw)
            val sourcesArr = obj.optJSONArray("sources") ?: JSONArray()
            val sources = buildList {
                for (i in 0 until sourcesArr.length()) {
                    if (!sourcesArr.isNull(i)) {
                        sourcesArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                    }
                }
            }
            val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
            val tracks = buildList {
                for (i in 0 until tracksArr.length()) {
                    val t = tracksArr.optJSONObject(i) ?: continue
                    val durationMs = t.optNullableLong("duration_ms")
                    val durationSecs = t.optNullableLong("duration_s") ?: durationMs?.div(1000L)
                    add(
                        MornyeSearchTrack(
                            id = t.optNonNullString("id").orEmpty(),
                            title = t.optNonNullString("title").orEmpty(),
                            artist = t.optNonNullString("artist").orEmpty(),
                            album = t.optNonNullString("album"),
                            durationMs = durationMs,
                            durationSecs = durationSecs,
                            coverUrl = t.optNonNullString("cover_url"),
                            externalUrl = t.optNonNullString("external_url"),
                            isrc = t.optNonNullString("isrc"),
                            source = t.optNonNullString("source").orEmpty(),
                            inLibrary = t.optBoolean("in_library", false),
                        ),
                    )
                }
            }
            val albumsArr = obj.optJSONArray("albums") ?: JSONArray()
            val albums = buildList {
                for (i in 0 until albumsArr.length()) {
                    val a = albumsArr.optJSONObject(i) ?: continue
                    add(
                        MornyeSearchAlbum(
                            id = a.optNonNullString("id").orEmpty(),
                            title = a.optNonNullString("title").orEmpty(),
                            artist = a.optNonNullString("artist").orEmpty(),
                            releaseDate = a.optNonNullString("release_date"),
                            coverUrl = a.optNonNullString("cover_url"),
                            externalUrl = a.optNonNullString("external_url"),
                            source = a.optNonNullString("source").orEmpty(),
                            inLibrary = a.optBoolean("in_library", false),
                        ),
                    )
                }
            }
            val playlistsArr = obj.optJSONArray("playlists") ?: JSONArray()
            val playlists = buildList {
                for (i in 0 until playlistsArr.length()) {
                    val p = playlistsArr.optJSONObject(i) ?: continue
                    add(
                        MornyeSearchPlaylist(
                            id = p.optNonNullString("id").orEmpty(),
                            title = p.optNonNullString("title").orEmpty(),
                            owner = p.optNonNullString("owner"),
                            trackCount = p.optNullableInt("track_count"),
                            coverUrl = p.optNonNullString("cover_url"),
                            externalUrl = p.optNonNullString("external_url"),
                            source = p.optNonNullString("source").orEmpty(),
                        ),
                    )
                }
            }
            val errorsObj = obj.optJSONObject("provider_errors")
            val providerErrors = buildMap {
                if (errorsObj != null) {
                    val keys = errorsObj.keys()
                    while (keys.hasNext()) {
                        val k = keys.next()
                        errorsObj.optNonNullString(k)?.let { put(k, it) }
                    }
                }
            }
            return MornyeSearchResponse(
                query = obj.optNonNullString("query").orEmpty(),
                sources = sources,
                tracks = tracks,
                albums = albums,
                playlists = playlists,
                providerErrors = providerErrors,
            )
        }

        internal fun parseMornyeResolveResponse(raw: String): MornyeResolveResponse {
            val obj = JSONObject(raw)
            val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
            val tracks = buildList {
                for (i in 0 until tracksArr.length()) {
                    val t = tracksArr.optJSONObject(i) ?: continue
                    val durationMs = t.optNullableLong("duration_ms")
                    val durationSecs = t.optNullableLong("duration_s") ?: durationMs?.div(1000L)
                    add(
                        MornyeResolvedTrack(
                            index = t.optInt("index", i),
                            title = t.optNonNullString("title").orEmpty(),
                            artist = t.optNonNullString("artist").orEmpty(),
                            album = t.optNonNullString("album"),
                            durationMs = durationMs,
                            durationSecs = durationSecs,
                            trackNumber = t.optNullableInt("track_number"),
                            discNumber = t.optNullableInt("disc_number"),
                            coverUrl = t.optNonNullString("cover_url"),
                            externalUrl = t.optNonNullString("external_url"),
                            isrc = t.optNonNullString("isrc"),
                            inLibrary = t.optBoolean("in_library", false),
                            matchedSongId = t.optNonNullString("matched_song_id"),
                        ),
                    )
                }
            }
            return MornyeResolveResponse(
                title = obj.optNonNullString("title").orEmpty(),
                kind = obj.optNonNullString("kind") ?: "playlist",
                source = obj.optNonNullString("source").orEmpty(),
                coverUrl = obj.optNonNullString("cover_url"),
                trackCount = obj.optInt("track_count", tracks.size),
                tracks = tracks,
            )
        }

        internal fun serializeMornyeAcquireBatchRequest(req: MornyeAcquireBatchRequest): JSONObject {
            val tracksArr = JSONArray()
            for (t in req.tracks) {
                val trackObj = JSONObject()
                    .put("title", t.title)
                    .put("artist", t.artist)
                    .put("in_library", t.inLibrary)
                t.album?.takeIf { it.isNotBlank() }?.let { trackObj.put("album", it) }
                t.durationSecs?.takeIf { it > 0L }?.let { trackObj.put("duration_s", it) }
                t.externalUrl?.takeIf { it.isNotBlank() }?.let { trackObj.put("external_url", it) }
                t.isrc?.takeIf { it.isNotBlank() }?.let { trackObj.put("isrc", it) }
                tracksArr.put(trackObj)
            }
            val body = JSONObject()
                .put("tracks", tracksArr)
                .put("backend", req.backend.wireValue)
                .put("quality", req.quality.wireValue)
                .put("create_playlist", req.createPlaylist)
                .put("skip_in_library", req.skipInLibrary)
            req.playlistName?.trim()?.takeIf { it.isNotEmpty() }?.let {
                body.put("playlist_name", it)
            }
            return body
        }

        internal fun parseMornyeAcquireBatchResponse(raw: String): MornyeAcquireBatchResponse {
            val obj = JSONObject(raw)
            return MornyeAcquireBatchResponse(
                jobId = obj.optNonNullString("job_id").orEmpty(),
                queuedCount = obj.optInt("queued_count", 0),
            )
        }

        internal fun serializePlaybackQueueTrack(track: PlaybackQueueTrackDto): JSONObject =
            JSONObject().apply {
                put("id", track.id)
                put("title", track.title)
                put("artist", track.artist)
                put("album", track.album)
                put("album_id", track.albumId?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
                put("cover_art", track.coverArt?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
                put("duration", track.duration.coerceAtLeast(0L))
                put("genre", track.genre?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
                put("rating", track.rating ?: JSONObject.NULL)
                put("starred", track.starred)
            }

        internal fun parsePlaybackQueueTrack(obj: JSONObject): PlaybackQueueTrackDto? {
            val id = obj.optNonNullString("id") ?: return null
            return PlaybackQueueTrackDto(
                id = id,
                title = obj.optNonNullString("title") ?: id,
                artist = obj.optNonNullString("artist").orEmpty(),
                album = obj.optString("album", "").takeIf { !obj.isNull("album") }.orEmpty(),
                albumId = obj.optNonNullString("album_id"),
                coverArt = obj.optNonNullString("cover_art"),
                duration = obj.optLong("duration", 0L).coerceAtLeast(0L),
                genre = obj.optNonNullString("genre"),
                rating = obj.optNullableInt("rating"),
                starred = obj.optBoolean("starred", false),
            )
        }

        internal fun serializePutPlaybackSessionRequest(
            queue: List<PlaybackQueueTrackDto>,
            currentIndex: Int,
            positionMs: Long,
            isPlaying: Boolean,
            sourceLabel: String?,
            deviceName: String?,
            updatedAt: Long,
        ): JSONObject = JSONObject().apply {
            val queueArr = JSONArray()
            for (t in queue) {
                queueArr.put(serializePlaybackQueueTrack(t))
            }
            put("queue", queueArr)
            put("current_index", currentIndex.coerceAtLeast(0))
            put("position_ms", positionMs.coerceAtLeast(0L))
            put("is_playing", isPlaying)
            put("source_label", sourceLabel?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
            put("device_name", deviceName?.takeIf { it.isNotBlank() } ?: JSONObject.NULL)
            put("updated_at", updatedAt)
        }

        internal fun parsePlaybackSessionResponse(raw: String): ServerPlaybackSessionUi? {
            val obj = JSONObject(raw)
            if (!obj.has("session") || obj.isNull("session")) return null
            val session = obj.optJSONObject("session") ?: return null
            val queueArr = session.optJSONArray("queue") ?: JSONArray()
            val queue = ArrayList<PlaybackQueueTrackDto>(queueArr.length())
            for (i in 0 until queueArr.length()) {
                val item = queueArr.optJSONObject(i) ?: continue
                parsePlaybackQueueTrack(item)?.let(queue::add)
            }
            return ServerPlaybackSessionUi(
                queue = queue,
                currentIndex = session.optInt("current_index", 0).coerceAtLeast(0),
                positionMs = session.optLong("position_ms", 0L).coerceAtLeast(0L),
                isPlaying = session.optBoolean("is_playing", false),
                sourceLabel = session.optNonNullString("source_label"),
                deviceName = session.optNonNullString("device_name"),
                updatedAt = session.optLong("updated_at", 0L),
            )
        }

        internal fun parsePlaybackFeedbackResponse(raw: String): PlaybackFeedbackResponseUi {
            val obj = JSONObject(raw)
            val removeArr = obj.optJSONArray("remove_song_ids") ?: JSONArray()
            val removeIds = ArrayList<String>(removeArr.length())
            for (i in 0 until removeArr.length()) {
                val id = removeArr.optString(i, "").trim()
                if (id.isNotEmpty()) removeIds.add(id)
            }
            val repArr = obj.optJSONArray("replacement_tracks") ?: JSONArray()
            val replacements = ArrayList<PlaybackQueueTrackDto>(repArr.length())
            for (i in 0 until repArr.length()) {
                val item = repArr.optJSONObject(i) ?: continue
                parsePlaybackQueueTrack(item)?.let(replacements::add)
            }
            return PlaybackFeedbackResponseUi(
                ok = obj.optBoolean("ok", true),
                removeSongIds = removeIds,
                replacementTracks = replacements,
            )
        }

        internal fun parseContinueQueueResponse(raw: String): ContinueQueueResponseUi {
            val obj = JSONObject(raw)
            val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
            val tracks = ArrayList<PlaybackQueueTrackDto>(tracksArr.length())
            for (i in 0 until tracksArr.length()) {
                val item = tracksArr.optJSONObject(i) ?: continue
                parsePlaybackQueueTrack(item)?.let(tracks::add)
            }
            return ContinueQueueResponseUi(
                ok = obj.optBoolean("ok", true),
                tracks = tracks,
                seedSummary = obj.optNonNullString("seed_summary").orEmpty(),
            )
        }

        internal fun serializeContextualMixesCache(mixes: List<ContextualMixUi>): String {
            val arr = JSONArray()
            for (m in mixes) {
                arr.put(
                    JSONObject().apply {
                        put("slug", m.slug)
                        put("kind", m.kind)
                        put("i18n_key", m.i18nKey)
                        put("custom_name", m.title)
                        put("custom_description", m.subtitle)
                        put("country_code", m.countryCode ?: JSONObject.NULL)
                        put("local_pct", m.localPct ?: JSONObject.NULL)
                        put("owned_pct", m.ownedPct)
                        put("offline_priority", m.offlinePriority)
                        put("exclude_from_core_taste", m.excludeFromCoreTaste)
                        put("steering", m.steering.wireValue)
                        put("active_from", m.activeFrom ?: JSONObject.NULL)
                        put("active_until", m.activeUntil ?: JSONObject.NULL)
                        put("expires_at", m.expiresAt ?: JSONObject.NULL)
                        put("navidrome_playlist_id", m.navidromePlaylistId ?: JSONObject.NULL)
                        put("track_count", m.trackCount)
                        put("target_tracks", m.targetTracks)
                    },
                )
            }
            return arr.toString()
        }

        internal fun parseContextualMixesCache(raw: String, parser: SoulbeetApiClient): List<ContextualMixUi> {
            val arr = JSONArray(raw)
            return buildList(arr.length()) {
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { add(parser.parseContextualMix(it)) }
                }
            }
        }

        internal fun serializeCultureProfileCache(profile: UserCultureProfileUi): String =
            JSONObject().apply {
                put("home_country", profile.homeCountry ?: JSONObject.NULL)
                put("preferred_languages", JSONArray(profile.preferredLanguages))
                val weightsArr = JSONArray()
                for ((code, weight) in profile.inferredAreaWeights) {
                    weightsArr.put(JSONArray().put(code).put(weight.toDouble()))
                }
                put("inferred_area_weights", weightsArr)
                put("local_culture_ratio", profile.localCultureRatio.toDouble())
                put("inferred_local_tags", JSONArray(profile.inferredLocalTags))
                put("weather_city", profile.weatherCity ?: JSONObject.NULL)
            }.toString()
    }
}

internal fun JSONObject.optNonNullString(key: String): String? {
    if (!has(key) || isNull(key)) return null
    return optString(key).trim().takeIf { it.isNotEmpty() }
}

internal fun JSONObject.optNullableLong(key: String): Long? {
    if (!has(key) || isNull(key)) return null
    return optLong(key)
}

internal fun JSONObject.optNullableInt(key: String): Int? {
    if (!has(key) || isNull(key)) return null
    return optInt(key)
}
