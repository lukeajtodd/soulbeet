package org.soulbeet.media

import android.content.Context
import android.net.Uri
import androidx.media3.common.MediaItem
import org.json.JSONArray
import org.json.JSONObject
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient

/**
 * Lightweight track metadata persisted alongside queue IDs so playback sessions can be
 * rebuilt cleanly even when tracks are not yet present in local SQLite (e.g. unowned
 * contextual mix tracks or cross-device server sessions).
 */
data class PersistedTrackMetadata(
    val id: String,
    val title: String,
    val artist: String,
    val album: String = "",
    val albumId: String? = null,
    val coverArtId: String? = null,
    val durationSecs: Long = 0L,
    val genre: String? = null,
    val userRating: Int = 0,
    val starred: Boolean = false,
    val isDiscovery: Boolean = false,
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
        durationSecs = durationSecs.coerceAtLeast(0L),
        year = null,
        genre = genre,
        bitRate = null,
        suffix = null,
        contentType = null,
        sizeBytes = null,
        coverArtId = coverArtId ?: id.takeIf { it.isNotBlank() },
        path = null,
        starred = starred,
        userRating = userRating.toLong(),
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = isDiscovery,
        updatedAt = 0L,
    )

    companion object {
        fun fromFfiTrack(track: FfiTrack): PersistedTrackMetadata = PersistedTrackMetadata(
            id = track.id,
            title = track.title,
            artist = track.artistName,
            album = track.albumName,
            albumId = track.albumId,
            coverArtId = track.coverArtId ?: track.id.takeIf { it.isNotBlank() },
            durationSecs = track.durationSecs.coerceAtLeast(0L),
            genre = track.genre,
            userRating = track.userRating.toInt(),
            starred = track.starred,
            isDiscovery = track.isDiscovery,
        )

        fun fromMediaItem(item: MediaItem): PersistedTrackMetadata? {
            val id = AutoBrowseTree.resolveTrackId(item).takeIf { it.isNotBlank() } ?: return null
            val meta = item.mediaMetadata
            val extras = meta.extras
            val rawAlbum = extras?.getString(AutoBrowseTree.EXTRA_RAW_ALBUM_NAME)
                ?: meta.albumTitle?.toString().orEmpty()
            val durationMs = meta.durationMs ?: 0L
            return PersistedTrackMetadata(
                id = id,
                title = meta.title?.toString()?.takeIf { it.isNotBlank() } ?: id,
                artist = meta.artist?.toString().orEmpty(),
                album = rawAlbum,
                albumId = extras?.getString(AutoBrowseTree.EXTRA_ALBUM_ID)?.takeIf { it.isNotBlank() },
                coverArtId = extras?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID)?.takeIf { it.isNotBlank() }
                    ?: id,
                durationSecs = (durationMs.coerceAtLeast(0L)) / 1_000L,
                genre = extras?.getString(AutoBrowseTree.EXTRA_GENRE)?.takeIf { it.isNotBlank() },
                userRating = extras?.getInt(AutoBrowseTree.EXTRA_RATING, 0) ?: 0,
                starred = extras?.getBoolean(AutoBrowseTree.EXTRA_IS_STARRED, false) ?: false,
                isDiscovery = extras?.getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false) ?: false,
            )
        }
    }
}

/**
 * Hydrated Media3 playback session restored from `lib/client-core`'s persisted SQLite state
 * (and optional local metadata fallback) for instant resumption.
 */
data class RestoredPlaybackSession(
    val items: List<MediaItem>,
    val startIndex: Int,
    val startPositionMs: Long,
    val sourceLabel: String?,
    val updatedAtMs: Long = 0L,
    val tracks: List<FfiTrack> = emptyList(),
)

/**
 * Persists and restores the active playback queue, index, position, and lightweight track
 * metadata via `lib/client-core` + local SharedPreferences fallback.
 */
object PlaybackSessionStore {

    private const val PREFS_NAME = "soulbeet_playback_session_v1"
    private const val KEY_SESSION_JSON = "session_json"
    private val localLock = Any()

    private data class LocalFallbackSession(
        val queueTrackIds: List<String>,
        val currentIndex: Int,
        val positionMs: Long,
        val isPlaying: Boolean,
        val sourceLabel: String?,
        val updatedAtMs: Long,
        val tracksById: Map<String, PersistedTrackMetadata>,
    )

    internal fun normalizeEpochMs(raw: Long): Long = when {
        raw <= 0L -> 0L
        raw < 10_000_000_000L -> raw * 1_000L
        else -> raw
    }

