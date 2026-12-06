package org.soulbeet.app

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState

class PendingAcquireReconcileTest {

    private fun sampleTrack(
        id: String = "song-1",
        title: String = "Midnight City",
        artist: String = "M83",
    ): FfiTrack = FfiTrack(
        id = id,
        title = title,
        artistId = "ar-1",
        artistName = artist,
        albumId = "al-1",
        albumName = "Hurry Up, We're Dreaming",
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 243L,
        year = 2011L,
        genre = "Synthpop",
        bitRate = 320L,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 25_000_000L,
        coverArtId = "cov-1",
        path = "/music/song-1.flac",
        starred = false,
        userRating = 0L,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        updatedAt = 1_700_000_000L,
    )

    private fun sampleTransferItem(
        id: String = "req-1",
        item: String = "item-1",
        batchId: String? = null,
        title: String = "Midnight City",
        artist: String = "M83",
        state: FfiTransferState = FfiTransferState.DOWNLOADING,
        isActive: Boolean = state == FfiTransferState.QUEUED ||
            state == FfiTransferState.DOWNLOADING ||
            state == FfiTransferState.ORGANIZING,
        needsAttention: Boolean = state == FfiTransferState.NEEDS_MATCH,
    ): FfiTransferItem = FfiTransferItem(
        id = id,
        item = item,
        source = "mornye",
        backend = "slskd",
        batchId = batchId,
        batchLabel = null,
        title = title,
        artist = artist,
        state = state,
        statusLabel = state.name,
        progress = if (state == FfiTransferState.IN_LIBRARY) 100.0 else 42.0,
        speedBps = 0.0,
        sizeBytes = 1000uL,
        transferredBytes = 420uL,
        error = null,
        skipReason = null,
        candidateCount = null,
        canRetry = false,
        canCancel = isActive,
        canDiscard = !isActive,
        needsAttention = needsAttention,
        isActive = isActive,
    )

