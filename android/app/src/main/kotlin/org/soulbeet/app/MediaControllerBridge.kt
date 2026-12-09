package org.soulbeet.app

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.guava.await
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.SoulbeetDataSourceFactory
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/**
 * Thin bridge connecting the Jetpack Compose UI to [SoulbeetMediaLibraryService] via Media3
 * [MediaController], ensuring phone playback and Android Auto share one single `ExoPlayer` and
 * queue state.
 *
 * Threading & lifecycle safety:
 * - Future listener executes strictly on the main looper via `ContextCompat.getMainExecutor`.
 * - Tracks [released] so a `release()` racing ahead of `MediaController` connection immediately
 *   releases the late-arriving controller without mutating state or leaking listeners.
 * - Live position ticker runs ONLY while `isPlaying == true` (zero idle battery drain).
 */
@OptIn(UnstableApi::class)
class MediaControllerBridge(
    private val context: Context,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val artAuthority: String = CoverArtContentProvider.authorityFor(context)

    @Volatile
    private var released: Boolean = false
    private var controllerFuture: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null
    private var positionTickerJob: Job? = null

    private val _isConnected = MutableStateFlow(false)
    val isConnected: StateFlow<Boolean> = _isConnected.asStateFlow()

    private val _playbackPositionMs = MutableStateFlow(0L)
    val playbackPositionMs: StateFlow<Long> = _playbackPositionMs.asStateFlow()

    private val _shuffleEnabled = MutableStateFlow(false)
    val shuffleEnabled: StateFlow<Boolean> = _shuffleEnabled.asStateFlow()

    private val _repeatMode = MutableStateFlow(Player.REPEAT_MODE_OFF)
    val repeatMode: StateFlow<Int> = _repeatMode.asStateFlow()

    private val playerListener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            val active = controller ?: return
            _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
            if (isPlaying) {
                startPositionTicker()
            } else {
                stopPositionTicker()
            }
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val active = controller ?: return
            _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
        }

        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
            _playbackPositionMs.value = newPosition.positionMs.coerceAtLeast(0L)
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            val active = controller ?: return
            _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
        }

        override fun onTimelineChanged(timeline: androidx.media3.common.Timeline, reason: Int) {
            val active = controller ?: return
            _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
        }

        override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
            _shuffleEnabled.value = shuffleModeEnabled
        }

        override fun onRepeatModeChanged(repeatMode: Int) {
            _repeatMode.value = repeatMode
        }
    }

    private val controllerListener = object : MediaController.Listener {
        override fun onDisconnected(disconnectedController: MediaController) {
            if (controller === disconnectedController) {
                disconnectedController.removeListener(playerListener)
                controller = null
                controllerFuture?.let { MediaController.releaseFuture(it) }
                controllerFuture = null
                _isConnected.value = false
                stopPositionTicker()
            }
        }
    }

    fun ensureConnected() {
        if (released) return
        val active = controller
        if (active != null && active.isConnected) return
        if (active != null && !active.isConnected) {
            active.removeListener(playerListener)
            controller = null
            controllerFuture?.let { MediaController.releaseFuture(it) }
            controllerFuture = null
            _isConnected.value = false
        }
        connect()
    }

    fun connect() {
        if (released || controllerFuture != null) return
        val token = SessionToken(
            context,
            ComponentName(context, SoulbeetMediaLibraryService::class.java),
        )
        val future = MediaController.Builder(context, token)
            .setListener(controllerListener)
            .buildAsync()
        controllerFuture = future
        future.addListener(
            {
                val bound = runCatching { future.get() }.getOrNull()
                if (bound == null) {
                    controllerFuture = null
                    return@addListener
                }
                if (released) {
                    bound.release()
                    return@addListener
                }
                controller = bound
                bound.addListener(playerListener)
                _isConnected.value = true
                _shuffleEnabled.value = bound.shuffleModeEnabled
                _repeatMode.value = bound.repeatMode
                _playbackPositionMs.value = bound.currentPosition.coerceAtLeast(0L)
                if (bound.isPlaying) {
                    startPositionTicker()
                }
            },
            ContextCompat.getMainExecutor(context),
        )
    }

    private inline fun withConnectedController(block: (MediaController) -> Unit) {
        if (released) return
        val active = controller ?: return
        if (!active.isConnected) return
        runCatching { block(active) }.onFailure { err ->
            android.util.Log.w("MediaControllerBridge", "MediaController call failed", err)
        }
    }

    val currentMediaItemIndex: Int
        get() = controller?.takeIf { !released && it.isConnected }?.currentMediaItemIndex?.coerceAtLeast(0) ?: 0

    val mediaItemCount: Int
        get() = controller?.takeIf { !released && it.isConnected }?.mediaItemCount ?: 0

    val currentPositionMs: Long
        get() = controller?.takeIf { !released && it.isConnected }?.currentPosition?.coerceAtLeast(0L) ?: 0L

    val isPlaying: Boolean
        get() = controller?.takeIf { !released && it.isConnected }?.isPlaying ?: false

    data class JamPlayableItem(
        val songId: String,
        val title: String,
        val artist: String,
        val album: String = "",
        val durationSecs: Long? = null,
        val streamUrl: String,
        val coverArtUrl: String? = null,
    )

    fun playJamQueue(
        items: List<JamPlayableItem>,
        startIndex: Int = 0,
        startPositionMs: Long = 0L,
        autoPlay: Boolean = true,
    ) = withConnectedController { active ->
        if (items.isEmpty()) {
            active.pause()
            active.clearMediaItems()
            SoulbeetMediaRepository.shared.clearActiveTrack()
            _playbackPositionMs.value = 0L
            return@withConnectedController
        }
        val safeIdx = startIndex.coerceIn(0, items.lastIndex)
        val safePos = startPositionMs.coerceAtLeast(0L)
        val mediaItems = items.map { item ->
            val jamUri = SoulbeetDataSourceFactory.jamStreamUri(item.streamUrl)
            val extras = Bundle().apply {
                putString(AutoBrowseTree.EXTRA_TRACK_ID, item.songId)
                putString(AutoBrowseTree.EXTRA_SOURCE_LABEL, "Soulbeet Jam")
                putBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false)
                putBoolean(AutoBrowseTree.EXTRA_IS_STARRED, false)
                putBoolean(AutoBrowseTree.EXTRA_IS_OFFLINE_CACHED, false)
                putInt(AutoBrowseTree.EXTRA_RATING, 0)
                if (item.album.isNotBlank()) {
                    putString(AutoBrowseTree.EXTRA_RAW_ALBUM_NAME, item.album)
                }
            }
            val metadata = MediaMetadata.Builder()
                .setTitle(item.title)
                .setArtist(item.artist)
                .setSubtitle(item.artist)
                .setAlbumTitle(item.album.ifBlank { "Soulbeet Jam" })
                .setIsBrowsable(false)
                .setIsPlayable(true)
                .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                .apply {
                    item.durationSecs?.takeIf { it > 0L }?.let { setDurationMs(it * 1_000L) }
                    item.coverArtUrl?.trim()?.takeIf { it.isNotEmpty() }?.let { raw ->
                        runCatching { Uri.parse(raw) }.getOrNull()?.let { setArtworkUri(it) }
                    }
                }
                .setExtras(extras)
                .build()
            MediaItem.Builder()
                .setMediaId(item.songId)
                .setUri(jamUri)
                .setRequestMetadata(MediaItem.RequestMetadata.Builder().setMediaUri(jamUri).build())
                .setMediaMetadata(metadata)
                .build()
        }
        active.setMediaItems(mediaItems, safeIdx, safePos)
        active.prepare()
        if (autoPlay) {
            active.play()
        } else {
            active.pause()
        }
        _playbackPositionMs.value = safePos
    }

    fun insertTrackIntoQueue(
        index: Int,
        track: FfiTrack,
        isOfflineCached: Boolean = false,
        sourceLabel: String? = null,
    ) = withConnectedController { active ->
        val safeIdx = index.coerceIn(0, active.mediaItemCount)
        val item = AutoBrowseTree.mapTrack(
            track = track,
            artAuthority = artAuthority,
            isOfflineCached = isOfflineCached,
            mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
            sourceLabel = sourceLabel,
        )
        active.addMediaItem(safeIdx, item)
    }

    fun pause() = withConnectedController { active ->
        active.pause()
    }

    fun setPlaying(playing: Boolean) = withConnectedController { active ->
        if (playing) {
            if (!active.isPlaying) {
                if (active.playbackState == Player.STATE_IDLE && active.mediaItemCount > 0) {
                    active.prepare()
                }
                active.play()
            }
        } else if (active.isPlaying) {
            active.pause()
        }
    }

    fun playTrack(
        track: FfiTrack,
        isOfflineCached: Boolean = false,
        sourceLabel: String? = null,
    ) {
        playQueue(
            tracks = listOf(track),
            startIndex = 0,
            offlineIds = if (isOfflineCached) setOf(track.id) else emptySet(),
            sourceLabel = sourceLabel,
        )
    }

    fun playQueue(
        tracks: List<FfiTrack>,
        startIndex: Int = 0,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) {
        playQueueAtPosition(
            tracks = tracks,
            startIndex = startIndex,
            startPositionMs = 0L,
            autoPlay = true,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
        )
    }

    fun playQueueAtPosition(
        tracks: List<FfiTrack>,
        startIndex: Int = 0,
        startPositionMs: Long = 0L,
        autoPlay: Boolean = true,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) = withConnectedController { active ->
        if (tracks.isEmpty()) return@withConnectedController
        val safeIdx = startIndex.coerceIn(0, tracks.lastIndex)
        val safePos = startPositionMs.coerceAtLeast(0L)
        val mediaItems = tracks.map { track ->
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
            )
        }
        active.setMediaItems(mediaItems, safeIdx, safePos)
        active.prepare()
        if (autoPlay) {
            active.play()
        } else {
            active.pause()
        }
        _playbackPositionMs.value = safePos
    }

    fun playContainer(mediaId: String, title: String? = null) = withConnectedController { active ->
        val item = MediaItem.Builder()
            .setMediaId(mediaId)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(title)
                    .setIsPlayable(true)
                    .build(),
            )
            .build()
        active.setMediaItem(item)
        active.prepare()
        active.play()
        _playbackPositionMs.value = 0L
    }

    fun togglePlayPause() = withConnectedController { active ->
        if (active.isPlaying) {
            active.pause()
        } else {
            if (active.playbackState == Player.STATE_IDLE && active.mediaItemCount > 0) {
                active.prepare()
            }
            active.play()
        }
    }

    fun skipNext() = withConnectedController { active ->
        if (active.hasNextMediaItem()) {
            active.seekToNextMediaItem()
        } else {
            active.pause()
        }
    }

    /**
     * Removes every occurrence of [trackId] from the active Media3 queue.
     * When [trackId] is currently playing, advances to the next queued item first (respecting
     * shuffle and repeat) before removing the dropped track, or pauses cleanly if it was the
     * final item in the queue.
     */
    fun removeTrackFromQueue(trackId: String) = withConnectedController { active ->
        if (trackId.isEmpty()) return@withConnectedController
        val wasCurrent = active.currentMediaItem?.let {
            AutoBrowseTree.resolveTrackId(it) == trackId
        } ?: false
        AutoBrowseTree.removeTrackFromQueue(active, trackId)
        if (wasCurrent) {
            _playbackPositionMs.value = 0L
        }
    }

    fun skipPrevious() = withConnectedController { active ->
        if (active.currentPosition > 3_000L) {
            active.seekTo(0L)
            _playbackPositionMs.value = 0L
        } else if (active.hasPreviousMediaItem()) {
            active.seekToPreviousMediaItem()
        } else {
            active.seekTo(0L)
            _playbackPositionMs.value = 0L
        }
    }

    fun seekTo(positionMs: Long) = withConnectedController { active ->
        val clamped = positionMs.coerceAtLeast(0L)
        active.seekTo(clamped)
        _playbackPositionMs.value = clamped
        val state = SoulbeetMediaRepository.shared.playbackState.value
        SoulbeetMediaRepository.shared.updatePlaybackStatus(
            isPlaying = state.isPlaying,
            isBuffering = state.isBuffering,
            positionMs = clamped,
            durationMs = state.durationMs,
        )
    }

    fun playQueueIndex(index: Int) = withConnectedController { active ->
        if (index in 0 until active.mediaItemCount) {
            active.seekTo(index, 0L)
            active.play()
            _playbackPositionMs.value = 0L
        }
    }

    /**
     * Removes a single item from the active Media3 queue by its queue index.
     * When removing the currently playing item, advances cleanly to the next item if one exists.
     */
    fun removeQueueItemAt(index: Int) = withConnectedController { active ->
        if (index !in 0 until active.mediaItemCount) return@withConnectedController
        val curIdx = active.currentMediaItemIndex
        if (index == curIdx) {
            val nextIdx = active.nextMediaItemIndex
            val wasPlaying = active.playWhenReady || active.isPlaying
            if (active.mediaItemCount > 1 && nextIdx != C.INDEX_UNSET && nextIdx != curIdx) {
                active.seekToNextMediaItem()
                active.removeMediaItem(curIdx)
                if (wasPlaying) {
                    if (active.playbackState == Player.STATE_IDLE) {
                        active.prepare()
                    }
                    active.play()
                }
            } else if (active.mediaItemCount > 1) {
                active.removeMediaItem(curIdx)
                if (wasPlaying) {
                    if (active.playbackState == Player.STATE_IDLE) {
                        active.prepare()
                    }
                    active.play()
                }
            } else {
                active.pause()
                active.removeMediaItem(curIdx)
                SoulbeetMediaRepository.shared.clearActiveTrack()
            }
            _playbackPositionMs.value = 0L
        } else {
            active.removeMediaItem(index)
        }
    }

    /**
     * Reorders a single item in the active Media3 queue from [fromIndex] to [toIndex].
     */
    fun moveQueueItem(fromIndex: Int, toIndex: Int) = withConnectedController { active ->
        if (fromIndex !in 0 until active.mediaItemCount) return@withConnectedController
        if (toIndex !in 0 until active.mediaItemCount) return@withConnectedController
        if (fromIndex == toIndex) return@withConnectedController
        active.moveMediaItem(fromIndex, toIndex)
    }

    /**
     * Returns all track IDs currently in the active queue in playback order.
     */
    fun getQueueTrackIds(): List<String> {
        if (released) return emptyList()
        val active = controller?.takeIf { it.isConnected } ?: return emptyList()
        val count = active.mediaItemCount
        if (count <= 0) return emptyList()
        return buildList(count) {
            for (i in 0 until count) {
                val id = AutoBrowseTree.resolveTrackId(active.getMediaItemAt(i))
                if (id.isNotBlank()) add(id)
            }
        }
    }

    /**
     * Appends [tracks] (deduplicated against the existing queue) to the end of the active queue
     * so playback continues seamlessly without interrupting the current track.
     */
    fun appendTracksToQueue(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ): Int {
        if (released || tracks.isEmpty()) return 0
        val active = controller?.takeIf { it.isConnected } ?: return 0
        val existingIds = HashSet<String>(active.mediaItemCount)
        for (i in 0 until active.mediaItemCount) {
            val id = AutoBrowseTree.resolveTrackId(active.getMediaItemAt(i))
            if (id.isNotBlank()) existingIds.add(id)
        }
        return appendDeduplicatedMediaItems(
            active = active,
            tracks = tracks,
            existingIds = existingIds,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
        )
    }

    private fun appendDeduplicatedMediaItems(
        active: MediaController,
        tracks: List<FfiTrack>,
        existingIds: MutableSet<String>,
        offlineIds: Set<String>,
        sourceLabel: String?,
    ): Int {
        val itemsToAppend = tracks.mapNotNull { track ->
            if (track.id.isBlank() || !existingIds.add(track.id)) {
                null
            } else {
                AutoBrowseTree.mapTrack(
                    track = track,
                    artAuthority = artAuthority,
                    isOfflineCached = offlineIds.contains(track.id),
                    mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                    sourceLabel = sourceLabel,
                )
            }
        }
        if (itemsToAppend.isNotEmpty()) {
            active.addMediaItems(itemsToAppend)
        }
        return itemsToAppend.size
    }

    /**
     * Returns the track IDs strictly after [currentMediaItemIndex] in the active queue.
     */
    fun getRemainingQueueTrackIds(): List<String> {
        if (released) return emptyList()
        val active = controller?.takeIf { it.isConnected } ?: return emptyList()
        val curIdx = active.currentMediaItemIndex.coerceAtLeast(0)
        val count = active.mediaItemCount
        if (curIdx + 1 >= count) return emptyList()
        return buildList(count - curIdx - 1) {
            for (i in (curIdx + 1) until count) {
                val id = AutoBrowseTree.resolveTrackId(active.getMediaItemAt(i))
                if (id.isNotBlank()) add(id)
            }
        }
    }

    /**
     * Prunes upcoming items in [removeSongIds] after `currentMediaItemIndex` and appends
     * [replacementTracks] (skipping any IDs already queued or pruned).
     */
    fun refineUpcomingQueue(
        removeSongIds: Set<String>,
        replacementTracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) = withConnectedController { active ->
        val curIdx = active.currentMediaItemIndex.coerceAtLeast(0)
        if (removeSongIds.isNotEmpty()) {
            for (i in (active.mediaItemCount - 1) downTo (curIdx + 1)) {
                val id = AutoBrowseTree.resolveTrackId(active.getMediaItemAt(i))
                if (id in removeSongIds) {
                    active.removeMediaItem(i)
                }
            }
        }

        if (replacementTracks.isEmpty()) return@withConnectedController

        val existingIds = HashSet<String>(active.mediaItemCount + removeSongIds.size)
        existingIds.addAll(removeSongIds)
        for (i in 0 until active.mediaItemCount) {
            val id = AutoBrowseTree.resolveTrackId(active.getMediaItemAt(i))
            if (id.isNotBlank()) existingIds.add(id)
        }

        appendDeduplicatedMediaItems(
            active = active,
            tracks = replacementTracks,
            existingIds = existingIds,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
        )
    }

    /**
     * Stops playback and clears all queued items cleanly.
     */
    fun clearQueue() {
        stopAndClear()
        withConnectedController { active ->
            active.sendCustomCommand(
                SessionCommand(SoulbeetMediaLibraryService.ACTION_CLEAR_PERSISTED_SESSION, Bundle.EMPTY),
                Bundle.EMPTY,
            )
        }
        SoulbeetMediaRepository.shared.clearActiveTrack()
    }

    fun persistSessionNow() = withConnectedController { active ->
        active.sendCustomCommand(
            SessionCommand(SoulbeetMediaLibraryService.ACTION_PERSIST_SESSION, Bundle.EMPTY),
            Bundle.EMPTY,
        )
    }

    suspend fun persistSessionNowAndAwait(): Boolean {
        val active = controller?.takeIf { !released && it.isConnected } ?: return false
        val future = active.sendCustomCommand(
            SessionCommand(SoulbeetMediaLibraryService.ACTION_PERSIST_SESSION, Bundle.EMPTY),
            Bundle.EMPTY,
        )
        return runCatching {
            future.await().resultCode == SessionResult.RESULT_SUCCESS
        }.getOrDefault(false)
    }

    suspend fun applyRestoredSession(force: Boolean = true): Boolean {
        val active = controller?.takeIf { !released && it.isConnected } ?: return false
        val args = Bundle().apply {
            putBoolean(SoulbeetMediaLibraryService.EXTRA_FORCE_RESTORE, force)
        }
        val future = active.sendCustomCommand(
            SessionCommand(SoulbeetMediaLibraryService.ACTION_APPLY_RESTORED_SESSION, Bundle.EMPTY),
            args,
        )
        return runCatching {
            future.await().resultCode == SessionResult.RESULT_SUCCESS
        }.getOrDefault(false)
    }

    fun toggleShuffle() = withConnectedController { active ->
        val next = !active.shuffleModeEnabled
        active.shuffleModeEnabled = next
        _shuffleEnabled.value = next
    }

    fun cycleRepeatMode() = withConnectedController { active ->
        val next = when (active.repeatMode) {
            Player.REPEAT_MODE_OFF -> Player.REPEAT_MODE_ALL
            Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ONE
            else -> Player.REPEAT_MODE_OFF
        }
        active.repeatMode = next
        _repeatMode.value = next
    }

    fun stopAndClear() {
        stopPositionTicker()
        withConnectedController { active ->
            active.stop()
            active.clearMediaItems()
        }
        _playbackPositionMs.value = 0L
    }

    fun setPreferredAudioDevice(deviceId: Int?) = withConnectedController { active ->
        val args = Bundle().apply {
            putInt(SoulbeetMediaLibraryService.EXTRA_AUDIO_DEVICE_ID, deviceId ?: -1)
        }
        active.sendCustomCommand(
            SessionCommand(SoulbeetMediaLibraryService.ACTION_SET_PREFERRED_AUDIO_DEVICE, Bundle.EMPTY),
            args,
        )
    }

    fun sendCustomAction(action: String): ListenableFuture<SessionResult>? {
        val active = controller ?: return null
        return active.sendCustomCommand(SessionCommand(action, Bundle.EMPTY), Bundle.EMPTY)
    }

    /**
     * Dispatches a MediaSession custom action and suspends until [SessionResult] completes.
     * Returns `true` if the session handled the command with `RESULT_SUCCESS`, or `false` if no
     * controller is connected or the command returned an error.
     */
    suspend fun sendCustomActionAndAwait(action: String): Boolean {
        val future = sendCustomAction(action) ?: return false
        return runCatching {
            future.await().resultCode == SessionResult.RESULT_SUCCESS
        }.getOrDefault(false)
    }

    fun release() {
        released = true
        stopPositionTicker()
        controller?.removeListener(playerListener)
        controller = null
        controllerFuture?.let { MediaController.releaseFuture(it) }
        controllerFuture = null
        _isConnected.value = false
        scope.cancel()
    }

    private fun startPositionTicker() {
        if (positionTickerJob?.isActive == true) return
        positionTickerJob = scope.launch {
            while (isActive) {
                val active = controller ?: break
                if (!active.isPlaying) break
                _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
                delay(POSITION_TICK_MS)
            }
        }
    }

    private fun stopPositionTicker() {
        positionTickerJob?.cancel()
        positionTickerJob = null
    }

    companion object {
        private const val POSITION_TICK_MS: Long = 250L
    }
}