    /**
     * Persists the current playback queue, position, and optional lightweight track metadata.
     */
    suspend fun saveSession(
        core: CoreClient?,
        queueTrackIds: List<String>,
        currentIndex: Int,
        positionMs: Long,
        isPlaying: Boolean,
        sourceLabel: String?,
        nowUnixSec: Long = System.currentTimeMillis() / 1_000L,
        nowUnixMs: Long = nowUnixSec * 1_000L,
        context: Context? = null,
        fallbackTracks: List<PersistedTrackMetadata> = emptyList(),
    ) {
        val clampedIndex = if (queueTrackIds.isEmpty()) {
            0
        } else {
            currentIndex.coerceIn(0, queueTrackIds.lastIndex)
        }
        val clampedPosition = positionMs.coerceAtLeast(0L)
        val effectiveSec = if (nowUnixMs > 0L) nowUnixMs / 1_000L else nowUnixSec

        if (context != null) {
            writeLocalFallback(
                context = context,
                queueTrackIds = queueTrackIds,
                currentIndex = clampedIndex,
                positionMs = clampedPosition,
                isPlaying = isPlaying,
                sourceLabel = sourceLabel,
                updatedAtMs = nowUnixMs,
                fallbackTracks = fallbackTracks,
                syncCommit = true,
            )
        }

        if (core != null) {
            core.savePlaybackSession(
                FfiPersistedPlaybackSession(
                    queueTrackIds = queueTrackIds,
                    currentIndex = clampedIndex.toUInt(),
                    positionMs = clampedPosition.toULong(),
                    isPlaying = isPlaying,
                    sourceLabel = sourceLabel,
                    updatedAt = effectiveSec,
                ),
            )
        }
    }

    /**
     * Fast non-blocking local fallback persistence safe to call on Main during teardown hooks
     * (`onTaskRemoved`, `onDestroy`) right alongside detached `CoreClient` persistence.
     */
    fun saveLocalFallbackSync(
        context: Context,
        queueTrackIds: List<String>,
        currentIndex: Int,
        positionMs: Long,
        isPlaying: Boolean,
        sourceLabel: String?,
        nowUnixMs: Long = System.currentTimeMillis(),
        fallbackTracks: List<PersistedTrackMetadata> = emptyList(),
    ) {
        val clampedIndex = if (queueTrackIds.isEmpty()) 0 else currentIndex.coerceIn(0, queueTrackIds.lastIndex)
        writeLocalFallback(
            context = context,
            queueTrackIds = queueTrackIds,
            currentIndex = clampedIndex,
            positionMs = positionMs.coerceAtLeast(0L),
            isPlaying = isPlaying,
            sourceLabel = sourceLabel,
            updatedAtMs = nowUnixMs,
            fallbackTracks = fallbackTracks,
            syncCommit = false,
        )
    }

    suspend fun clearSession(core: CoreClient?, context: Context?) {
        if (context != null) {
            clearLocalFallback(context)
        }
        if (core != null) {
            runCatching {
                core.savePlaybackSession(
                    FfiPersistedPlaybackSession(
                        queueTrackIds = emptyList(),
                        currentIndex = 0u,
                        positionMs = 0uL,
                        isPlaying = false,
                        sourceLabel = null,
                        updatedAt = System.currentTimeMillis() / 1_000L,
                    ),
                )
            }
        }
    }

    fun clearLocalFallback(context: Context) {
        synchronized(localLock) {
            context.applicationContext
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .remove(KEY_SESSION_JSON)
                .apply()
        }
    }

    suspend fun getLocalUpdatedAtMs(context: Context, core: CoreClient? = null): Long {
        val localMs = loadLocalFallback(context)?.updatedAtMs ?: 0L
        val coreMs = if (core != null) {
            normalizeEpochMs(runCatching { core.loadPlaybackSession()?.updatedAt ?: 0L }.getOrDefault(0L))
        } else {
            0L
        }
        return maxOf(localMs, coreMs)
    }

    fun getFallbackTracks(context: Context, trackIds: List<String>): Map<String, FfiTrack> {
        if (trackIds.isEmpty()) return emptyMap()
        val local = loadLocalFallback(context) ?: return emptyMap()
        val result = HashMap<String, FfiTrack>(trackIds.size)
        for (id in trackIds) {
            local.tracksById[id]?.let { result[id] = it.toFfiTrack() }
        }
        return result
    }