    @Test
    fun `flips queued entry straight to InLibrary when already in local library`() = runTest {
        val track = sampleTrack(id = "song-99", artist = "M83", title = "Midnight City")
        val queued = RemoteAcquireUiState.Queued(
            requestId = "req-1",
            stageLabel = "QUEUED",
            title = "Midnight City",
            artist = "M83",
            isDownloading = false,
            queuedAtMs = 1_000L,
        )
        val state = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k1" to queued),
                libraryTracks = listOf(track),
            ),
        )
        val settled = mutableListOf<String>()
        var refreshCalls = 0

        val didSync = reconcilePendingAcquiresState(
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = {
                refreshCalls++
                true
            },
            onAcquireSettled = { settled.add(it) },
            nowMs = 5_000L,
        )

        assertFalse(didSync)
        assertEquals(0, refreshCalls)
        assertEquals(RemoteAcquireUiState.InLibrary("song-99"), state.value.acquireStates["k1"])
        assertEquals(track, state.value.ownedRemoteTracks["k1"])
        assertTrue(state.value.pendingAcquireItems.isEmpty())
        assertEquals(listOf("req-1"), settled)
    }

    @Test
    fun `leaves young queued entry untouched before 25s search grace window`() = runTest {
        val queued = RemoteAcquireUiState.Queued(
            requestId = "req-1",
            stageLabel = "QUEUED",
            title = "Wait",
            artist = "M83",
            queuedAtMs = 10_000L,
        )
        val state = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k1" to queued),
                transferSnapshot = FfiTransferSnapshot(
                    connected = true,
                    items = emptyList(),
                    groups = emptyList(),
                    activeCount = 0u,
                    needsAttentionCount = 0u,
                ),
            ),
        )
        val settled = mutableListOf<String>()
        var refreshCalls = 0

        val didSync = reconcilePendingAcquiresState(
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = {
                refreshCalls++
                true
            },
            onAcquireSettled = { settled.add(it) },
            nowMs = 25_000L,
        )

        assertFalse(didSync)
        assertEquals(0, refreshCalls)
        assertEquals(queued, state.value.acquireStates["k1"])
        assertTrue(settled.isEmpty())
    }

    @Test
    fun `refreshes library after 25s with no active transfer and flips newly synced track to InLibrary`() = runTest {
        val track = sampleTrack(id = "song-42", artist = "Masami", title = "Acid Rain")
        val queued = RemoteAcquireUiState.Queued(
            requestId = "req-42",
            stageLabel = "SEARCHING",
            title = "Acid Rain",
            artist = "Masami",
            queuedAtMs = 1_000L,
        )
        val state = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k42" to queued),
                transferSnapshot = FfiTransferSnapshot(
                    connected = true,
                    items = emptyList(),
                    groups = emptyList(),
                    activeCount = 0u,
                    needsAttentionCount = 0u,
                ),
            ),
        )
        val settled = mutableListOf<String>()
        var refreshCalls = 0

        val didSync = reconcilePendingAcquiresState(
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = {
                refreshCalls++
                state.update { it.copy(libraryTracks = listOf(track)) }
                true
            },
            onAcquireSettled = { settled.add(it) },
            nowMs = 30_000L,
        )

        assertTrue(didSync)
        assertEquals(1, refreshCalls)
        assertEquals(RemoteAcquireUiState.InLibrary("song-42"), state.value.acquireStates["k42"])
        assertEquals(track, state.value.ownedRemoteTracks["k42"])
        assertTrue(state.value.pendingAcquireItems.isEmpty())
        assertEquals(listOf("req-42"), settled)
    }

    @Test
    fun `keeps queued entry when transferSnapshot has matching active transfer by requestId or artist title`() = runTest {
        val byId = RemoteAcquireUiState.Queued(
            requestId = "req-active",
            stageLabel = "DOWNLOADING",
            title = "Different Parsed Title",
            artist = "Different Artist",
            isDownloading = true,
            queuedAtMs = 1_000L,
        )
        val byName = RemoteAcquireUiState.Queued(
            requestId = "req-other",
            stageLabel = "QUEUED",
            title = "Midnight City",
            artist = "M83",
            isDownloading = false,
            queuedAtMs = 1_000L,
        )
        val snapshot = FfiTransferSnapshot(
            connected = true,
            items = listOf(
                sampleTransferItem(
                    id = "req-active",
                    title = "Parsed File",
                    artist = "Unknown",
                    state = FfiTransferState.DOWNLOADING,
                ),
                sampleTransferItem(
                    id = "srv-2",
                    title = "midnight  city",
                    artist = " m83 ",
                    state = FfiTransferState.QUEUED,
                ),
            ),
            groups = emptyList(),
            activeCount = 2u,
            needsAttentionCount = 0u,
        )
        val state = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k1" to byId, "k2" to byName),
                transferSnapshot = snapshot,
            ),
        )
        val settled = mutableListOf<String>()
        var refreshCalls = 0

        val didSync = reconcilePendingAcquiresState(
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = {
                refreshCalls++
                true
            },
            onAcquireSettled = { settled.add(it) },
            nowMs = 120_000L,
        )

        assertFalse(didSync)
        assertEquals(0, refreshCalls)
        assertEquals(byId, state.value.acquireStates["k1"])
        assertEquals(byName, state.value.acquireStates["k2"])
        assertTrue(settled.isEmpty())
    }

    @Test
    fun `clears stale queued entry after 60s when zero active server transfers and not in library`() = runTest {
        val stale = RemoteAcquireUiState.Queued(
            requestId = "req-stale",
            stageLabel = "SEARCHING",
            title = "Ghost Track",
            artist = "Ghost Artist",
            queuedAtMs = 1_000L,
        )
        val state = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k-stale" to stale),
                transferSnapshot = FfiTransferSnapshot(
                    connected = true,
                    items = emptyList(),
                    groups = emptyList(),
                    activeCount = 0u,
                    needsAttentionCount = 0u,
                ),
            ),
        )
        val settled = mutableListOf<String>()
        var refreshCalls = 0

        val didSync = reconcilePendingAcquiresState(
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = {
                refreshCalls++
                true
            },
            onAcquireSettled = { settled.add(it) },
            nowMs = 65_000L,
        )

        assertTrue(didSync)
        assertEquals(1, refreshCalls)
        assertNull(state.value.acquireStates["k-stale"])
        assertTrue(state.value.pendingAcquireItems.isEmpty())
        assertEquals(listOf("req-stale"), settled)
    }

    @Test
    fun `does not clear queued entry after 60s if transferSnapshot is null or server has active transfers`() = runTest {
        val queued = RemoteAcquireUiState.Queued(
            requestId = "req-1",
            stageLabel = "QUEUED",
            title = "Track A",
            artist = "Artist A",
            queuedAtMs = 1_000L,
        )

        val offlineState = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k1" to queued),
                transferSnapshot = null,
            ),
        )
        reconcilePendingAcquiresState(
            readState = { offlineState.value },
            updateState = { transform -> offlineState.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = { false },
            onAcquireSettled = {},
            nowMs = 120_000L,
        )
        assertEquals(queued, offlineState.value.acquireStates["k1"])

        val busyServerState = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k1" to queued),
                transferSnapshot = FfiTransferSnapshot(
                    connected = true,
                    items = listOf(
                        sampleTransferItem(
                            id = "other-req",
                            title = "Unrelated",
                            artist = "Other",
                            state = FfiTransferState.DOWNLOADING,
                        ),
                    ),
                    groups = listOf(
                        FfiTransferGroup(
                            groupId = "g-1",
                            batchId = null,
                            label = "Other",
                            items = listOf(
                                sampleTransferItem(
                                    id = "other-req",
                                    title = "Unrelated",
                                    artist = "Other",
                                    state = FfiTransferState.DOWNLOADING,
                                ),
                            ),
                            progress = 50.0,
                            activeCount = 1u,
                            needsAttentionCount = 0u,
                            completedCount = 0u,
                            totalCount = 1u,
                            canPickMatch = false,
                            matchItemKey = null,
                            statusLabel = "DOWNLOADING",
                        ),
                    ),
                    activeCount = 1u,
                    needsAttentionCount = 0u,
                ),
            ),
        )
        reconcilePendingAcquiresState(
            readState = { busyServerState.value },
            updateState = { transform -> busyServerState.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = { true },
            onAcquireSettled = {},
            nowMs = 120_000L,
        )
        assertEquals(queued, busyServerState.value.acquireStates["k1"])
    }

    @Test
    fun `syncs and flips to InLibrary immediately even under 25s when transferSnapshot reports IN_LIBRARY`() = runTest {
        val track = sampleTrack(id = "song-fast", artist = "M83", title = "Outro")
        val queued = RemoteAcquireUiState.Queued(
            requestId = "req-fast",
            stageLabel = "DOWNLOADING",
            title = "Outro",
            artist = "M83",
            isDownloading = true,
            queuedAtMs = 10_000L,
        )
        val state = MutableStateFlow(
            AppUiState(
                acquireStates = mapOf("k-fast" to queued),
                transferSnapshot = FfiTransferSnapshot(
                    connected = true,
                    items = listOf(
                        sampleTransferItem(
                            id = "req-fast",
                            title = "Outro",
                            artist = "M83",
                            state = FfiTransferState.IN_LIBRARY,
                            isActive = false,
                        ),
                    ),
                    groups = emptyList(),
                    activeCount = 0u,
                    needsAttentionCount = 0u,
                ),
            ),
        )
        val settled = mutableListOf<String>()

        val didSync = reconcilePendingAcquiresState(
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            searchLocalTracks = { _, _ -> emptyList() },
            refreshLibrary = {
                state.update { it.copy(libraryTracks = listOf(track)) }
                true
            },
            onAcquireSettled = { settled.add(it) },
            nowMs = 15_000L,
        )

        assertTrue(didSync)
        assertEquals(RemoteAcquireUiState.InLibrary("song-fast"), state.value.acquireStates["k-fast"])
        assertEquals(listOf("req-fast"), settled)
    }
}