    /**
     * Loads and hydrates the persisted playback session from `client-core` (and optional local
     * metadata fallback), preserving exact queue order, remapping `currentIndex` if any persisted
     * tracks were deleted, and clamping out-of-range indices and positions safely.
     */
    suspend fun restoreSession(
        core: CoreClient,
        artAuthority: String,
        mediaUriResolver: (FfiTrack) -> Uri? = { SoulbeetDataSourceFactory.trackUri(it.id) },
        context: Context? = null,
    ): RestoredPlaybackSession? {
        val corePersisted = runCatching { core.loadPlaybackSession() }.getOrNull()
        val localFallback = context?.let { loadLocalFallback(it) }

        val coreHasQueue = corePersisted != null && corePersisted.queueTrackIds.isNotEmpty()
        val localHasQueue = localFallback != null && localFallback.queueTrackIds.isNotEmpty()
        val coreUpdatedMs = normalizeEpochMs(corePersisted?.updatedAt ?: 0L)
        val localUpdatedMs = localFallback?.updatedAtMs ?: 0L

        val useLocal = localHasQueue && (!coreHasQueue || localUpdatedMs > coreUpdatedMs)
        val queueIds: List<String>
        val rawSavedIndexLong: Long
        val rawPosLong: Long
        val sourceLabel: String?
        val effectiveUpdatedAtMs: Long

        when {
            useLocal -> {
                val local = localFallback!!
                queueIds = local.queueTrackIds
                rawSavedIndexLong = local.currentIndex.toLong()
                rawPosLong = local.positionMs.coerceAtLeast(0L)
                sourceLabel = local.sourceLabel
                effectiveUpdatedAtMs = local.updatedAtMs
            }
            coreHasQueue -> {
                val persisted = corePersisted!!
                queueIds = persisted.queueTrackIds
                rawSavedIndexLong = persisted.currentIndex.toLong()
                rawPosLong = if (persisted.positionMs > Long.MAX_VALUE.toULong()) {
                    Long.MAX_VALUE
                } else {
                    persisted.positionMs.toLong()
                }.coerceAtLeast(0L)
                sourceLabel = persisted.sourceLabel
                effectiveUpdatedAtMs = maxOf(coreUpdatedMs, localUpdatedMs)
            }
            else -> return null
        }

        if (queueIds.isEmpty()) return null

        val tracksById = runCatching { core.getTracksByIds(queueIds) }
            .getOrDefault(emptyList())
            .associateBy { it.id }
        val fallbackById = localFallback?.tracksById.orEmpty()
        if (tracksById.isEmpty() && fallbackById.isEmpty()) return null

        val offlineIds = runCatching {
            core.listOfflineTracks().mapTo(HashSet()) { it.trackId }
        }.getOrDefault(emptySet())

        val hydratedItems = ArrayList<MediaItem>(queueIds.size)
        val hydratedTracks = ArrayList<FfiTrack>(queueIds.size)
        var remappedIndex: Int? = null
        var precedingPresentCount = 0

        queueIds.forEachIndexed { originalIdx, trackId ->
            val track = tracksById[trackId]
                ?: fallbackById[trackId]?.toFfiTrack()
                ?: return@forEachIndexed
            val newIdx = hydratedItems.size
            if (originalIdx.toLong() == rawSavedIndexLong) {
                remappedIndex = newIdx
            }
            if (originalIdx.toLong() < rawSavedIndexLong) {
                precedingPresentCount++
            }
            hydratedTracks.add(track)
            hydratedItems.add(
                AutoBrowseTree.mapTrack(
                    track = track,
                    artAuthority = artAuthority,
                    isOfflineCached = offlineIds.contains(track.id),
                    mediaUri = mediaUriResolver(track),
                    sourceLabel = sourceLabel,
                    isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                ),
            )
        }

        if (hydratedItems.isEmpty()) return null

        val finalIndex = when {
            rawSavedIndexLong <= 0L -> 0
            rawSavedIndexLong >= queueIds.size.toLong() -> hydratedItems.lastIndex
            remappedIndex != null -> remappedIndex!!
            else -> precedingPresentCount.coerceIn(0, hydratedItems.lastIndex)
        }

        val targetTrack = hydratedTracks[finalIndex]

        // Reset position to 0 if the originally saved track was deleted and we fell back to another.
        val positionForTrack = if (remappedIndex == null && rawSavedIndexLong in 0L until queueIds.size.toLong()) {
            0L
        } else if (targetTrack.durationSecs > 0L) {
            val maxPosMs = targetTrack.durationSecs * 1_000L
            rawPosLong.coerceIn(0L, maxPosMs)
        } else {
            rawPosLong
        }

        return RestoredPlaybackSession(
            items = hydratedItems,
            startIndex = finalIndex,
            startPositionMs = positionForTrack,
            sourceLabel = sourceLabel,
            updatedAtMs = effectiveUpdatedAtMs,
            tracks = hydratedTracks,
        )
    }

    private fun writeLocalFallback(
        context: Context,
        queueTrackIds: List<String>,
        currentIndex: Int,
        positionMs: Long,
        isPlaying: Boolean,
        sourceLabel: String?,
        updatedAtMs: Long,
        fallbackTracks: List<PersistedTrackMetadata>,
        syncCommit: Boolean,
    ) {
        synchronized(localLock) {
            val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            if (queueTrackIds.isEmpty()) {
                val editor = prefs.edit().remove(KEY_SESSION_JSON)
                if (syncCommit) editor.commit() else editor.apply()
                return
            }

            // Preserve any richer previously stored metadata (e.g. albumId/genre) for tracks still in queue.
            val existingById = loadLocalFallbackLocked(prefs)?.tracksById.orEmpty()
            val mergedTracks = LinkedHashMap<String, PersistedTrackMetadata>(fallbackTracks.size)
            for (meta in fallbackTracks) {
                val prev = existingById[meta.id]
                mergedTracks[meta.id] = if (prev != null) {
                    meta.copy(
                        albumId = meta.albumId ?: prev.albumId,
                        genre = meta.genre ?: prev.genre,
                        coverArtId = meta.coverArtId ?: prev.coverArtId,
                    )
                } else {
                    meta
                }
            }
            for (id in queueTrackIds) {
                if (!mergedTracks.containsKey(id)) {
                    existingById[id]?.let { mergedTracks[id] = it }
                }
            }

            val root = JSONObject().apply {
                put("queue_track_ids", JSONArray(queueTrackIds))
                put("current_index", currentIndex)
                put("position_ms", positionMs)
                put("is_playing", isPlaying)
                if (!sourceLabel.isNullOrBlank()) {
                    put("source_label", sourceLabel)
                } else {
                    put("source_label", JSONObject.NULL)
                }
                put("updated_at_ms", updatedAtMs)
                val tracksArr = JSONArray()
                for (meta in mergedTracks.values) {
                    tracksArr.put(
                        JSONObject().apply {
                            put("id", meta.id)
                            put("title", meta.title)
                            put("artist", meta.artist)
                            put("album", meta.album)
                            put("album_id", meta.albumId ?: JSONObject.NULL)
                            put("cover_art_id", meta.coverArtId ?: JSONObject.NULL)
                            put("duration_secs", meta.durationSecs)
                            put("genre", meta.genre ?: JSONObject.NULL)
                            put("user_rating", meta.userRating)
                            put("starred", meta.starred)
                            put("is_discovery", meta.isDiscovery)
                        },
                    )
                }
                put("tracks", tracksArr)
            }
            val editor = prefs.edit().putString(KEY_SESSION_JSON, root.toString())
            if (syncCommit) editor.commit() else editor.apply()
        }
    }

    private fun loadLocalFallback(context: Context): LocalFallbackSession? {
        synchronized(localLock) {
            val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            return loadLocalFallbackLocked(prefs)
        }
    }

    private fun loadLocalFallbackLocked(prefs: android.content.SharedPreferences): LocalFallbackSession? {
        val raw = prefs.getString(KEY_SESSION_JSON, null)?.takeIf { it.isNotBlank() } ?: return null
        return runCatching {
            val obj = JSONObject(raw)
            val idsArr = obj.optJSONArray("queue_track_ids") ?: JSONArray()
            val queueIds = ArrayList<String>(idsArr.length())
            for (i in 0 until idsArr.length()) {
                val id = idsArr.optString(i, "").trim()
                if (id.isNotEmpty()) queueIds.add(id)
            }
            val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
            val tracksById = HashMap<String, PersistedTrackMetadata>(tracksArr.length())
            for (i in 0 until tracksArr.length()) {
                val t = tracksArr.optJSONObject(i) ?: continue
                val id = t.optString("id", "").trim()
                if (id.isEmpty()) continue
                tracksById[id] = PersistedTrackMetadata(
                    id = id,
                    title = t.optString("title", id),
                    artist = t.optString("artist", ""),
                    album = t.optString("album", ""),
                    albumId = t.optString("album_id", "").takeIf { it.isNotBlank() && !t.isNull("album_id") },
                    coverArtId = t.optString("cover_art_id", "").takeIf { it.isNotBlank() && !t.isNull("cover_art_id") },
                    durationSecs = t.optLong("duration_secs", 0L).coerceAtLeast(0L),
                    genre = t.optString("genre", "").takeIf { it.isNotBlank() && !t.isNull("genre") },
                    userRating = t.optInt("user_rating", 0),
                    starred = t.optBoolean("starred", false),
                    isDiscovery = t.optBoolean("is_discovery", false),
                )
            }
            val sourceLabel = if (obj.has("source_label") && !obj.isNull("source_label")) {
                obj.optString("source_label", "").takeIf { it.isNotBlank() }
            } else {
                null
            }
            LocalFallbackSession(
                queueTrackIds = queueIds,
                currentIndex = obj.optInt("current_index", 0),
                positionMs = obj.optLong("position_ms", 0L).coerceAtLeast(0L),
                isPlaying = obj.optBoolean("is_playing", false),
                sourceLabel = sourceLabel,
                updatedAtMs = normalizeEpochMs(obj.optLong("updated_at_ms", 0L)),
                tracksById = tracksById,
            )
        }.getOrNull()
    }
}
