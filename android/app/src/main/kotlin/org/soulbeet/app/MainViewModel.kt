package org.soulbeet.app

import android.app.Application
import android.content.Context
import android.content.Intent
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import androidx.core.content.FileProvider
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.common.Player
import androidx.work.Constraints
import androidx.work.Data
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.WebSocket
import org.soulbeet.app.data.AcquireAndPlayOutcome
import org.soulbeet.app.data.AcquireCandidateGroup
import org.soulbeet.app.data.AcquireWsEvent
import java.util.concurrent.ConcurrentHashMap
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.AppUpdateInfo
import org.soulbeet.app.data.CoarseLocationProvider
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.JamClientMessage
import org.soulbeet.app.data.JamPlaybackAction
import org.soulbeet.app.data.JamPlaybackStateUi
import org.soulbeet.app.data.JamQueueItemInputUi
import org.soulbeet.app.data.JamRoomUi
import org.soulbeet.app.data.JamServerEvent
import org.soulbeet.app.data.JamSummaryUi
import org.soulbeet.app.data.JamWsListener
import org.soulbeet.app.data.MornyeAcquireBackend
import org.soulbeet.app.data.MornyeAcquireBatchRequest
import org.soulbeet.app.data.MornyeAcquireQuality
import org.soulbeet.app.data.MornyeAcquireTrackInput
import org.soulbeet.app.data.MornyeProviderInfo
import org.soulbeet.app.data.MornyeResolveResponse
import org.soulbeet.app.data.MornyeResolvedTrack
import org.soulbeet.app.data.MornyeSearchAlbum
import org.soulbeet.app.data.MornyeSearchPlaylist
import org.soulbeet.app.data.MornyeSearchResponse
import org.soulbeet.app.data.MornyeSearchTrack
import org.soulbeet.app.data.MornyeSourcesResponse
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.data.PendingDropUndoController
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.PlaybackFeedbackSignal
import org.soulbeet.app.data.PlaybackQueueTrackDto
import org.soulbeet.app.data.SeedRadioResponseUi
import org.soulbeet.app.data.SeedRadioTrackUi
import org.soulbeet.app.data.ShareController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.TrackLyricsData
import org.soulbeet.app.data.UserCultureProfileUi
import org.soulbeet.app.data.parseAudioQualityProfile
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxSummary
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareHistoryEntry
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.TransferEventListener
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.OfflineSyncWorker
import org.soulbeet.media.PersistedSessionSyncPayload
import org.soulbeet.media.PlaybackSessionStore
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler
import java.io.File
import java.lang.ref.WeakReference
import java.security.MessageDigest
import java.security.SecureRandom
import java.time.LocalTime
import java.util.Base64
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.roundToInt

enum class AppTab(val label: String) {
    HOME("Home"),
    DISCOVER("Discover"),
    SEARCH("Search"),
    LIBRARY("Library"),
}

enum class SearchFilter(val label: String) {
    ALL("All"),
    TRACKS("Tracks"),
    ALBUMS("Albums"),
    PLAYLISTS("Playlists"),
    ARTISTS("Artists"),
}

data class MornyeDownloadOptionsUi(
    val title: String,
    val tracks: List<MornyeAcquireTrackInput>,
    val defaultCreatePlaylist: Boolean,
    val suggestedPlaylistName: String,
)

enum class LibraryCategory(val label: String) {
    PLAYLISTS("Playlists"),
    TRACKS("Tracks"),
    ARTISTS("Artists"),
    ALBUMS("Albums"),
    STARRED("Starred"),
    DISCOVERY("Discovery"),
    OFFLINE("Cached"),
}

data class QuickResumeItem(
    val id: String,
    val title: String,
    val subtitle: String,
    val coverArtId: String?,
    val isOfflineReady: Boolean,
    val containerMediaId: String,
    val isPlaylist: Boolean = false,
    val playlistSlug: String? = null,
    val playlistKind: String? = null,
)

data class TriageCardItem(
    val discovery: FfiDiscoveryTrack,
    val track: FfiTrack?,
    val isOfflineCached: Boolean,
)

enum class ContainerKind {
    USER_PLAYLIST,
    SMART_PLAYLIST,
    ALBUM,
    ARTIST,
}

data class UiNotice(
    val message: String,
    val isError: Boolean = false,
)

enum class AudioOutputKind {
    SPEAKER,
    BLUETOOTH,
    WIRED,
    USB,
    OTHER,
}

data class AudioOutputDeviceUi(
    val id: Int,
    val name: String,
    val typeLabel: String,
    val kind: AudioOutputKind,
)

data class PinDownloadProgress(
    val completed: Int = 0,
    val total: Int = 0,
) {
    /**
     * Determinate progress fraction in `[0.08f, 1f]` when [total] > 0, or `null` when
     * resolving missing tracks (indeterminate spinner).
     */
    val fraction: Float?
        get() = if (total > 0) (completed.toFloat() / total.toFloat()).coerceIn(0.08f, 1f) else null
}

/**
 * Returns `true` only when [playlist] is a static user-created playlist owned by [username]
 * (or when owner/username is blank so legacy unattributed records remain editable).
 */
internal fun isOwnedStaticUserPlaylist(playlist: FfiPlaylist, username: String): Boolean {
    if (playlist.kind != "user" || playlist.isSmart) return false
    val owner = playlist.owner?.trim().orEmpty()
    val currentUser = username.trim()
    return owner.isEmpty() || currentUser.isEmpty() || owner.equals(currentUser, ignoreCase = true)
}

data class ContainerDetailUi(
    val id: String,
    val kind: ContainerKind,
    val title: String,
    val subtitle: String,
    val comment: String? = null,
    val coverArtId: String?,
    val pinTarget: FfiPinTarget?,
    val isPinned: Boolean,
    val tracks: List<FfiTrack>,
    val slug: String? = null,
    val playlistKind: String? = null,
) {
    val isStaticUserPlaylist: Boolean get() = kind == ContainerKind.USER_PLAYLIST
    val isSmartOrSystemPlaylist: Boolean get() = kind == ContainerKind.SMART_PLAYLIST
}

data class MixDetailUi(
    val mix: ContextualMixUi,
    val tracks: List<FfiTrack> = emptyList(),
    val isLoading: Boolean = true,
    val error: String? = null,
)

data class RemoteAlbumDetailUi(
    val album: FfiOnlineAlbumMatch,
    val tracks: List<FfiOnlineTrackMatch> = emptyList(),
    val isLoading: Boolean = true,
    val error: String? = null,
    val isDownloading: Boolean = false,
    val downloadMessage: String? = null,
    val downloadIsError: Boolean = false,
    val returnToArtist: FfiOnlineArtistMatch? = null,
)

data class RemoteArtistDetailUi(
    val artist: FfiOnlineArtistMatch,
    val detail: FfiRemoteArtistDetail? = null,
    val isLoading: Boolean = true,
    val error: String? = null,
)

sealed interface ShareTarget {
    data class Track(
        val songId: String,
        val title: String,
        val artist: String,
        val album: String?,
    ) : ShareTarget

    data class Album(
        val albumId: String,
        val title: String,
        val artist: String?,
        val trackCount: Int,
    ) : ShareTarget
}

data class ShareSheetUiState(
    val target: ShareTarget,
    val recipients: List<FfiShareRecipient> = emptyList(),
    val selectedRecipientIds: Set<String> = emptySet(),
    val isLoadingRecipients: Boolean = true,
    val recipientsError: String? = null,
    val shareableTrackCount: Int? = null,
    val unshareableTrackCount: Int = 0,
    val blockedReason: String? = null,
    val blockedMessage: String? = null,
    val isSubmitting: Boolean = false,
    val submitError: String? = null,
    val result: FfiShareTracksResponse? = null,
)

data class ShareHistoryUiState(
    val isOpen: Boolean = false,
    val direction: FfiShareDirection = FfiShareDirection.ALL,
    val entries: List<FfiShareHistoryEntry> = emptyList(),
    val isLoading: Boolean = false,
    val error: String? = null,
)

data class MatchPickerUiState(
    val groupId: String,
    val itemKey: String,
    val loading: Boolean = false,
    val choices: FfiMatchChoices? = null,
    val error: String? = null,
    val submitting: Boolean = false,
)

sealed interface RemoteAcquireUiState {
    data object Queuing : RemoteAcquireUiState

    data class Queued(
        val requestId: String,
        val stageLabel: String,
        val title: String,
        val artist: String,
        val isDownloading: Boolean = false,
        val queuedAtMs: Long = System.currentTimeMillis(),
    ) : RemoteAcquireUiState

    data class NeedsChoice(
        val requestId: String,
        val title: String,
        val artist: String,
        val searchId: String,
        val bestScore: Double,
        val threshold: Double,
        val candidates: List<AcquireCandidateGroup>,
    ) : RemoteAcquireUiState

    data class InLibrary(
        val songId: String,
    ) : RemoteAcquireUiState
}

data class ActiveSourceChoiceUi(
    val trackKey: String,
    val title: String,
    val artist: String,
    val requestId: String,
    val searchId: String,
    val bestScore: Double,
    val threshold: Double,
    val candidates: List<AcquireCandidateGroup>,
    val isSubmitting: Boolean = false,
    val error: String? = null,
)

private data class AcquireTrackingEntry(
    val requestId: String,
    val trackKey: String,
    val title: String,
    val artist: String,
    val queuedAtMs: Long = System.currentTimeMillis(),
)

data class AppUiState(
    val isBooting: Boolean = true,
    val config: PersistedAppConfig = PersistedAppConfig(),
    val liveWeatherLocationEnabled: Boolean = false,
    val isConnecting: Boolean = false,
    val connectError: String? = null,
    val ssoProvider: String? = null,
    val selectedTab: AppTab = AppTab.HOME,
    val playback: MediaPlaybackUiState = MediaPlaybackUiState(),
    val livePositionMs: Long = 0L,
    val shuffleEnabled: Boolean = false,
    val repeatMode: Int = 0,
    val autoContinueEnabled: Boolean = true,
    val currentTrackDetails: FfiTrack? = null,
    val currentDiscoveryInfo: FfiDiscoveryTrack? = null,
    val queueTracks: List<FfiTrack> = emptyList(),
    // Home & Discover
    val quickResume: List<QuickResumeItem> = emptyList(),
    val contextualMixes: List<ContextualMixUi> = emptyList(),
    val cultureProfile: UserCultureProfileUi? = null,
    val steeringInFlight: Boolean = false,
    val triageDeck: List<TriageCardItem> = emptyList(),
    val inFlightTriageIds: Set<String> = emptySet(),
    val recentTracks: List<FfiTrack> = emptyList(),
    // Search
    val searchQuery: String = "",
    val searchFilter: SearchFilter = SearchFilter.ALL,
    val searchResults: FfiSearchResults? = null,
    val isSearching: Boolean = false,
    val isSearchingRemote: Boolean = false,
    val remoteSearchError: String? = null,
    val acquireStates: Map<String, RemoteAcquireUiState> = emptyMap(),
    val ownedRemoteTracks: Map<String, FfiTrack> = emptyMap(),
    val activeSourceChoice: ActiveSourceChoiceUi? = null,
    // Mornye multi-provider search, link resolution & batch acquire
    val mornyeSources: MornyeSourcesResponse? = null,
    val selectedMornyeProviders: Set<String> = emptySet(),
    val mornyeSearchResults: MornyeSearchResponse? = null,
    val isSearchingMornye: Boolean = false,
    val mornyeSearchError: String? = null,
    val isResolvingMornyeUrl: Boolean = false,
    val mornyeResolveSheetOpen: Boolean = false,
    val mornyeResolveTitleHint: String? = null,
    val mornyeResolveError: String? = null,
    val mornyeResolvedPreview: MornyeResolveResponse? = null,
    val mornyeDownloadOptions: MornyeDownloadOptionsUi? = null,
    val isSubmittingMornyeBatch: Boolean = false,
    val mornyeBatchError: String? = null,
    // Library
    val libraryCategory: LibraryCategory = LibraryCategory.PLAYLISTS,
    val playlists: List<FfiPlaylist> = emptyList(),
    val artists: List<FfiArtist> = emptyList(),
    val albums: List<FfiAlbum> = emptyList(),
    val libraryTracks: List<FfiTrack> = emptyList(),
    val libraryTracksTotal: Long = 0L,
    val libraryTracksNextOffset: Int = 0,
    val libraryTracksHasMore: Boolean = false,
    val libraryTracksLoading: Boolean = false,
    val libraryTracksError: String? = null,
    val libraryTrackSort: FfiTrackSort = FfiTrackSort.TITLE,
    val libraryTrackSortAsc: Boolean = true,
    val libraryTrackQuery: String = "",
    val libraryPlaylistQuery: String = "",
    val libraryAlbumQuery: String = "",
    val libraryArtistQuery: String = "",
    val starredTracks: List<FfiTrack> = emptyList(),
    val discoveryTracks: List<FfiDiscoveryTrack> = emptyList(),
    val offlineTrackIds: Set<String> = emptySet(),
    val offlineTracks: List<FfiTrack> = emptyList(),
    val pinnedTargets: List<FfiPinState> = emptyList(),
    val pinningTargets: Map<FfiPinTarget, PinDownloadProgress> = emptyMap(),
    val unpinningTargets: Set<FfiPinTarget> = emptySet(),
    val cacheStats: FfiCacheStats? = null,
    val outboxSummary: FfiOutboxSummary? = null,
    val isSyncing: Boolean = false,
    // Overlays & Sheets
    val showNowPlayingSheet: Boolean = false,
    val showLyricsPanel: Boolean = false,
    val lyricsData: TrackLyricsData? = null,
    val isFetchingLyrics: Boolean = false,
    val lyricsFetched: Boolean = false,
    val lyricsError: String? = null,
    val showQueueSheet: Boolean = false,
    val showConnectSheet: Boolean = false,
    val connectState: FfiConnectState? = null,
    val showJamSheet: Boolean = false,
    val activeJams: List<JamSummaryUi> = emptyList(),
    val jamRoom: JamRoomUi? = null,
    val jamListeningLocally: Boolean = false,
    val jamLoading: Boolean = false,
    val jamError: String? = null,
    val showSettingsSheet: Boolean = false,
    val audioOutputs: List<AudioOutputDeviceUi> = emptyList(),
    val selectedAudioOutputId: Int? = null,
    val showTransfersSheet: Boolean = false,
    val transferSnapshot: FfiTransferSnapshot? = null,
    val matchPickerState: MatchPickerUiState? = null,
    val showChangePasswordDialog: Boolean = false,
    val passwordChangeInFlight: Boolean = false,
    val passwordChangeError: String? = null,
    val showCultureEditor: Boolean = false,
    val selectedContainer: ContainerDetailUi? = null,
    val selectedMixDetail: MixDetailUi? = null,
    val addToPlaylistTrack: FfiTrack? = null,
    val playlistMutationInFlight: Boolean = false,
    val deletingPlaylistId: String? = null,
    val remoteAlbumDetail: RemoteAlbumDetailUi? = null,
    val remoteArtistDetail: RemoteArtistDetailUi? = null,
    val guardSheetPreview: DeleteGuardPreviewUi? = null,
    val albumGuardSheetPreview: AlbumDeleteGuardPreviewUi? = null,
    val albumDeleteInFlight: Boolean = false,
    val isLoadingGuard: Boolean = false,
    val pendingDrop: PendingDropAction? = null,
    val shareSheet: ShareSheetUiState? = null,
    val shareHistory: ShareHistoryUiState = ShareHistoryUiState(),
    val acceptShares: Boolean? = null,
    val acceptSharesLoading: Boolean = false,
    val acceptSharesSaving: Boolean = false,
    val acceptSharesError: String? = null,
    val availableUpdate: AppUpdateInfo? = null,
    val updateChecking: Boolean = false,
    val updateDownloading: Boolean = false,
    val updateDownloadProgress: Float? = null,
    val updateDownloadStatus: String? = null,
    val updateError: String? = null,
    val notice: UiNotice? = null,
) {
    val snackbarMessage: String? get() = notice?.message
    val pendingAcquireItems: List<RemoteAcquireUiState>
        get() {
            val activeSnapshotKeys = transferSnapshot?.groups
                ?.flatMap { it.items }
                ?.filter {
                    it.state != FfiTransferState.IN_LIBRARY &&
                        it.state != FfiTransferState.CANCELLED
                }
                ?.mapTo(HashSet()) {
                    normalizeAcquireLookupKey(it.artist, it.title)
                }
                .orEmpty()
            return acquireStates.values.filter { state ->
                when (state) {
                    is RemoteAcquireUiState.Queued -> {
                        val lookupKey = normalizeAcquireLookupKey(state.artist, state.title)
                        !state.isDownloading || lookupKey !in activeSnapshotKeys
                    }
                    is RemoteAcquireUiState.NeedsChoice -> true
                    RemoteAcquireUiState.Queuing,
                    is RemoteAcquireUiState.InLibrary -> false
                }
            }
        }
    val activeAcquisitionsCount: Int
        get() = acquireStates.values.count { it is RemoteAcquireUiState.Queuing }
    val activeTransfersCount: Int
        get() {
            val queuedNotInSnapshot = pendingAcquireItems.count { it is RemoteAcquireUiState.Queued }
            return (transferSnapshot?.activeCount?.toInt() ?: 0) + queuedNotInSnapshot
        }
    val needsAttentionTransfersCount: Int
        get() {
            val pendingChoices = pendingAcquireItems.count { it is RemoteAcquireUiState.NeedsChoice }
            return (transferSnapshot?.needsAttentionCount?.toInt() ?: 0) + pendingChoices
        }

    fun isTrackOfflineCached(
        match: FfiOnlineTrackMatch,
        trackKey: String = acquireTrackKey(match),
    ): Boolean {
        val ownedId = (acquireStates[trackKey] as? RemoteAcquireUiState.InLibrary)?.songId
            ?: ownedRemoteTracks[trackKey]?.id
        return ownedId != null && ownedId in offlineTrackIds
    }
    val pendingDiscoveryCount: Int get() = triageDeck.size
    fun libraryQueryFor(category: LibraryCategory): String = when (category) {
        LibraryCategory.PLAYLISTS -> libraryPlaylistQuery
        LibraryCategory.TRACKS -> libraryTrackQuery
        LibraryCategory.ARTISTS -> libraryArtistQuery
        LibraryCategory.ALBUMS -> libraryAlbumQuery
        else -> ""
    }
    val mornyeAvailable: Boolean
        get() = !config.offlineOnly && (mornyeSources?.available == true)
    val activeMornyeProviders: List<MornyeProviderInfo>
        get() = mornyeSources?.searchProviders?.filter { it.enabled }.orEmpty()
    val seasonalHeroMix: ContextualMixUi?
        get() = contextualMixes.firstOrNull { it.kind == "seasonal" && it.trackCount > 0 }
            ?: contextualMixes.firstOrNull { !(it.kind == "seasonal" && it.trackCount == 0) }
    val rollingAndMomentMixes: List<ContextualMixUi>
        get() {
            val heroSlug = seasonalHeroMix?.slug?.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
            return contextualMixes.filterNot {
                (heroSlug != null && normalizeMixSlug(it.slug) == heroSlug) ||
                    (it.kind == "seasonal" && it.trackCount == 0)
            }
        }
    val userPlaylists: List<FfiPlaylist>
        get() = playlists.filter { it.kind == "user" }
    val editableUserPlaylists: List<FfiPlaylist>
        get() = playlists.filter { isOwnedStaticUserPlaylist(it, config.username) }
    val soulbeetMixPlaylists: List<FfiPlaylist>
        get() {
            val contextualPlaylistIds = contextualMixes
                .mapNotNull { it.navidromePlaylistId?.takeIf(String::isNotBlank) }
                .toSet()
            return playlists.filter { pl ->
                pl.kind in SOULBEET_MIX_KINDS &&
                    !(pl.kind == "seasonal" && pl.songCount == 0L) &&
                    pl.id !in contextualPlaylistIds
            }
        }
    val homeFallbackMixPlaylists: List<FfiPlaylist>
        get() {
            val shownPlaylistIds = buildSet {
                seasonalHeroMix?.navidromePlaylistId?.takeIf(String::isNotBlank)?.let(::add)
                rollingAndMomentMixes.mapNotNullTo(this) {
                    it.navidromePlaylistId?.takeIf(String::isNotBlank)
                }
            }
            val shownSlugs = buildSet {
                seasonalHeroMix?.slug?.takeIf(String::isNotBlank)?.let { add(normalizeMixSlug(it)) }
                rollingAndMomentMixes.mapNotNullTo(this) {
                    it.slug.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
                }
            }
            return playlists.filter { pl ->
                val plSlug = pl.slug?.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
                pl.kind in SOULBEET_MIX_KINDS &&
                    !(pl.kind == "seasonal" && pl.songCount == 0L) &&
                    pl.id !in shownPlaylistIds &&
                    (plSlug == null || plSlug !in shownSlugs)
            }
        }

    companion object {
        private val SOULBEET_MIX_KINDS = setOf("discovery", "seasonal", "moment", "smart")
    }
}

/**
 * Unified ViewModel for the Jetpack Compose mobile app, backed by [SoulbeetCoreProvider],
 * [SoulbeetMediaRepository.shared], [MediaControllerBridge], and [AppPreferencesStore].
 */
class MainViewModel(application: Application) : AndroidViewModel(application) {

    private val appContext = application.applicationContext
    private val appScope: CoroutineScope =
        (application as? SoulbeetApplication)?.appScope
            ?: CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val prefsStore: AppPreferencesStore =
        (application as? SoulbeetApplication)?.preferencesStore ?: AppPreferencesStore(appContext)
    private val apiClient = SoulbeetApiClient()
    private val mediaBridge = MediaControllerBridge(appContext)
    private val playbackPrefs = appContext.getSharedPreferences(PLAYBACK_PREFS_NAME, Context.MODE_PRIVATE)
    private val navPrefs = appContext.getSharedPreferences(NAV_PREFS_NAME, Context.MODE_PRIVATE)
    private val discoveryCachePrefs = appContext.getSharedPreferences(DISCOVERY_CACHE_PREFS_NAME, Context.MODE_PRIVATE)
    private val initialSavedContainerId: String? =
        navPrefs.getString(KEY_NAV_CONTAINER_ID, null)?.trim()?.takeIf { it.isNotEmpty() }
    private val initialSavedContainerKind: ContainerKind? =
        parseSavedContainerKind(navPrefs.getString(KEY_NAV_CONTAINER_KIND, null))
    private val hasRestoredInitialContainer = AtomicBoolean(false)
    val artAuthority: String = CoverArtContentProvider.authorityFor(appContext)

    private val _uiState = MutableStateFlow(
        AppUiState(
            selectedTab = parseSavedTab(navPrefs.getString(KEY_NAV_TAB, null)),
            libraryCategory = parseSavedLibraryCategory(navPrefs.getString(KEY_NAV_LIBRARY_CATEGORY, null)),
            autoContinueEnabled = playbackPrefs.getBoolean(KEY_AUTO_CONTINUE_ENABLED, true),
        ),
    )
    val uiState: StateFlow<AppUiState> = _uiState.asStateFlow()

    private val hiddenTriageIds = MutableStateFlow<Set<String>>(emptySet())
    private val inFlightTriageIds: MutableSet<String> = ConcurrentHashMap.newKeySet()
    private var localSearchJob: Job? = null
    private var remoteSearchJob: Job? = null
    private val localSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val remoteSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var mornyeSearchJob: Job? = null
    private val mornyeSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var mornyeResolveJob: Job? = null
    private val mornyeResolveGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val mornyeSourcesGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var lastResolvingMornyeUrl: String? = null
    private var remoteAlbumJob: Job? = null
    private val remoteAlbumGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remoteArtistJob: Job? = null
    private val remoteArtistGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var downloadAlbumJob: Job? = null
    private val downloadAlbumGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var bannerClearJob: Job? = null
    private var contextualMixesJob: Job? = null
    private val contextualMixesGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var mixDetailJob: Job? = null
    private val mixDetailGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var containerDetailJob: Job? = null
    private var albumGuardPreviewJob: Job? = null
    private val albumGuardPreviewGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val containerDetailGeneration = java.util.concurrent.atomic.AtomicLong(0L)
    private var libraryTracksJob: Job? = null
    private var libraryTracksActionJob: Job? = null
    private val libraryTracksGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var connectWsJob: Job? = null
    private var connectTransfersWsJob: Job? = null
    private var transferSyncJob: Job? = null
    private val acquireWsMutex = Mutex()
    private var acquireWsSocket: WebSocket? = null
    private var acquireWsServerUrl: String? = null
    private var acquireWsHadDisconnect: Boolean = false
    private val activeAcquireEntries = ConcurrentHashMap<String, AcquireTrackingEntry>()
    private val earlyAcquireEvents = ConcurrentHashMap<String, MutableList<Pair<Long, AcquireWsEvent>>>()
    private val acquireWatchdogJobs = ConcurrentHashMap<String, Job>()
    private val reconcileAcquiresMutex = Mutex()
    private var lastAcquireReconcileSyncMs: Long = 0L
    private val pendingImportedTitles = mutableListOf<String>()
    private var coverArtWarmJob: Job? = null
    private var lyricsJob: Job? = null
    private var lyricsFetchSeq: Long = 0L
    private var ssoProviderJob: Job? = null
    private val ssoProviderGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var updateCheckJob: Job? = null
    private var updateDownloadJob: Job? = null
    private var lastUpdateCheckMs: Long = 0L
    private val secureRandom = SecureRandom()
    private var pendingOidcLogin: PendingOidcLogin? = null
    private val pinOperationJobs = ConcurrentHashMap<FfiPinTarget, Job>()
    private var eventListenerAttachedCore: WeakReference<CoreClient>? = null
    private var radioPrefetchJob: Job? = null
    private val radioGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var autoContinueJob: Job? = null
    private var lastAutoContinueKey: String? = null
    private var jamWebSocket: WebSocket? = null
    private var jamPingJob: Job? = null
    private var jamReconnectJob: Job? = null
    private var jamDriftCheckJob: Job? = null
    private var jamHostSyncJob: Job? = null
    private var jamClockOffsetMs: Long = 0L
    private var jamReconnectAttempt: Int = 0
    private var jamUserLeftOrEnded: Boolean = false
    private var jamLoadedQueueSignature: String? = null
    private var jamLoadedIndex: Int = -1
    private var jamSuppressHostSyncUntilMs: Long = 0L
    private var jamHostPlayingActive: Boolean = false
    private var jamWsGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var serverSessionPushJob: Job? = null
    private var serverSessionFetchJob: Job? = null
    private val serverSessionSyncGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val pendingServerSyncPayload = AtomicReference<PersistedSessionSyncPayload?>(null)
    private var lastServerSessionFetchAtMs: Long = 0L
    private var lastRecordedHistoryPlaySeq: Long = -1L
    @Volatile
    private var lastResumeRefreshElapsedMs: Long = 0L
    @Volatile
    private var lastDiscoveryRefreshElapsedMs: Long = 0L
    @Volatile
    private var lastConnectCheckElapsedMs: Long = 0L
    private val discoveryRefreshMutex = Mutex()

    private val shareController = ShareController(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        onNotice = { msg, isError -> showNotice(msg, isError = isError) },
    )

    private val undoController = PendingDropUndoController(
        timerScope = viewModelScope,
        commitScope = appScope,
        onCommit = { action -> commitDropMutation(action) },
        onUndo = { action ->
            val keysToRestore = listOfNotNull(action.trackId, action.discoveryTrackId)
                .filter { it.isNotBlank() }
                .toSet()
            if (keysToRestore.isNotEmpty()) {
                hiddenTriageIds.update { it - keysToRestore }
            }
            viewModelScope.launch { refreshLibrarySnapshot() }
            showNotice("Restored \"${action.title}\"")
        },
    )

    init {
        mediaBridge.connect()
        refreshAudioOutputs()

        // Observe persisted preferences (OLED, Offline Only, Auto secondary action, recent searches).
        viewModelScope.launch {
            prefsStore.configFlow.collectLatest { cfg ->
                _uiState.update {
                    it.copy(
                        config = cfg,
                        liveWeatherLocationEnabled = cfg.liveWeatherLocationEnabled,
                    )
                }
                SoulbeetMediaRepository.shared.setOfflineOnly(cfg.offlineOnly)
                SoulbeetMediaRepository.shared.setLibrarySecondaryAction(cfg.librarySecondaryAction)
                SoulbeetMediaRepository.shared.setAudioQualityProfile(cfg.toQualityProfile())
                SoulbeetMediaRepository.shared.setSoulbeetAuthHeaders(
                    SoulbeetApiClient.buildAuthHeadersMap(cfg),
                )
                val core = SoulbeetCoreProvider.getOrNull()
                core?.setOfflineOnly(cfg.offlineOnly)
                if (cfg.isConfigured && !cfg.offlineOnly && !_uiState.value.isBooting) {
                    if (core != null && _uiState.value.connectState?.connected != true) {
                        connectWsIfOnline(core, cfg)
                    }
                    if (_uiState.value.contextualMixes.isEmpty()) {
                        refreshRemoteDiscoveryData(cfg)
                    } else if (_uiState.value.mornyeSources == null) {
                        refreshMornyeSources(cfg)
                    }
                }
            }
        }

        // Observe shared playback state from SoulbeetMediaLibraryService.
        viewModelScope.launch {
            SoulbeetMediaRepository.shared.playbackState.collectLatest { pb ->
                val prev = _uiState.value.playback
                val trackChanged = pb.currentTrackId != prev.currentTrackId
                val queueChanged = pb.queueTrackIds != prev.queueTrackIds
                val indexChanged = pb.currentIndex != prev.currentIndex
                val playSeqChanged = pb.trackPlaySeq != prev.trackPlaySeq
                val playStateChanged = pb.isPlaying != prev.isPlaying
                val errorChanged = !pb.lastError.isNullOrBlank() && pb.lastError != prev.lastError

                _uiState.update { state ->
                    state.copy(
                        playback = pb,
                        livePositionMs = if (!pb.isPlaying) pb.positionMs else state.livePositionMs,
                    )
                }
                if (pb.isPlaying) {
                    serverSessionSyncGen.incrementAndGet()
                    if (!pb.currentTrackId.isNullOrBlank() &&
                        pb.trackPlaySeq > 0L &&
                        pb.trackPlaySeq != lastRecordedHistoryPlaySeq
                    ) {
                        lastRecordedHistoryPlaySeq = pb.trackPlaySeq
                        recordTrackPlayHistory(pb)
                    }
                }
                if (errorChanged) {
                    showNotice(pb.lastError!!, isError = true)
                }
                if (trackChanged || queueChanged) {
                    loadActiveTrackDetails(pb.currentTrackId, pb.queueTrackIds, clearLyrics = trackChanged)
                }
                if (trackChanged || queueChanged || indexChanged || playSeqChanged) {
                    maybeAutoContinueQueue()
                }
                if (trackChanged || playStateChanged) {
                    pushConnectPlaybackSnapshot(pb)
                    pushJamHostStateIfActive(pb)
                }
            }
        }

        viewModelScope.launch {
            SoulbeetMediaRepository.shared.sessionPersistEvents.collect { payload ->
                scheduleServerSessionPush(payload)
            }
        }

        viewModelScope.launch {
            mediaBridge.playbackPositionMs.collectLatest { pos ->
                _uiState.update { it.copy(livePositionMs = pos) }
            }
        }
        viewModelScope.launch {
            mediaBridge.shuffleEnabled.collectLatest { sh ->
                _uiState.update { it.copy(shuffleEnabled = sh) }
            }
        }
        viewModelScope.launch {
            mediaBridge.repeatMode.collectLatest { rm ->
                _uiState.update { it.copy(repeatMode = rm) }
                if (rm == Player.REPEAT_MODE_OFF) {
                    maybeAutoContinueQueue()
                }
            }
        }
        viewModelScope.launch {
            mediaBridge.isConnected.collectLatest { connected ->
                if (connected) {
                    maybeAutoContinueQueue()
                }
            }
        }
        viewModelScope.launch {
            undoController.pending.collectLatest { pending ->
                _uiState.update { it.copy(pendingDrop = pending) }
            }
        }

        // Boot core & load initial data (await persisted config first to avoid cold-start race).
        viewModelScope.launch {
            val snapshotCfg = withContext(Dispatchers.IO) { prefsStore.getSnapshot() }
            SoulbeetMediaRepository.shared.setSoulbeetAuthHeaders(
                SoulbeetApiClient.buildAuthHeadersMap(snapshotCfg),
            )
            val (cachedMixes, cachedProfile) = if (snapshotCfg.isConfigured) {
                withContext(Dispatchers.IO) { loadCachedDiscoverySnapshot() }
            } else {
                emptyList<ContextualMixUi>() to null
            }
            _uiState.update { state ->
                state.copy(
                    config = snapshotCfg,
                    liveWeatherLocationEnabled = snapshotCfg.liveWeatherLocationEnabled,
                    contextualMixes = if (state.contextualMixes.isEmpty() && cachedMixes.isNotEmpty()) {
                        cachedMixes
                    } else {
                        state.contextualMixes
                    },
                    cultureProfile = state.cultureProfile ?: cachedProfile,
                )
            }
            val core = withContext(Dispatchers.IO) { SoulbeetCoreProvider.awaitOrNull() }
            _uiState.update { it.copy(isBooting = false) }
            if (snapshotCfg.isConfigured && !snapshotCfg.offlineOnly) {
                checkForAppUpdate(snapshotCfg.serverUrl)
            }
            if (core != null) {
                attachCoreListener(core)
                refreshLibrarySnapshot()
                if (snapshotCfg.isConfigured &&
                    hasRestoredInitialContainer.compareAndSet(false, true) &&
                    _uiState.value.selectedContainer == null &&
                    initialSavedContainerId != null &&
                    initialSavedContainerKind != null
                ) {
                    restoreSavedContainerDetail(core, initialSavedContainerId, initialSavedContainerKind)
                } else {
                    hasRestoredInitialContainer.set(true)
                }
                lastResumeRefreshElapsedMs = SystemClock.elapsedRealtime()
                refreshRemoteDiscoveryData(snapshotCfg)
                connectWsIfOnline(core, snapshotCfg)
                fetchAndRestoreServerSessionIfNewer(snapshotCfg, forceCheck = true)
            }
        }
    }

    override fun onCleared() {
        // Flush any in-flight 5-second Undo drop on application scope using identical PendingDropMode logic.
        serverSessionPushJob?.cancel()
        serverSessionFetchJob?.cancel()
        flushServerSessionPush(useAppScope = true)
        radioPrefetchJob?.cancel()
        closeAcquireUpdatesSocket()
        closeJamWebSocket(userInitiated = true)
        shareController.cancelAll()
        pinOperationJobs.values.forEach { it.cancel() }
        pinOperationJobs.clear()
        undoController.flushAsync()
        eventListenerAttachedCore?.get()?.let {
            runCatching { it.clearEventListener() }
            runCatching { it.clearTransferListener() }
        }
        mediaBridge.release()
        super.onCleared()
    }

    // =========================================================================
    // Onboarding & Session Connection (Verify BEFORE Persisting!)
    // =========================================================================

    private data class PendingOidcLogin(
        val baseUrl: String,
        val codeVerifier: String,
        val state: String,
    )

    fun refreshSsoProvider(serverUrl: String) {
        ssoProviderJob?.cancel()
        val trimmed = serverUrl.trim()
        if (trimmed.isBlank()) {
            _uiState.update { it.copy(ssoProvider = null) }
            return
        }
        val gen = ssoProviderGen.incrementAndGet()
        ssoProviderJob = viewModelScope.launch {
            val provider = apiClient.fetchSsoProvider(trimmed)
            if (ssoProviderGen.get() == gen) {
                _uiState.update { it.copy(ssoProvider = provider) }
            }
        }
    }

    fun reportConnectError(message: String) {
        _uiState.update { it.copy(isConnecting = false, connectError = message) }
    }

    fun startOidcLogin(serverUrl: String): Uri {
        val normalizedBase = SoulbeetApiClient.normalizeBaseUrl(serverUrl)
        val verifierBytes = ByteArray(32)
        secureRandom.nextBytes(verifierBytes)
        val encoder = Base64.getUrlEncoder().withoutPadding()
        val codeVerifier = encoder.encodeToString(verifierBytes)
        val challengeBytes = MessageDigest.getInstance("SHA-256")
            .digest(codeVerifier.toByteArray(Charsets.US_ASCII))
        val codeChallenge = encoder.encodeToString(challengeBytes)
        val stateBytes = ByteArray(24)
        secureRandom.nextBytes(stateBytes)
        val state = encoder.encodeToString(stateBytes)

        pendingOidcLogin = PendingOidcLogin(
            baseUrl = normalizedBase,
            codeVerifier = codeVerifier,
            state = state,
        )
        _uiState.update { it.copy(connectError = null) }

        return Uri.parse("$normalizedBase/api/auth/oidc/login")
            .buildUpon()
            .appendQueryParameter("client_redirect_uri", OIDC_REDIRECT_URI)
            .appendQueryParameter("code_challenge", codeChallenge)
            .appendQueryParameter("code_challenge_method", "S256")
            .appendQueryParameter("client_state", state)
            .build()
    }

    fun handleOidcCallback(uri: Uri) {
        val error = uri.getQueryParameter("error")
        if (!error.isNullOrBlank()) {
            pendingOidcLogin = null
            val description = uri.getQueryParameter("error_description")?.trim()
            _uiState.update {
                it.copy(
                    isConnecting = false,
                    connectError = description?.takeIf { d -> d.isNotEmpty() }
                        ?: "Sign-in cancelled or denied ($error)",
                )
            }
            return
        }

        val pending = pendingOidcLogin
        if (pending == null) {
            _uiState.update {
                it.copy(
                    isConnecting = false,
                    connectError = "Sign-in session expired. Please try again.",
                )
            }
            return
        }

        val returnedState = uri.getQueryParameter("state") ?: uri.getQueryParameter("client_state")
        if (returnedState.isNullOrBlank() || returnedState != pending.state) {
            pendingOidcLogin = null
            _uiState.update {
                it.copy(
                    isConnecting = false,
                    connectError = "Invalid OIDC sign-in state. Please try again.",
                )
            }
            return
        }

        val code = uri.getQueryParameter("code")
        if (code.isNullOrBlank()) {
            pendingOidcLogin = null
            _uiState.update {
                it.copy(
                    isConnecting = false,
                    connectError = "Missing authorization code in sign-in callback.",
                )
            }
            return
        }

        pendingOidcLogin = null
        viewModelScope.launch {
            _uiState.update { it.copy(isConnecting = true, connectError = null) }
            try {
                val exchanged = apiClient.exchangeOidcCode(
                    baseUrl = pending.baseUrl,
                    code = code,
                    codeVerifier = pending.codeVerifier,
                    redirectUri = OIDC_REDIRECT_URI,
                )
                completeSessionSetup(
                    serverUrl = pending.baseUrl,
                    authKind = StoredAuthKind.BEARER,
                    authToken = exchanged.token,
                    username = exchanged.username,
                )
            } catch (e: Exception) {
                _uiState.update {
                    it.copy(
                        isConnecting = false,
                        connectError = e.localizedMessage ?: "Unable to complete OIDC sign-in",
                    )
                }
            }
        }
    }

    fun connectWithPassword(serverUrl: String, username: String, password: String) {
        if (serverUrl.isBlank() || username.isBlank() || password.isBlank()) {
            _uiState.update { it.copy(connectError = "Server URL, username, and password are required.") }
            return
        }
        viewModelScope.launch {
            _uiState.update { it.copy(isConnecting = true, connectError = null) }
            val loginResult = apiClient.login(serverUrl, username, password)
            loginResult.fold(
                onSuccess = { login ->
                    completeSessionSetup(
                        serverUrl = SoulbeetApiClient.normalizeBaseUrl(serverUrl),
                        authKind = login.authKind,
                        authToken = login.token,
                        username = login.username,
                    )
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            isConnecting = false,
                            connectError = err.localizedMessage ?: "Unable to connect to server",
                        )
                    }
                },
            )
        }
    }

    fun connectWithToken(serverUrl: String, rawToken: String, isBearer: Boolean) {
        val parsed = SoulbeetApiClient.parseTokenInput(rawToken, defaultIsBearer = isBearer)
        if (serverUrl.isBlank() || parsed.token.isBlank()) {
            _uiState.update { it.copy(connectError = "Server URL and token are required.") }
            return
        }
        viewModelScope.launch {
            _uiState.update { it.copy(isConnecting = true, connectError = null) }
            val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(serverUrl) }
                .getOrElse { err ->
                    _uiState.update { it.copy(isConnecting = false, connectError = err.localizedMessage) }
                    return@launch
                }
            completeSessionSetup(
                serverUrl = normalized,
                authKind = parsed.authKind,
                authToken = parsed.token,
                username = "",
            )
        }
    }

    /**
     * Validates candidate credentials via `fetchBootstrap()` BEFORE persisting to DataStore so an
     * invalid token or unreachable server never locks the user past OnboardingScreen.
     */
    private suspend fun completeSessionSetup(
        serverUrl: String,
        authKind: StoredAuthKind,
        authToken: String,
        username: String,
    ) {
        try {
            val baseSnapshot = prefsStore.getSnapshot()
            val candidateConfig = baseSnapshot.copy(
                serverUrl = serverUrl,
                authKind = authKind,
                authToken = authToken,
                username = username,
            )

            val (core, bootstrap) = withContext(Dispatchers.IO) {
                SoulbeetCoreProvider.clear(closeExisting = true)
                val opened = SoulbeetCoreProvider.open(candidateConfig.toFfiClientConfig(appContext))
                val boot = try {
                    opened.fetchBootstrap()
                } catch (e: Exception) {
                    runCatching { opened.shutdown() }
                    SoulbeetCoreProvider.clear(closeExisting = true)
                    SoulbeetCoreProvider.markUnconfigured()
                    throw e
                }
                if (boot == null) {
                    runCatching { opened.shutdown() }
                    SoulbeetCoreProvider.clear(closeExisting = true)
                    SoulbeetCoreProvider.markUnconfigured()
                    throw IllegalStateException("Server did not return a valid client bootstrap payload.")
                }
                boot.navidrome?.let { opened.setNavidromeCredentials(it) }
                opened to boot
            }

            // Verified! Persist session + Navidrome credentials only now.
            val resolvedUser = bootstrap.username.ifBlank { username }
            prefsStore.saveSession(
                serverUrl = serverUrl,
                authKind = authKind,
                authToken = authToken,
                username = resolvedUser,
                navidrome = bootstrap.navidrome,
            )

            attachCoreListener(core)
            SoulbeetWorkScheduler.schedulePeriodicSync(
                context = appContext,
                qualityProfile = baseSnapshot.qualityProfileKey,
            )

            _uiState.update { it.copy(isConnecting = false, connectError = null, isSyncing = true) }
            val syncSucceeded = withContext(Dispatchers.IO) {
                runCatching { core.syncNow(forceFull = false) }.isSuccess
            }
            _uiState.update { it.copy(isSyncing = false) }
            if (syncSucceeded) {
                warmCoverArtInBackground(core)
            }
            refreshLibrarySnapshot()
            refreshRemoteDiscoveryData()
            connectWsIfOnline(core)
            fetchAndRestoreServerSessionIfNewer(
                candidateConfig.copy(username = resolvedUser, navidrome = bootstrap.navidrome),
                forceCheck = true,
            )
            if (!baseSnapshot.offlineOnly) {
                checkForAppUpdate(serverUrl)
            }
            showNotice("Connected to Soulbeet")
        } catch (e: Exception) {
            _uiState.update {
                it.copy(
                    isConnecting = false,
                    isSyncing = false,
                    connectError = e.localizedMessage ?: "Connection bootstrap failed",
                )
            }
        }
    }

    fun disconnectSession() {
        val currentConfig = _uiState.value.config
        viewModelScope.launch {
            localSearchJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchJob?.cancel()
            remoteSearchGen.incrementAndGet()
            mornyeSearchJob?.cancel()
            mornyeSearchGen.incrementAndGet()
            mornyeResolveJob?.cancel()
            mornyeResolveGen.incrementAndGet()
            mornyeSourcesGen.incrementAndGet()
            lastResolvingMornyeUrl = null
            remoteAlbumJob?.cancel()
            remoteAlbumGen.incrementAndGet()
            remoteArtistJob?.cancel()
            remoteArtistGen.incrementAndGet()
            downloadAlbumJob?.cancel()
            downloadAlbumGen.incrementAndGet()
            containerDetailJob?.cancel()
            containerDetailJob = null
            containerDetailGeneration.incrementAndGet()
            libraryTracksJob?.cancel()
            libraryTracksJob = null
            libraryTracksActionJob?.cancel()
            libraryTracksActionJob = null
            libraryTracksGen.incrementAndGet()
            coverArtWarmJob?.cancel()
            coverArtWarmJob = null
            pinOperationJobs.values.forEach { it.cancel() }
            pinOperationJobs.clear()
            radioPrefetchJob?.cancel()
            radioGen.incrementAndGet()
            closeJamWebSocket(userInitiated = true)
            SoulbeetMediaRepository.shared.setSoulbeetAuthHeaders(emptyMap())
            shareController.reset()
            _uiState.update {
                it.copy(
                    showSettingsSheet = false,
                    showNowPlayingSheet = false,
                    pinningTargets = emptyMap(),
                    unpinningTargets = emptySet(),
                )
            }
            undoController.undo()
            mediaBridge.stopAndClear()
            SoulbeetMediaRepository.shared.clearActiveTrack()

            withContext(Dispatchers.IO) {
                // 1. Best-effort server logout
                runCatching { apiClient.logout(currentConfig) }

                // 2. Cancel scheduled background sync & auto-cache jobs
                runCatching {
                    val wm = WorkManager.getInstance(appContext)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_SYNC)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_AUTO_CACHE)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_IMMEDIATE_OUTBOX_DRAIN)
                    wm.cancelUniqueWork(WORK_IMMEDIATE_AUTO_CACHE)
                }

                // 3. Shutdown and release CoreClient
                SoulbeetCoreProvider.getOrNull()?.let { core ->
                    runCatching { core.clearEventListener() }
                    runCatching { core.clearTransferListener() }
                    runCatching { core.disconnectWs() }
                    runCatching { core.disconnectTransfersWs() }
                    runCatching { core.shutdown() }
                }
                SoulbeetCoreProvider.clear(closeExisting = true)
                SoulbeetCoreProvider.markUnconfigured()

                // 4. Wipe local SQLite mirror/outbox so another user never sees previous account data
                val dbDir = File(appContext.filesDir, "soulbeet_core")
                listOf("client_core.db", "client_core.db-wal", "client_core.db-shm").forEach { name ->
                    runCatching { File(dbDir, name).delete() }
                }

                // 5. Clear stored session credentials and local playback session fallback
                PlaybackSessionStore.clearLocalFallback(appContext)
                prefsStore.clearSession()
                navPrefs.edit().clear().apply()
                discoveryCachePrefs.edit().clear().apply()
            }

            transferSyncJob?.cancel()
            transferSyncJob = null
            updateCheckJob?.cancel()
            updateCheckJob = null
            updateDownloadJob?.cancel()
            updateDownloadJob = null
            pendingImportedTitles.clear()
            connectTransfersWsJob?.cancel()
            connectTransfersWsJob = null
            hiddenTriageIds.value = emptySet()
            inFlightTriageIds.clear()
            _uiState.update {
                AppUiState(
                    isBooting = false,
                    config = it.config.copy(
                        authKind = StoredAuthKind.NONE,
                        authToken = "",
                        username = "",
                        navidrome = null,
                    ),
                    liveWeatherLocationEnabled = it.config.liveWeatherLocationEnabled,
                )
            }
        }
    }

    // =========================================================================
    // Navigation & Global Controls
    // =========================================================================

    fun selectTab(tab: AppTab) {
        navPrefs.edit().putString(KEY_NAV_TAB, tab.name).apply()
        _uiState.update { it.copy(selectedTab = tab) }
        val nowElapsed = SystemClock.elapsedRealtime()
        if (tab == AppTab.DISCOVER &&
            (_uiState.value.contextualMixes.isEmpty() ||
                nowElapsed - lastDiscoveryRefreshElapsedMs >= RESUME_REFRESH_THROTTLE_MS)
        ) {
            viewModelScope.launch { refreshRemoteDiscoveryData() }
        }
    }

    fun toggleOfflineOnly() {
        val next = !_uiState.value.config.offlineOnly
        if (next) {
            radioPrefetchJob?.cancel()
            radioGen.incrementAndGet()
            closeJamWebSocket(userInitiated = true)
            remoteSearchJob?.cancel()
            remoteSearchGen.incrementAndGet()
            mornyeSearchJob?.cancel()
            mornyeSearchGen.incrementAndGet()
            mornyeResolveJob?.cancel()
            mornyeResolveGen.incrementAndGet()
            lastResolvingMornyeUrl = null
            remoteAlbumJob?.cancel()
            remoteAlbumGen.incrementAndGet()
            remoteArtistJob?.cancel()
            remoteArtistGen.incrementAndGet()
            downloadAlbumJob?.cancel()
            downloadAlbumGen.incrementAndGet()
            transferSyncJob?.cancel()
            transferSyncJob = null
            updateCheckJob?.cancel()
            updateCheckJob = null
            updateDownloadJob?.cancel()
            updateDownloadJob = null
            pendingImportedTitles.clear()
            connectTransfersWsJob?.cancel()
            connectTransfersWsJob = null
            shareController.onEnterOfflineMode()
        }
        _uiState.update { state ->
            state.copy(
                config = state.config.copy(offlineOnly = next),
                connectState = if (next) null else state.connectState,
                jamRoom = if (next) null else state.jamRoom,
                jamListeningLocally = if (next) false else state.jamListeningLocally,
                activeJams = if (next) emptyList() else state.activeJams,
                showJamSheet = if (next) false else state.showJamSheet,
                transferSnapshot = if (next) null else state.transferSnapshot,
                matchPickerState = if (next) null else state.matchPickerState,
                isSearchingRemote = if (next) false else state.isSearchingRemote,
                remoteSearchError = if (next) null else state.remoteSearchError,
                remoteAlbumDetail = if (next) null else state.remoteAlbumDetail,
                remoteArtistDetail = if (next) null else state.remoteArtistDetail,
                mornyeSearchResults = if (next) null else state.mornyeSearchResults,
                isSearchingMornye = if (next) false else state.isSearchingMornye,
                mornyeSearchError = if (next) null else state.mornyeSearchError,
                isResolvingMornyeUrl = if (next) false else state.isResolvingMornyeUrl,
                mornyeResolveSheetOpen = if (next) false else state.mornyeResolveSheetOpen,
                mornyeResolveTitleHint = if (next) null else state.mornyeResolveTitleHint,
                mornyeResolveError = if (next) null else state.mornyeResolveError,
                mornyeResolvedPreview = if (next) null else state.mornyeResolvedPreview,
                mornyeDownloadOptions = if (next) null else state.mornyeDownloadOptions,
                isSubmittingMornyeBatch = if (next) false else state.isSubmittingMornyeBatch,
                mornyeBatchError = if (next) null else state.mornyeBatchError,
            )
        }
        viewModelScope.launch {
            prefsStore.setOfflineOnly(next)
            val core = SoulbeetCoreProvider.getOrNull()
            core?.setOfflineOnly(next)
            SoulbeetMediaRepository.shared.setOfflineOnly(next)

            if (next) {
                withContext(Dispatchers.IO) {
                    runCatching { core?.disconnectWs() }
                    runCatching { core?.disconnectTransfersWs() }
                }
            } else if (core != null) {
                connectWsIfOnline(core)
                SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                shareController.onReturnOnline()
                refreshMornyeSources()
            }

            val shouldReloadTracks = _uiState.value.libraryCategory == LibraryCategory.TRACKS ||
                _uiState.value.libraryTracks.isNotEmpty()
            refreshLibrarySnapshot(refreshTracks = !shouldReloadTracks)
            if (shouldReloadTracks) {
                loadLibraryTracks(reset = true)
            }
            val activeQuery = _uiState.value.searchQuery.trim()
            if (activeQuery.isNotEmpty()) {
                launchSplitSearch(query = activeQuery, localDelayMs = 0L, remoteDelayMs = 0L, isOfflineOnly = next)
            }
            showNotice(if (next) "Offline Only mode active" else "Back online")
        }
    }

    fun toggleOledMode(enabled: Boolean) {
        viewModelScope.launch { prefsStore.setOledMode(enabled) }
    }

    fun setLibrarySecondaryAction(action: LibrarySecondaryAction) {
        viewModelScope.launch {
            prefsStore.setLibrarySecondaryAction(action)
            SoulbeetMediaRepository.shared.setLibrarySecondaryAction(action)
        }
    }

    fun setAudioQualityProfile(profileKey: String) {
        viewModelScope.launch {
            prefsStore.setQualityProfile(profileKey)
            val parsed = parseAudioQualityProfile(profileKey)
            SoulbeetMediaRepository.shared.setAudioQualityProfile(parsed)
            runCatching {
                SoulbeetWorkScheduler.schedulePeriodicSync(
                    context = appContext,
                    qualityProfile = profileKey,
                )
            }
        }
    }

    fun setShowSettingsSheet(show: Boolean) {
        _uiState.update {
            it.copy(
                showSettingsSheet = show,
                showChangePasswordDialog = if (show) it.showChangePasswordDialog else false,
                passwordChangeError = if (show) it.passwordChangeError else null,
            )
        }
        if (show) {
            refreshAudioOutputs()
            viewModelScope.launch { refreshOutboxAndCacheStats() }
            loadAcceptShares()
        }
    }

    fun refreshAudioOutputs() {
        val audioManager = appContext.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        val rawDevices = audioManager?.getDevices(AudioManager.GET_DEVICES_OUTPUTS).orEmpty()
        val mapped = rawDevices
            .distinctBy { it.id }
            .mapNotNull { device -> mapAudioOutputDevice(device) }
        var clearedSelection = false
        _uiState.update { state ->
            val currentSelected = state.selectedAudioOutputId
            val stillConnected = currentSelected == null || mapped.any { it.id == currentSelected }
            if (!stillConnected) {
                clearedSelection = true
            }
            state.copy(
                audioOutputs = mapped,
                selectedAudioOutputId = if (stillConnected) currentSelected else null,
            )
        }
        if (clearedSelection) {
            mediaBridge.setPreferredAudioDevice(null)
        }
    }

    fun selectAudioOutput(deviceId: Int?) {
        val matched = deviceId?.let { id -> _uiState.value.audioOutputs.firstOrNull { it.id == id } }
        val effectiveId = matched?.id
        _uiState.update { it.copy(selectedAudioOutputId = effectiveId) }
        mediaBridge.setPreferredAudioDevice(effectiveId)
        val label = matched?.name ?: "System Default"
        showNotice("Audio output: $label")
    }

    private fun mapAudioOutputDevice(device: AudioDeviceInfo): AudioOutputDeviceUi? {
        val productName = device.productName?.toString()?.trim().orEmpty()
        return when {
            device.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> AudioOutputDeviceUi(
                id = device.id,
                name = "Phone Speaker",
                typeLabel = "Speaker",
                kind = AudioOutputKind.SPEAKER,
            )

            device.type == AudioDeviceInfo.TYPE_WIRED_HEADSET ||
                device.type == AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> AudioOutputDeviceUi(
                id = device.id,
                name = productName.ifBlank { "Wired Headphones" },
                typeLabel = "Wired",
                kind = AudioOutputKind.WIRED,
            )

            device.type == AudioDeviceInfo.TYPE_USB_DEVICE ||
                device.type == AudioDeviceInfo.TYPE_USB_HEADSET -> AudioOutputDeviceUi(
                id = device.id,
                name = productName.ifBlank { "USB Audio" },
                typeLabel = "USB",
                kind = AudioOutputKind.USB,
            )

            device.type == AudioDeviceInfo.TYPE_BLUETOOTH_A2DP -> AudioOutputDeviceUi(
                id = device.id,
                name = productName.ifBlank { "Bluetooth Audio" },
                typeLabel = "Bluetooth",
                kind = AudioOutputKind.BLUETOOTH,
            )

            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                device.type == AudioDeviceInfo.TYPE_BLE_HEADSET -> AudioOutputDeviceUi(
                id = device.id,
                name = productName.ifBlank { "BLE Headset" },
                typeLabel = "BLE Audio",
                kind = AudioOutputKind.BLUETOOTH,
            )

            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                device.type == AudioDeviceInfo.TYPE_BLE_SPEAKER -> AudioOutputDeviceUi(
                id = device.id,
                name = productName.ifBlank { "BLE Speaker" },
                typeLabel = "BLE Audio",
                kind = AudioOutputKind.BLUETOOTH,
            )

            Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
                device.type == AudioDeviceInfo.TYPE_HEARING_AID -> AudioOutputDeviceUi(
                id = device.id,
                name = productName.ifBlank { "Hearing Aid" },
                typeLabel = "Hearing Aid",
                kind = AudioOutputKind.OTHER,
            )

            else -> null
        }
    }

    // =========================================================================
    // Server Transfers, Match Picker & In-App Password Change
    // =========================================================================

    fun setShowTransfersSheet(show: Boolean) {
        _uiState.update {
            it.copy(
                showTransfersSheet = show,
                matchPickerState = if (show) it.matchPickerState else null,
            )
        }
        if (show) {
            viewModelScope.launch {
                val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
                if (!core.isOfflineOnly() && !_uiState.value.config.offlineOnly) {
                    val snap = withContext(Dispatchers.IO) {
                        runCatching { core.transferSnapshot() }.getOrNull()
                    }
                    if (snap != null) {
                        applyTransferSnapshot(snap)
                        if (!snap.connected && connectTransfersWsJob?.isActive != true) {
                            connectTransfersWsJob = viewModelScope.launch(Dispatchers.IO) {
                                runCatching { core.connectTransfersWs() }
                                    .onFailure { err ->
                                        android.util.Log.w(
                                            "SoulbeetTransfers",
                                            "Failed to connect Transfers WebSocket",
                                            err,
                                        )
                                    }
                            }
                        }
                    }
                }
            }
        }
    }

    fun loadMatchChoices(groupId: String, itemKey: String) {
        _uiState.update {
            it.copy(
                matchPickerState = MatchPickerUiState(
                    groupId = groupId,
                    itemKey = itemKey,
                    loading = true,
                ),
            )
        }
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                _uiState.update {
                    it.copy(
                        matchPickerState = it.matchPickerState?.copy(
                            loading = false,
                            error = "Server connection is not ready.",
                        ),
                    )
                }
                return@launch
            }
            val result = withContext(Dispatchers.IO) {
                runCatching { core.fetchImportChoices(itemKey) }
            }
            result.fold(
                onSuccess = { choices ->
                    _uiState.update { st ->
                        if (st.matchPickerState?.itemKey != itemKey) st
                        else st.copy(
                            matchPickerState = st.matchPickerState.copy(
                                loading = false,
                                choices = choices,
                                error = null,
                            ),
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { st ->
                        if (st.matchPickerState?.itemKey != itemKey) st
                        else st.copy(
                            matchPickerState = st.matchPickerState.copy(
                                loading = false,
                                error = err.localizedMessage ?: "Failed to load matches",
                            ),
                        )
                    }
                },
            )
        }
    }

    fun closeMatchPicker() {
        _uiState.update { it.copy(matchPickerState = null) }
    }

    fun resolveImportChoice(itemKey: String, choice: FfiImportChoice) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        _uiState.update {
            it.copy(matchPickerState = it.matchPickerState?.copy(submitting = true))
        }
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.resolveImportChoice(itemKey, choice) }
            }
            res.fold(
                onSuccess = {
                    _uiState.update { it.copy(matchPickerState = null) }
                    showNotice("Applying match and importing...")
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            matchPickerState = it.matchPickerState?.copy(
                                submitting = false,
                                error = err.localizedMessage ?: "Could not apply match",
                            ),
                        )
                    }
                    showNotice(err.localizedMessage ?: "Could not apply match", isError = true)
                },
            )
        }
    }

    fun cancelTransfer(id: String, source: String, backend: String?) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.cancelDownload(id = id, source = source, backend = backend) }
            }
            res.fold(
                onSuccess = { showNotice("Transfer cancelled") },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Could not cancel transfer", isError = true)
                },
            )
        }
    }

    fun discardTransfers(items: List<String>) {
        if (items.isEmpty()) return
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.discardTransfers(items) }
            }
            res.fold(
                onSuccess = {
                    _uiState.update { it.copy(matchPickerState = null) }
                    showNotice("Transfers cleared")
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Could not discard transfers", isError = true)
                },
            )
        }
    }

    fun openChangePasswordDialog() {
        _uiState.update {
            it.copy(
                showChangePasswordDialog = true,
                passwordChangeInFlight = false,
                passwordChangeError = null,
            )
        }
    }

    fun dismissChangePasswordDialog() {
        _uiState.update {
            it.copy(
                showChangePasswordDialog = false,
                passwordChangeInFlight = false,
                passwordChangeError = null,
            )
        }
    }

    fun submitChangePassword(currentPassword: String, newPassword: String) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null) {
            _uiState.update { it.copy(passwordChangeError = "Not connected to a Soulbeet server.") }
            return
        }
        _uiState.update { it.copy(passwordChangeInFlight = true, passwordChangeError = null) }
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.changePassword(currentPassword, newPassword) }
            }
            res.fold(
                onSuccess = { renewedToken ->
                    if (!renewedToken.isNullOrBlank()) {
                        val cfg = _uiState.value.config
                        withContext(Dispatchers.IO) {
                            prefsStore.saveSession(
                                serverUrl = cfg.serverUrl,
                                authKind = StoredAuthKind.COOKIE,
                                authToken = renewedToken,
                                username = cfg.username,
                                navidrome = cfg.navidrome,
                            )
                        }
                    }
                    _uiState.update {
                        it.copy(
                            showChangePasswordDialog = false,
                            passwordChangeInFlight = false,
                            passwordChangeError = null,
                        )
                    }
                    showNotice("Password updated")
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            passwordChangeInFlight = false,
                            passwordChangeError = err.localizedMessage ?: "Could not update password",
                        )
                    }
                },
            )
        }
    }

    // =========================================================================
    // Track & Album Sharing, Share History & Accept Incoming Shares
    // =========================================================================

    fun openShareTrack(track: FfiTrack) = shareController.openShareTrack(track)

    fun openShareAlbum(detail: ContainerDetailUi) = shareController.openShareAlbum(detail)

    fun closeShareSheet() = shareController.closeShareSheet()

    fun retryLoadShareRecipients() = shareController.retryLoadShareRecipients()

    fun toggleShareRecipient(userId: String) = shareController.toggleShareRecipient(userId)

    fun selectAllShareRecipients() = shareController.selectAllShareRecipients()

    fun clearShareRecipients() = shareController.clearShareRecipients()

    fun submitShare() = shareController.submitShare()

    fun openShareHistory() = shareController.openShareHistory()

    fun closeShareHistory() = shareController.closeShareHistory()

    fun setShareHistoryDirection(direction: FfiShareDirection) =
        shareController.setShareHistoryDirection(direction)

    fun refreshShareHistory() = shareController.refreshShareHistory()

    fun loadAcceptShares() = shareController.loadAcceptShares()

    fun setAcceptShares(enabled: Boolean) = shareController.setAcceptShares(enabled)

    fun setShowNowPlayingSheet(show: Boolean) {
        _uiState.update {
            it.copy(
                showNowPlayingSheet = show,
                showLyricsPanel = if (!show) false else it.showLyricsPanel,
            )
        }
    }

    fun setShowLyricsPanel(show: Boolean) {
        _uiState.update { it.copy(showLyricsPanel = show) }
        if (show && _uiState.value.lyricsData == null && !_uiState.value.isFetchingLyrics) {
            fetchCurrentTrackLyrics()
        }
    }

    fun setShowQueueSheet(show: Boolean) {
        _uiState.update { it.copy(showQueueSheet = show) }
    }

    fun setShowConnectSheet(show: Boolean) {
        _uiState.update { it.copy(showConnectSheet = show) }
        if (show) {
            reconnectConnect(force = false)
        }
    }

    fun reconnectConnect(force: Boolean = false) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured) return
        if (cfg.offlineOnly) {
            if (force) showNotice("Disable Offline Only to reconnect")
            return
        }
        val nowElapsed = SystemClock.elapsedRealtime()
        if (!force &&
            _uiState.value.connectState?.connected == true &&
            lastConnectCheckElapsedMs > 0L &&
            (nowElapsed - lastConnectCheckElapsedMs) < RESUME_REFRESH_THROTTLE_MS
        ) {
            return
        }
        lastConnectCheckElapsedMs = nowElapsed
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val liveState = withContext(Dispatchers.IO) {
                runCatching { core.connectState() }.getOrNull()
            }
            if (liveState != null && liveState != _uiState.value.connectState) {
                _uiState.update { it.copy(connectState = liveState) }
            }
            if (force || liveState?.connected != true) {
                connectWsIfOnline(core, cfg, force = force)
            }
        }
    }

    fun setShowCultureEditor(show: Boolean) {
        _uiState.update { it.copy(showCultureEditor = show) }
    }

    fun triggerManualSync(forceFull: Boolean = false) {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            if (core.isOfflineOnly()) {
                showNotice("Disable Offline Only to sync")
                return@launch
            }
            _uiState.update { it.copy(isSyncing = true) }
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    core.drainOutbox()
                    core.syncNow(forceFull = forceFull)
                }
            }
            _uiState.update { it.copy(isSyncing = false) }
            result.fold(
                onSuccess = { report ->
                    refreshLibrarySnapshot()
                    refreshRemoteDiscoveryData()
                    warmCoverArtInBackground(core)
                    showNotice("Synced ${report.tracksSynced} tracks · ${report.playlistsSynced} playlists")
                },
                onFailure = { err ->
                    showNotice("Sync error: ${err.localizedMessage ?: "unreachable"}", isError = true)
                },
            )
        }
    }

    fun drainOutboxNow() {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val report = withContext(Dispatchers.IO) {
                runCatching {
                    core.retryDeadLetters()
                    core.drainOutbox()
                }.getOrNull()
            }
            refreshOutboxAndCacheStats()
            if (report != null) {
                showNotice("Replayed ${report.replayed} queued changes (${report.remaining} remaining)")
            }
        }
    }

    // =========================================================================
    // Playback Controls & Contextual Mix Resolution
    // =========================================================================

    fun playTrack(track: FfiTrack, sourceLabel: String? = null) {
        val offlineIds = _uiState.value.offlineTrackIds
        if (_uiState.value.config.offlineOnly && !offlineIds.contains(track.id)) {
            showNotice("Not cached offline")
            return
        }
        serverSessionSyncGen.incrementAndGet()
        jamHostPlayingActive = false
        jamLoadedQueueSignature = null
        jamLoadedIndex = -1
        mediaBridge.playTrack(
            track = track,
            isOfflineCached = offlineIds.contains(track.id),
            sourceLabel = sourceLabel,
        )
    }

    fun playTrackNext(track: FfiTrack) {
        val state = _uiState.value
        val isCached = state.offlineTrackIds.contains(track.id)
        if (state.config.offlineOnly && !isCached) {
            showNotice("Track is not cached for offline playback")
            return
        }
        if (mediaBridge.mediaItemCount == 0) {
            playTrack(track, sourceLabel = track.albumName.takeIf { it.isNotBlank() } ?: track.title)
            showNotice("Playing \"${track.title}\" next")
            return
        }
        val insertIndex = (mediaBridge.currentMediaItemIndex + 1).coerceIn(0, mediaBridge.mediaItemCount)
        mediaBridge.insertTrackIntoQueue(
            index = insertIndex,
            track = track,
            isOfflineCached = isCached,
            sourceLabel = state.playback.sourceLabel,
        )
        showNotice("Playing \"${track.title}\" next")
    }

    fun addTrackToQueue(track: FfiTrack) {
        val state = _uiState.value
        val isCached = state.offlineTrackIds.contains(track.id)
        if (state.config.offlineOnly && !isCached) {
            showNotice("Track is not cached for offline playback")
            return
        }
        if (mediaBridge.mediaItemCount == 0) {
            playTrack(track, sourceLabel = track.albumName.takeIf { it.isNotBlank() } ?: track.title)
            showNotice("Added \"${track.title}\" to queue")
            return
        }
        mediaBridge.insertTrackIntoQueue(
            index = mediaBridge.mediaItemCount,
            track = track,
            isOfflineCached = isCached,
            sourceLabel = state.playback.sourceLabel,
        )
        showNotice("Added \"${track.title}\" to queue")
    }

    fun openAlbumForTrack(track: FfiTrack) {
        val albumId = track.albumId?.trim()?.takeIf { it.isNotEmpty() } ?: return
        val state = _uiState.value
        closeMixDetail()
        val cached = state.albums.firstOrNull { it.id == albumId }
        if (cached != null) {
            openAlbumDetail(cached)
            return
        }
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val album = withContext(Dispatchers.IO) {
                runCatching { core.getAlbum(albumId) }.getOrNull()
            }
            if (album != null) {
                openAlbumDetail(album)
            } else {
                showNotice("Album not found in library")
            }
        }
    }

    fun openArtistForTrack(track: FfiTrack) {
        val artistId = track.artistId?.trim()?.takeIf { it.isNotEmpty() }
        val artistName = track.artistName.trim()
        if (artistId == null && artistName.isEmpty()) return
        val state = _uiState.value
        closeMixDetail()
        val cached = artistId?.let { id -> state.artists.firstOrNull { it.id == id } }
            ?: artistName.takeIf { it.isNotEmpty() }?.let { name ->
                state.artists.firstOrNull { it.name.equals(name, ignoreCase = true) }
            }
        if (cached != null) {
            openArtistDetail(cached)
            return
        }
        if (artistId != null) {
            viewModelScope.launch {
                val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
                val artist = withContext(Dispatchers.IO) {
                    runCatching { core.getArtist(artistId) }.getOrNull()
                }
                if (artist != null) {
                    openArtistDetail(artist)
                } else {
                    showNotice("Artist not found in library")
                }
            }
        } else {
            showNotice("Artist not found in library")
        }
    }

    fun playQueue(tracks: List<FfiTrack>, startIndex: Int = 0, sourceLabel: String? = null) {
        val offlineIds = _uiState.value.offlineTrackIds
        val playable = if (_uiState.value.config.offlineOnly) {
            tracks.filter { offlineIds.contains(it.id) }
        } else {
            tracks
        }
        if (playable.isEmpty()) {
            showNotice("No offline-cached tracks in this list")
            return
        }
        val targetTrack = tracks.getOrNull(startIndex)
        val adjustedStart = if (targetTrack != null) {
            playable.indexOfFirst { it.id == targetTrack.id }.coerceAtLeast(0)
        } else {
            0
        }
        serverSessionSyncGen.incrementAndGet()
        jamHostPlayingActive = false
        jamLoadedQueueSignature = null
        jamLoadedIndex = -1
        mediaBridge.playQueue(
            tracks = playable,
            startIndex = adjustedStart,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
        )
    }

    /**
     * Enqueues the full pending discovery triage deck starting at [card], or toggles play/pause
     * if [card] is already active inside the Discovery Triage queue so playback resumes in place.
     */
    fun playTriageFrom(card: TriageCardItem) {
        val selected = card.track ?: run {
            showNotice("Track is not indexed in Navidrome yet.")
            return
        }
        val currentState = _uiState.value
        val offlineIds = currentState.offlineTrackIds
        val allDeck = currentState.triageDeck.mapNotNull { it.track }
        val playableDeck = if (currentState.config.offlineOnly) {
            allDeck.filter { offlineIds.contains(it.id) }
        } else {
            allDeck
        }
        if (currentState.playback.currentTrackId == selected.id) {
            if (currentState.playback.isPlaying) {
                mediaBridge.togglePlayPause()
                return
            }
            if (currentState.playback.sourceLabel == "Discovery Triage" &&
                (currentState.queueTracks.size > 1 || playableDeck.size <= 1)
            ) {
                mediaBridge.togglePlayPause()
                return
            }
        }
        if (playableDeck.isEmpty()) {
            if (currentState.config.offlineOnly) {
                showNotice("No offline-cached tracks in this list")
            } else {
                playTrack(selected, sourceLabel = "Discovery Triage")
            }
            return
        }
        val startIndex = playableDeck.indexOfFirst { it.id == selected.id }
        if (startIndex < 0) {
            playTrack(selected, sourceLabel = "Discovery Triage")
            return
        }
        playQueue(
            tracks = playableDeck,
            startIndex = startIndex,
            sourceLabel = "Discovery Triage",
        )
    }

    fun playContainer(mediaId: String, title: String? = null) {
        serverSessionSyncGen.incrementAndGet()
        jamHostPlayingActive = false
        jamLoadedQueueSignature = null
        jamLoadedIndex = -1
        mediaBridge.playContainer(mediaId, title)
    }

    /**
     * Plays a contextual or seasonal mix: uses its synced Navidrome playlist when available,
     * otherwise fetches the materialized mix playlist via `/api/discovery/contextual-mixes/playlist`
     * so Moment Mixes (`Drive`, `Morning`, `Focus`, `Late Night`) never fall back to `for_you:triage`.
     */
    fun playContextualMix(mix: ContextualMixUi) {
        val syncedId = mix.navidromePlaylistId
        if (!syncedId.isNullOrBlank()) {
            playContainer("${AutoBrowseTree.PREFIX_PLAYLIST}$syncedId", mix.title)
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            // Offline fallback: look for a local playlist matching the slug or title
            val localMatch = _uiState.value.playlists.firstOrNull { pl ->
                pl.slug.equals(mix.slug, ignoreCase = true) || pl.name.equals(mix.title, ignoreCase = true)
            }
            if (localMatch != null) {
                playContainer("${AutoBrowseTree.PREFIX_PLAYLIST}${localMatch.id}", mix.title)
            } else {
                showNotice("Go online or pin ${mix.title} to play offline")
            }
            return
        }

        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            apiClient.fetchContextualMixPlaylist(cfg, mix.slug).fold(
                onSuccess = { mixTracks ->
                    if (mixTracks.isEmpty()) {
                        showNotice("${mix.title} has no playable tracks yet")
                        return@fold
                    }
                    val ids = mixTracks.map { it.songId }
                    val localById = withContext(Dispatchers.IO) {
                        runCatching { core.getTracksByIds(ids) }
                            .getOrDefault(emptyList())
                            .associateBy { it.id }
                    }
                    val resolved = mixTracks.map { mt ->
                        localById[mt.songId]?.let { local ->
                            if (!mt.owned && !local.isDiscovery && !local.starred) {
                                local.copy(isDiscovery = true)
                            } else {
                                local
                            }
                        } ?: FfiTrack(
                            id = mt.songId,
                            title = mt.title,
                            artistId = null,
                            artistName = mt.artist,
                            albumId = null,
                            albumName = mt.album.orEmpty(),
                            trackNumber = null,
                            discNumber = null,
                            durationSecs = mt.durationSecs ?: 0L,
                            year = null,
                            genre = null,
                            bitRate = null,
                            suffix = null,
                            contentType = null,
                            sizeBytes = null,
                            coverArtId = mt.songId.takeIf { it.isNotBlank() },
                            path = null,
                            starred = mt.starred,
                            userRating = mt.rating.toLong(),
                            playCount = 0L,
                            lastPlayedAt = null,
                            musicbrainzId = null,
                            isDiscovery = !mt.owned,
                            updatedAt = 0L,
                        )
                    }
                    playQueue(resolved, startIndex = 0, sourceLabel = mix.title)
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Failed to load ${mix.title}", isError = true)
                },
            )
        }
    }

    fun togglePlayPause() = mediaBridge.togglePlayPause()
    fun skipNext() {
        val pb = _uiState.value.playback
        val posMs = mediaBridge.currentPositionMs.takeIf { it > 0L } ?: _uiState.value.livePositionMs
        val durMs = pb.durationMs
        val songId = pb.currentTrackId?.takeIf { it.isNotBlank() }
        val genre = _uiState.value.currentTrackDetails?.genre
        val shouldSendQuickSkip = songId != null &&
            pb.title.isNotBlank() &&
            pb.artist.isNotBlank() &&
            posMs in 1_000L..19_999L &&
            durMs >= 30_000L
        mediaBridge.skipNext()
        if (shouldSendQuickSkip) {
            submitPlaybackFeedback(
                songId = songId,
                artist = pb.artist,
                track = pb.title,
                genre = genre,
                signal = PlaybackFeedbackSignal.QUICK_SKIP,
            )
        }
    }
    fun skipPrevious() = mediaBridge.skipPrevious()
    fun seekTo(positionMs: Long) = mediaBridge.seekTo(positionMs)
    fun playQueueIndex(index: Int) = mediaBridge.playQueueIndex(index)
    fun removeQueueItemAt(index: Int) = mediaBridge.removeQueueItemAt(index)
    fun moveQueueItem(fromIndex: Int, toIndex: Int) = mediaBridge.moveQueueItem(fromIndex, toIndex)
    fun clearQueue() {
        serverSessionSyncGen.incrementAndGet()
        serverSessionPushJob?.cancel()
        serverSessionPushJob = null
        pendingServerSyncPayload.set(null)
        mediaBridge.clearQueue()
        _uiState.update {
            it.copy(
                showQueueSheet = false,
                showNowPlayingSheet = false,
            )
        }
        val cfg = _uiState.value.config
        if (cfg.isConfigured && !cfg.offlineOnly) {
            viewModelScope.launch {
                runCatching {
                    apiClient.putPlaybackSession(
                        config = cfg,
                        queue = emptyList(),
                        currentIndex = 0,
                        positionMs = 0L,
                        isPlaying = false,
                        sourceLabel = null,
                        deviceName = "Android",
                        updatedAt = System.currentTimeMillis(),
                    )
                }
            }
        }
        showNotice("Queue cleared")
    }
    fun toggleShuffle() = mediaBridge.toggleShuffle()
    fun cycleRepeatMode() = mediaBridge.cycleRepeatMode()
    fun setAutoContinueEnabled(enabled: Boolean) {
        playbackPrefs.edit().putBoolean(KEY_AUTO_CONTINUE_ENABLED, enabled).apply()
        _uiState.update { it.copy(autoContinueEnabled = enabled) }
        if (enabled) {
            lastAutoContinueKey = null
            maybeAutoContinueQueue()
        } else {
            autoContinueJob?.cancel()
            autoContinueJob = null
        }
    }

    fun toggleAutoContinue() {
        setAutoContinueEnabled(!_uiState.value.autoContinueEnabled)
    }

    private fun maybeAutoContinueQueue() {
        val state = _uiState.value
        if (!state.autoContinueEnabled) return
        val cfg = state.config
        if (cfg.offlineOnly || !cfg.isConfigured) return
        if (state.repeatMode != Player.REPEAT_MODE_OFF) return
        if (state.jamRoom != null) return

        val queueIds = mediaBridge.getQueueTrackIds()
            .ifEmpty { state.playback.queueTrackIds }
            .filter { it.isNotBlank() }
        if (queueIds.isEmpty()) return

        val rawIdx = if (mediaBridge.mediaItemCount > 0) {
            mediaBridge.currentMediaItemIndex
        } else {
            state.playback.currentIndex
        }
        val curIndex = rawIdx.coerceIn(0, queueIds.lastIndex)
        val remainingAfterCurrent = queueIds.size - 1 - curIndex
        if (remainingAfterCurrent > 1) {
            lastAutoContinueKey = null
            return
        }

        val triggerKey = "${queueIds[curIndex]}:$curIndex:${queueIds.size}"
        if (autoContinueJob?.isActive == true || triggerKey == lastAutoContinueKey) return
        lastAutoContinueKey = triggerKey

        val recentSongIds = queueIds.subList(0, curIndex + 1).takeLast(10)
        val excludeSongIds = queueIds.distinct()
        val fallbackSourceLabel = state.playback.sourceLabel?.takeIf { it.isNotBlank() }

        autoContinueJob = viewModelScope.launch {
            val result = apiClient.continueQueue(
                config = cfg,
                recentSongIds = recentSongIds,
                excludeSongIds = excludeSongIds,
                limit = AUTO_CONTINUE_LIMIT,
            )
            val response = result.getOrNull() ?: return@launch
            if (!response.ok || response.tracks.isEmpty()) return@launch

            val latest = _uiState.value
            if (!latest.autoContinueEnabled ||
                latest.config.offlineOnly ||
                !latest.config.isConfigured ||
                latest.repeatMode != Player.REPEAT_MODE_OFF ||
                latest.jamRoom != null
            ) {
                return@launch
            }

            val core = SoulbeetCoreProvider.getOrNull()
            val ids = response.tracks.map { it.id }.filter { it.isNotBlank() }
            val localById = if (core != null && ids.isNotEmpty()) {
                withContext(Dispatchers.IO) {
                    runCatching { core.getTracksByIds(ids) }
                        .getOrDefault(emptyList())
                        .associateBy { it.id }
                }
            } else {
                emptyMap()
            }
            val resolvedTracks = response.tracks.map { dto ->
                localById[dto.id] ?: dto.toFfiTrack()
            }
            val effectiveSourceLabel = fallbackSourceLabel
                ?: response.seedSummary.takeIf { it.isNotBlank() }
                ?: "Auto-Continue Radio"

            withContext(Dispatchers.Main.immediate) {
                val appended = mediaBridge.appendTracksToQueue(
                    tracks = resolvedTracks,
                    offlineIds = _uiState.value.offlineTrackIds,
                    sourceLabel = effectiveSourceLabel,
                )
                if (appended > 0) {
                    lastAutoContinueKey = null
                }
            }
        }
    }
    fun startTrackRadio() {
        val state = _uiState.value
        val activeTrack = state.currentTrackDetails
            ?: state.queueTracks.getOrNull(state.playback.currentIndex)
            ?: state.playback.currentTrackId?.takeIf { it.isNotBlank() }?.let { id ->
                FfiTrack(
                    id = id,
                    title = state.playback.title,
                    artistId = null,
                    artistName = state.playback.artist,
                    albumId = null,
                    albumName = state.playback.album,
                    trackNumber = null,
                    discNumber = null,
                    durationSecs = (state.playback.durationMs / 1_000L).coerceAtLeast(0L),
                    year = null,
                    genre = null,
                    bitRate = null,
                    suffix = null,
                    contentType = null,
                    sizeBytes = null,
                    coverArtId = state.playback.coverArtId,
                    path = null,
                    starred = state.playback.isStarred,
                    userRating = state.playback.userRating.toLong(),
                    playCount = 0L,
                    lastPlayedAt = null,
                    musicbrainzId = null,
                    isDiscovery = state.playback.isPendingDiscovery,
                    updatedAt = 0L,
                )
            }
        if (activeTrack != null) {
            startTrackRadio(activeTrack)
        } else {
            viewModelScope.launch {
                mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_START_RADIO)
            }
            showNotice("Starting track radio…")
        }
    }

    /**
     * Starts Hybrid Radio seeded from a library entity (`album`, `artist`, `playlist`, or `track`).
     */
    fun startEntityRadio(seedType: String, seedId: String, label: String) {
        val normalizedType = seedType.trim().lowercase(java.util.Locale.ROOT)
        val normalizedId = seedId.trim()
        if (normalizedType.isBlank() || normalizedId.isBlank()) return

        radioPrefetchJob?.cancel()
        val gen = radioGen.incrementAndGet()
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect to Soulbeet to start Radio")
            return
        }

        val cleanLabel = label.trim().ifBlank {
            normalizedType.replaceFirstChar { it.uppercaseChar() }
        }
        showNotice("Building $cleanLabel Radio…")
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            val result = apiClient.startEntityRadio(
                config = cfg,
                seedType = normalizedType,
                seedId = normalizedId,
                label = cleanLabel,
                limit = 20,
            )
            if (radioGen.get() != gen) return@launch

            result.fold(
                onSuccess = { response ->
                    val started = launchSeedRadioResponse(
                        gen = gen,
                        core = core,
                        response = response,
                        fallbackLabel = cleanLabel,
                        noticePrefix = "$cleanLabel Radio",
                    )
                    if (!started) {
                        showNotice("No radio tracks found for $cleanLabel")
                    }
                },
                onFailure = { err ->
                    showNotice(
                        err.localizedMessage ?: "Failed to start $cleanLabel Radio",
                        isError = true,
                    )
                },
            )
        }
    }

    /**
     * Starts Hybrid Track Radio seeded from [track]:
     * - Offline / unconfigured: builds a local library radio queue around [track.artistName].
     * - Online: calls `POST /api/radio/start`, starts immediate zero-wait playback of `owned_tracks`,
     *   and acquires `prefetch_candidates` in the background, interleaving ready tracks into the active queue.
     */
    fun startTrackRadio(track: FfiTrack) {
        radioPrefetchJob?.cancel()
        val gen = radioGen.incrementAndGet()
        val cfg = _uiState.value.config
        val offlineIds = _uiState.value.offlineTrackIds

        if (cfg.offlineOnly || !cfg.isConfigured) {
            viewModelScope.launch {
                startLocalArtistRadio(track, cfg.offlineOnly, offlineIds)
            }
            return
        }

        showNotice("Building Track Radio from ${track.artistName.ifBlank { track.title }}…")
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            val result = apiClient.startSeedRadio(
                config = cfg,
                seedSongId = track.id.takeIf { it.isNotBlank() },
                seedArtist = track.artistName.takeIf { it.isNotBlank() },
                seedTrack = track.title.takeIf { it.isNotBlank() },
                limit = 25,
                seedType = if (track.id.isNotBlank()) "track" else null,
                seedId = track.id.takeIf { it.isNotBlank() },
            )
            if (radioGen.get() != gen) return@launch

            result.fold(
                onSuccess = { response ->
                    val started = launchSeedRadioResponse(
                        gen = gen,
                        core = core,
                        response = response,
                        fallbackLabel = track.artistName,
                        noticePrefix = "Track Radio",
                    )
                    if (!started) {
                        startLocalArtistRadio(track, offlineOnly = false, offlineIds = offlineIds)
                    }
                },
                onFailure = { err ->
                    val startedLocal = startLocalArtistRadio(track, cfg.offlineOnly, offlineIds)
                    if (!startedLocal) {
                        showNotice(
                            err.localizedMessage ?: "Failed to start Track Radio",
                            isError = true,
                        )
                    }
                },
            )
        }
    }

    private suspend fun launchSeedRadioResponse(
        gen: Long,
        core: CoreClient?,
        response: SeedRadioResponseUi,
        fallbackLabel: String,
        noticePrefix: String,
    ): Boolean {
        val ownedIds = response.ownedTracks.map { it.songId }
        val localById = if (core != null && ownedIds.isNotEmpty()) {
            withContext(Dispatchers.IO) {
                runCatching { core.getTracksByIds(ownedIds) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
            }
        } else {
            emptyMap()
        }
        val resolvedOwned = response.ownedTracks.map { seedItem ->
            localById[seedItem.songId] ?: seedRadioTrackToFfi(seedItem)
        }
        if (resolvedOwned.isEmpty() && response.prefetchCandidates.isEmpty()) {
            return false
        }

        val labelBase = response.seedLabel.ifBlank { fallbackLabel }.ifBlank { "Seed" }
        val sourceLabel = if (labelBase.endsWith("Radio", ignoreCase = true)) {
            labelBase
        } else {
            "$labelBase Radio"
        }
        var startedQueue = false

        if (resolvedOwned.isNotEmpty()) {
            playQueue(
                tracks = resolvedOwned,
                startIndex = 0,
                sourceLabel = sourceLabel,
            )
            startedQueue = true
        }

        showNotice(
            "$noticePrefix: ${resolvedOwned.size} library + ${response.prefetchCandidates.size} discovery tracks",
        )

        if (response.prefetchCandidates.isNotEmpty()) {
            val seenIds = resolvedOwned.mapTo(HashSet()) { it.id }
            radioPrefetchJob = viewModelScope.launch {
                var interleaveOffset = 1
                for (candidate in response.prefetchCandidates) {
                    if (!isActive || radioGen.get() != gen) break
                    val liveCfg = _uiState.value.config
                    if (liveCfg.offlineOnly || !liveCfg.isConfigured) break

                    val acquiredId = acquireCandidateSongId(
                        cfg = liveCfg,
                        artist = candidate.artist,
                        title = candidate.track,
                        album = candidate.album,
                        mbid = candidate.mbid,
                    ) ?: continue

                    if (!isActive || radioGen.get() != gen) break
                    if (!seenIds.add(acquiredId)) continue

                    val acquiredTrack = resolveAcquiredRadioTrack(
                        core = SoulbeetCoreProvider.getOrNull(),
                        songId = acquiredId,
                        artist = candidate.artist,
                        title = candidate.track,
                        album = candidate.album,
                    )
                    if (!isActive || radioGen.get() != gen) break

                    withContext(Dispatchers.Main) {
                        if (radioGen.get() != gen) return@withContext
                        if (!startedQueue) {
                            playQueue(
                                tracks = listOf(acquiredTrack),
                                startIndex = 0,
                                sourceLabel = sourceLabel,
                            )
                            startedQueue = true
                        } else if (_uiState.value.playback.sourceLabel == sourceLabel) {
                            val insertAt = (mediaBridge.currentMediaItemIndex + interleaveOffset)
                                .coerceAtMost(mediaBridge.mediaItemCount)
                            mediaBridge.insertTrackIntoQueue(
                                index = insertAt,
                                track = acquiredTrack,
                                isOfflineCached = _uiState.value.offlineTrackIds.contains(acquiredTrack.id),
                                sourceLabel = sourceLabel,
                            )
                            interleaveOffset += 2
                        }
                    }
                }
                refreshLibrarySnapshot()
            }
        }
        return true
    }

    private suspend fun startLocalArtistRadio(
        seedTrack: FfiTrack,
        offlineOnly: Boolean,
        offlineIds: Set<String>,
    ): Boolean {
        val core = SoulbeetCoreProvider.getOrNull() ?: return false
        val artistQuery = seedTrack.artistName.trim()
        val matches = withContext(Dispatchers.IO) {
            val page = if (artistQuery.isNotEmpty()) {
                runCatching {
                    core.listTracks(
                        query = artistQuery,
                        sort = FfiTrackSort.TITLE,
                        ascending = true,
                        offlineOnly = offlineOnly,
                        starredOnly = false,
                        limit = 50u,
                        offset = 0u,
                    )
                }.getOrNull()
            } else {
                null
            }
            val artistTracks = page?.tracks.orEmpty()
                .filter { t ->
                    t.id != seedTrack.id &&
                        (!offlineOnly || offlineIds.contains(t.id))
                }
                .shuffled()
                .take(24)
            buildList {
                if (!offlineOnly || offlineIds.contains(seedTrack.id)) {
                    add(seedTrack)
                }
                addAll(artistTracks)
            }
        }
        if (matches.isEmpty()) {
            showNotice("No offline-cached tracks by ${seedTrack.artistName} found")
            return false
        }
        val label = "${seedTrack.artistName.ifBlank { seedTrack.title }} Radio"
        playQueue(matches, startIndex = 0, sourceLabel = label)
        showNotice("Local Radio: ${matches.size} library tracks")
        return true
    }

    private suspend fun acquireCandidateSongId(
        cfg: PersistedAppConfig,
        artist: String,
        title: String,
        album: String?,
        mbid: String?,
    ): String? {
        return when (val outcome = apiClient.acquireAndPlay(cfg, artist, title, album, mbid, null)) {
            is AcquireAndPlayOutcome.AlreadyOwned -> outcome.songId.takeIf { it.isNotBlank() }
            is AcquireAndPlayOutcome.Queued -> {
                val terminal = apiClient.observeAcquireAndPlay(
                    config = cfg,
                    requestId = outcome.requestId,
                    timeoutMs = 90_000L,
                    onStage = {},
                )
                (terminal as? AcquireWsEvent.Ready)?.songId?.takeIf { it.isNotBlank() }
            }
            is AcquireAndPlayOutcome.Failed -> null
        }
    }

    private suspend fun resolveAcquiredRadioTrack(
        core: CoreClient?,
        songId: String,
        artist: String,
        title: String,
        album: String?,
    ): FfiTrack {
        val local = withContext(Dispatchers.IO) {
            core?.getTrack(songId) ?: run {
                runCatching { core?.syncNow(forceFull = false) }
                core?.getTrack(songId)
            }
        }
        return local ?: FfiTrack(
            id = songId,
            title = title,
            artistId = null,
            artistName = artist,
            albumId = null,
            albumName = album.orEmpty(),
            trackNumber = null,
            discNumber = null,
            durationSecs = 0L,
            year = null,
            genre = null,
            bitRate = null,
            suffix = null,
            contentType = null,
            sizeBytes = null,
            coverArtId = songId,
            path = null,
            starred = false,
            userRating = 0L,
            playCount = 0L,
            lastPlayedAt = null,
            musicbrainzId = null,
            isDiscovery = true,
            updatedAt = 0L,
        )
    }

    private fun seedRadioTrackToFfi(track: SeedRadioTrackUi): FfiTrack = FfiTrack(
        id = track.songId,
        title = track.title,
        artistId = null,
        artistName = track.artist,
        albumId = null,
        albumName = track.album.orEmpty(),
        trackNumber = null,
        discNumber = null,
        durationSecs = track.durationSecs ?: 0L,
        year = null,
        genre = null,
        bitRate = null,
        suffix = null,
        contentType = null,
        sizeBytes = null,
        coverArtId = track.songId.takeIf { it.isNotBlank() },
        path = null,
        starred = track.starred,
        userRating = track.rating.toLong(),
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        updatedAt = 0L,
    )

    // =========================================================================
    // Soulbeet Jams (Collaborative Listening Rooms)
    // =========================================================================

    fun setShowJamSheet(show: Boolean) {
        _uiState.update {
            it.copy(
                showJamSheet = show,
                jamError = if (show) it.jamError else null,
            )
        }
        if (show) {
            refreshActiveJams()
        }
    }

    fun refreshActiveJams() {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) {
            _uiState.update { it.copy(activeJams = emptyList()) }
            return
        }
        viewModelScope.launch {
            apiClient.listActiveJams(cfg).fold(
                onSuccess = { jams ->
                    _uiState.update { it.copy(activeJams = jams, jamError = null) }
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(jamError = err.localizedMessage ?: "Failed to load active Jams")
                    }
                },
            )
        }
    }

    fun createJam(isPublic: Boolean = true, guestsCanControl: Boolean = true) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) {
            showNotice("Connect online to start a Jam", isError = true)
            return
        }
        if (_uiState.value.jamLoading) return
        _uiState.update { it.copy(jamLoading = true, jamError = null) }
        viewModelScope.launch {
            apiClient.createJam(cfg, isPublic = isPublic, guestsCanControl = guestsCanControl).fold(
                onSuccess = { room ->
                    jamUserLeftOrEnded = false
                    jamClockOffsetMs = 0L
                    jamLoadedQueueSignature = null
                    jamLoadedIndex = -1
                    jamHostPlayingActive = false
                    _uiState.update {
                        it.copy(
                            jamRoom = room,
                            jamListeningLocally = false,
                            jamLoading = false,
                            jamError = null,
                        )
                    }
                    connectJamWebSocket(room.roomId)
                    showNotice("Jam started · Code ${room.code}")
                },
                onFailure = { err ->
                    val msg = err.localizedMessage ?: "Could not create Jam"
                    _uiState.update { it.copy(jamLoading = false, jamError = msg) }
                    showNotice(msg, isError = true)
                },
            )
        }
    }

    fun joinJam(code: String) {
        val cfg = _uiState.value.config
        val cleanCode = code.trim().uppercase()
        if (!cfg.isConfigured || cfg.offlineOnly) {
            showNotice("Connect online to join a Jam", isError = true)
            return
        }
        if (cleanCode.isEmpty()) {
            _uiState.update { it.copy(jamError = "Enter a Jam join code") }
            return
        }
        if (_uiState.value.jamLoading) return
        _uiState.update { it.copy(jamLoading = true, jamError = null) }
        viewModelScope.launch {
            apiClient.joinJam(cfg, cleanCode).fold(
                onSuccess = { room ->
                    jamUserLeftOrEnded = false
                    jamClockOffsetMs = 0L
                    jamLoadedQueueSignature = null
                    jamLoadedIndex = -1
                    jamHostPlayingActive = false
                    val isHost = room.isHost(cfg.username)
                    if (!isHost) {
                        mediaBridge.pause()
                    }
                    _uiState.update {
                        it.copy(
                            jamRoom = room,
                            jamListeningLocally = false,
                            jamLoading = false,
                            jamError = null,
                        )
                    }
                    connectJamWebSocket(room.roomId)
                    showNotice("Joined Jam ${room.code}")
                },
                onFailure = { err ->
                    val msg = err.localizedMessage ?: "Could not join Jam"
                    _uiState.update { it.copy(jamLoading = false, jamError = msg) }
                    showNotice(msg, isError = true)
                },
            )
        }
    }

    fun leaveJam() {
        val room = _uiState.value.jamRoom ?: return
        val cfg = _uiState.value.config
        _uiState.update { it.copy(jamLoading = true, jamError = null) }
        viewModelScope.launch {
            apiClient.leaveJam(cfg, room.roomId)
            closeJamWebSocket(userInitiated = true)
            _uiState.update {
                it.copy(
                    jamRoom = null,
                    jamListeningLocally = false,
                    jamLoading = false,
                    jamError = null,
                )
            }
            refreshActiveJams()
            showNotice("Left Jam")
        }
    }

    fun endJam() {
        val room = _uiState.value.jamRoom ?: return
        val cfg = _uiState.value.config
        _uiState.update { it.copy(jamLoading = true, jamError = null) }
        viewModelScope.launch {
            apiClient.endJam(cfg, room.roomId).fold(
                onSuccess = {
                    closeJamWebSocket(userInitiated = true)
                    _uiState.update {
                        it.copy(
                            jamRoom = null,
                            jamListeningLocally = false,
                            jamLoading = false,
                            jamError = null,
                        )
                    }
                    refreshActiveJams()
                    showNotice("Jam ended")
                },
                onFailure = { err ->
                    val msg = err.localizedMessage ?: "Could not end Jam"
                    _uiState.update { it.copy(jamLoading = false, jamError = msg) }
                    showNotice(msg, isError = true)
                },
            )
        }
    }

    fun toggleJamListeningLocally(enabled: Boolean) {
        val room = _uiState.value.jamRoom ?: return
        val cfg = _uiState.value.config
        if (room.isHost(cfg.username)) return
        _uiState.update { it.copy(jamListeningLocally = enabled) }
        sendJamClientMessage(JamClientMessage.SetListeningLocally(enabled))
        if (enabled) {
            syncGuestListenTogether(room)
            startJamDriftCheckLoop()
        } else {
            jamDriftCheckJob?.cancel()
            jamDriftCheckJob = null
            jamLoadedQueueSignature = null
            jamLoadedIndex = -1
            mediaBridge.pause()
        }
    }

    fun toggleJamGuestsCanControl(enabled: Boolean) {
        val room = _uiState.value.jamRoom ?: return
        val cfg = _uiState.value.config
        if (!room.isHost(cfg.username)) return
        sendJamClientMessage(JamClientMessage.SetGuestsCanControl(enabled))
    }

    fun queueCurrentTrackToJam() {
        val state = _uiState.value
        val pb = state.playback
        val songId = pb.currentTrackId?.takeIf { it.isNotBlank() } ?: run {
            showNotice("No active track to queue")
            return
        }
        val details = state.currentTrackDetails ?: state.queueTracks.getOrNull(pb.currentIndex)
        val input = JamQueueItemInputUi(
            songId = songId,
            title = details?.title?.takeIf { it.isNotBlank() } ?: pb.title,
            artist = details?.artistName?.takeIf { it.isNotBlank() } ?: pb.artist,
            album = details?.albumName?.takeIf { it.isNotBlank() } ?: pb.album,
            durationSecs = details?.durationSecs?.takeIf { it > 0L }
                ?: (pb.durationMs / 1_000L).takeIf { it > 0L },
            coverArtUrl = (details?.coverArtId ?: pb.coverArtId)?.takeIf { it.isNotBlank() }
                ?.let { "/api/cover-art/$it" },
        )
        if (sendJamClientMessage(JamClientMessage.QueueAdd(input))) {
            showNotice("Added \"${input.title}\" to Jam")
        }
    }

    fun addTrackToJam(track: FfiTrack) {
        val room = _uiState.value.jamRoom
        if (room == null) {
            showNotice("Join or start a Jam first")
            return
        }
        val input = JamQueueItemInputUi(
            songId = track.id,
            title = track.title,
            artist = track.artistName,
            album = track.albumName,
            durationSecs = track.durationSecs.takeIf { it > 0L },
            coverArtUrl = track.coverArtId?.takeIf { it.isNotBlank() }?.let { "/api/cover-art/$it" },
        )
        if (sendJamClientMessage(JamClientMessage.QueueAdd(input))) {
            showNotice("Added \"${track.title}\" to Jam")
        }
    }

    fun removeJamQueueItem(itemId: String) {
        sendJamClientMessage(JamClientMessage.QueueRemove(itemId))
    }

    fun sendJamPlaybackAction(action: JamPlaybackAction) {
        val room = _uiState.value.jamRoom ?: return
        val cfg = _uiState.value.config
        if (!room.canControlPlayback(cfg.username)) {
            showNotice("Host has restricted playback controls")
            return
        }
        if (room.isHost(cfg.username) &&
            (action is JamPlaybackAction.Play || action is JamPlaybackAction.JumpTo || action is JamPlaybackAction.TogglePlay)
        ) {
            jamHostPlayingActive = true
        }
        sendJamClientMessage(JamClientMessage.PlaybackControl(action))
    }

    private fun sendJamClientMessage(message: JamClientMessage): Boolean {
        val ws = jamWebSocket
        if (ws == null) {
            _uiState.update { it.copy(jamError = "Jam WebSocket is disconnected") }
            return false
        }
        return apiClient.sendJamMessage(ws, message)
    }

    private fun connectJamWebSocket(roomId: String) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly || jamUserLeftOrEnded) return
        jamReconnectJob?.cancel()
        jamPingJob?.cancel()
        jamWebSocket?.close(1000, "reconnect")
        jamWebSocket = null

        val gen = jamWsGen.incrementAndGet()
        val socket = runCatching {
            apiClient.openJamWebSocket(
                config = cfg,
                roomId = roomId,
                listener = object : JamWsListener {
                    override fun onOpen() {
                        if (jamWsGen.get() != gen) return
                        jamReconnectAttempt = 0
                        viewModelScope.launch {
                            _uiState.update { it.copy(jamError = null) }
                            sendJamClientMessage(JamClientMessage.Ping(System.currentTimeMillis()))
                            startJamPingLoop(gen)
                        }
                    }

                    override fun onEvent(event: JamServerEvent) {
                        if (jamWsGen.get() != gen) return
                        viewModelScope.launch {
                            handleJamServerEvent(event)
                        }
                    }

                    override fun onFailure(error: Throwable, httpStatus: Int?) {
                        if (jamWsGen.get() != gen) return
                        viewModelScope.launch {
                            jamPingJob?.cancel()
                            jamWebSocket = null
                            if (httpStatus in setOf(403, 404, 409, 410)) {
                                closeJamWebSocket(userInitiated = true)
                                _uiState.update {
                                    it.copy(
                                        jamRoom = null,
                                        jamListeningLocally = false,
                                        jamLoading = false,
                                        jamError = null,
                                    )
                                }
                                refreshActiveJams()
                                showNotice("Jam ended")
                            } else if (!jamUserLeftOrEnded && _uiState.value.jamRoom?.roomId == roomId) {
                                scheduleJamReconnect(roomId)
                            }
                        }
                    }

                    override fun onClosed(code: Int, reason: String) {
                        if (jamWsGen.get() != gen) return
                        viewModelScope.launch {
                            jamPingJob?.cancel()
                            jamWebSocket = null
                            if (!jamUserLeftOrEnded && _uiState.value.jamRoom?.roomId == roomId) {
                                scheduleJamReconnect(roomId)
                            }
                        }
                    }
                },
            )
        }.getOrNull()
        jamWebSocket = socket
    }

    private fun startJamPingLoop(gen: Long) {
        jamPingJob?.cancel()
        jamPingJob = viewModelScope.launch {
            while (isActive && jamWsGen.get() == gen && _uiState.value.jamRoom != null) {
                delay(10_000L)
                sendJamClientMessage(JamClientMessage.Ping(System.currentTimeMillis()))
            }
        }
    }

    private fun scheduleJamReconnect(roomId: String) {
        if (jamReconnectJob?.isActive == true) return
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly || jamUserLeftOrEnded) return
        val backoffMs = (1_000L shl jamReconnectAttempt.coerceAtMost(4)).coerceAtMost(15_000L)
        jamReconnectAttempt++
        jamReconnectJob = viewModelScope.launch {
            delay(backoffMs)
            val activeRoom = _uiState.value.jamRoom
            if (!jamUserLeftOrEnded && activeRoom?.roomId == roomId && !_uiState.value.config.offlineOnly) {
                connectJamWebSocket(roomId)
            }
        }
    }

    private fun closeJamWebSocket(userInitiated: Boolean) {
        if (userInitiated) {
            jamUserLeftOrEnded = true
        }
        jamWsGen.incrementAndGet()
        jamPingJob?.cancel()
        jamPingJob = null
        jamReconnectJob?.cancel()
        jamReconnectJob = null
        jamDriftCheckJob?.cancel()
        jamDriftCheckJob = null
        jamHostSyncJob?.cancel()
        jamHostSyncJob = null
        jamWebSocket?.close(1000, "closed")
        jamWebSocket = null
        jamLoadedQueueSignature = null
        jamLoadedIndex = -1
        jamHostPlayingActive = false
    }

    private fun handleJamServerEvent(event: JamServerEvent) {
        val currentRoom = _uiState.value.jamRoom
        val cfg = _uiState.value.config
        when (event) {
            is JamServerEvent.Pong -> {
                val nowMs = System.currentTimeMillis()
                val rttMs = (nowMs - event.clientTsMs).coerceAtLeast(0L)
                val estimatedServerNow = event.serverTsMs + (rttMs / 2L)
                jamClockOffsetMs = estimatedServerNow - nowMs
            }

            is JamServerEvent.RoomSnapshot -> {
                val room = event.room
                val me = room.memberForUsername(cfg.username)
                val listenLocally = if (room.isHost(cfg.username)) {
                    false
                } else {
                    me?.listeningLocally ?: _uiState.value.jamListeningLocally
                }
                _uiState.update {
                    it.copy(
                        jamRoom = room,
                        jamListeningLocally = listenLocally,
                        jamError = null,
                    )
                }
                syncPlayerToJamRoom(room)
            }

            is JamServerEvent.MemberJoined -> {
                if (currentRoom == null) return
                val updatedMembers = currentRoom.members
                    .filterNot { it.userId == event.member.userId } + event.member
                _uiState.update { it.copy(jamRoom = currentRoom.copy(members = updatedMembers)) }
            }

            is JamServerEvent.MemberLeft -> {
                if (currentRoom == null) return
                val updatedMembers = currentRoom.members.filterNot { it.userId == event.userId }
                _uiState.update { it.copy(jamRoom = currentRoom.copy(members = updatedMembers)) }
            }

            is JamServerEvent.QueueUpdated -> {
                if (currentRoom == null) return
                val updated = currentRoom.copy(queue = event.queue)
                _uiState.update { it.copy(jamRoom = updated) }
                syncPlayerToJamRoom(updated)
            }

            is JamServerEvent.PlaybackUpdated -> {
                if (currentRoom == null) return
                val updated = currentRoom.copy(playback = event.playback)
                _uiState.update { it.copy(jamRoom = updated) }
                syncPlayerToJamRoom(updated)
            }

            is JamServerEvent.RoomClosed -> {
                closeJamWebSocket(userInitiated = true)
                _uiState.update {
                    it.copy(
                        jamRoom = null,
                        jamListeningLocally = false,
                        jamLoading = false,
                        jamError = null,
                    )
                }
                refreshActiveJams()
                showNotice("Jam ended: ${event.reason}")
            }

            is JamServerEvent.Error -> {
                _uiState.update { it.copy(jamError = event.message) }
                showNotice(event.message, isError = true)
            }
        }
    }

    private fun syncPlayerToJamRoom(room: JamRoomUi) {
        val cfg = _uiState.value.config
        if (room.isHost(cfg.username)) {
            syncHostPlayerToJamRoom(room)
        } else if (_uiState.value.jamListeningLocally) {
            syncGuestListenTogether(room)
        }
    }

    private fun syncHostPlayerToJamRoom(room: JamRoomUi) {
        if (room.queue.isEmpty()) {
            if (jamHostPlayingActive) {
                jamHostPlayingActive = false
                jamLoadedQueueSignature = null
                jamLoadedIndex = -1
                jamHostSyncJob?.cancel()
                mediaBridge.pause()
            }
            return
        }
        val playback = room.playback
        if (!jamHostPlayingActive && !playback.isPlaying) return
        jamHostPlayingActive = true

        val sig = room.queue.joinToString("|") { "${it.id}:${it.songId}" }
        val targetIdx = playback.currentIndex.coerceIn(0, room.queue.lastIndex)
        val baseUrl = _uiState.value.config.serverUrl
        jamSuppressHostSyncUntilMs = System.currentTimeMillis() + 600L

        if (jamLoadedQueueSignature != sig || jamLoadedIndex != targetIdx || mediaBridge.mediaItemCount != room.queue.size) {
            val playableItems = room.queue.map { item ->
                MediaControllerBridge.JamPlayableItem(
                    songId = item.songId,
                    title = item.title,
                    artist = item.artist,
                    album = item.album,
                    durationSecs = item.durationSecs,
                    streamUrl = SoulbeetApiClient.jamStreamUrl(baseUrl, room.roomId, item.songId),
                    coverArtUrl = resolveJamCoverArtUrl(baseUrl, item.coverArtUrl),
                )
            }
            jamLoadedQueueSignature = sig
            jamLoadedIndex = targetIdx
            mediaBridge.playJamQueue(
                items = playableItems,
                startIndex = targetIdx,
                startPositionMs = playback.positionMs.coerceAtLeast(0L),
                autoPlay = playback.isPlaying,
            )
        } else {
            mediaBridge.setPlaying(playback.isPlaying)
            val drift = kotlin.math.abs(mediaBridge.currentPositionMs - playback.positionMs)
            if (drift > 750L) {
                mediaBridge.seekTo(playback.positionMs)
            }
        }
        ensureJamHostSyncLoop()
    }

    private fun ensureJamHostSyncLoop() {
        if (jamHostSyncJob?.isActive == true) return
        jamHostSyncJob = viewModelScope.launch {
            while (isActive) {
                delay(4_000L)
                val room = _uiState.value.jamRoom ?: break
                val cfg = _uiState.value.config
                if (!room.isHost(cfg.username) || !jamHostPlayingActive) break
                if (mediaBridge.isPlaying) {
                    sendJamClientMessage(
                        JamClientMessage.HostStateSync(
                            currentIndex = mediaBridge.currentMediaItemIndex,
                            isPlaying = true,
                            positionMs = mediaBridge.currentPositionMs,
                        ),
                    )
                }
            }
        }
    }

    private fun pushJamHostStateIfActive(pb: MediaPlaybackUiState) {
        val room = _uiState.value.jamRoom ?: return
        val cfg = _uiState.value.config
        if (!room.isHost(cfg.username) || !jamHostPlayingActive) return
        if (System.currentTimeMillis() < jamSuppressHostSyncUntilMs) return
        if (room.queue.isEmpty()) return
        val idx = pb.currentIndex.coerceIn(0, room.queue.lastIndex)
        jamLoadedIndex = idx
        sendJamClientMessage(
            JamClientMessage.HostStateSync(
                currentIndex = idx,
                isPlaying = pb.isPlaying,
                positionMs = _uiState.value.livePositionMs.coerceAtLeast(0L),
            ),
        )
    }

    private fun computeJamTargetPositionMs(playback: JamPlaybackStateUi): Long {
        if (!playback.isPlaying) return playback.positionMs.coerceAtLeast(0L)
        val estimatedServerNow = System.currentTimeMillis() + jamClockOffsetMs
        val elapsed = (estimatedServerNow - playback.serverTimeMs).coerceAtLeast(0L)
        return (playback.positionMs + elapsed).coerceAtLeast(0L)
    }

    private fun syncGuestListenTogether(room: JamRoomUi) {
        if (!_uiState.value.jamListeningLocally) return
        if (room.queue.isEmpty()) {
            jamLoadedQueueSignature = null
            jamLoadedIndex = -1
            mediaBridge.pause()
            return
        }
        val playback = room.playback
        val targetIdx = playback.currentIndex.coerceIn(0, room.queue.lastIndex)
        val targetPosMs = computeJamTargetPositionMs(playback)
        val sig = room.queue.joinToString("|") { "${it.id}:${it.songId}" }
        val baseUrl = _uiState.value.config.serverUrl

        if (jamLoadedQueueSignature != sig || jamLoadedIndex != targetIdx || mediaBridge.mediaItemCount != room.queue.size) {
            val playableItems = room.queue.map { item ->
                MediaControllerBridge.JamPlayableItem(
                    songId = item.songId,
                    title = item.title,
                    artist = item.artist,
                    album = item.album,
                    durationSecs = item.durationSecs,
                    streamUrl = SoulbeetApiClient.jamStreamUrl(baseUrl, room.roomId, item.songId),
                    coverArtUrl = resolveJamCoverArtUrl(baseUrl, item.coverArtUrl),
                )
            }
            jamLoadedQueueSignature = sig
            jamLoadedIndex = targetIdx
            mediaBridge.playJamQueue(
                items = playableItems,
                startIndex = targetIdx,
                startPositionMs = targetPosMs,
                autoPlay = playback.isPlaying,
            )
        } else {
            mediaBridge.setPlaying(playback.isPlaying)
            val actualPosMs = mediaBridge.currentPositionMs
            if (kotlin.math.abs(actualPosMs - targetPosMs) > 750L) {
                mediaBridge.seekTo(targetPosMs)
            }
        }
    }

    private fun startJamDriftCheckLoop() {
        jamDriftCheckJob?.cancel()
        jamDriftCheckJob = viewModelScope.launch {
            while (isActive) {
                delay(2_000L)
                val state = _uiState.value
                val room = state.jamRoom ?: break
                if (room.isHost(state.config.username) || !state.jamListeningLocally) break
                val playback = room.playback
                if (!playback.isPlaying || room.queue.isEmpty()) continue
                val targetPosMs = computeJamTargetPositionMs(playback)
                val actualPosMs = mediaBridge.currentPositionMs
                if (kotlin.math.abs(actualPosMs - targetPosMs) > 750L) {
                    mediaBridge.seekTo(targetPosMs)
                }
            }
        }
    }

    private fun resolveJamCoverArtUrl(baseUrl: String, raw: String?): String? {
        val clean = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        if (clean.startsWith("http://", ignoreCase = true) || clean.startsWith("https://", ignoreCase = true)) {
            return clean
        }
        val normalizedBase = runCatching { SoulbeetApiClient.normalizeBaseUrl(baseUrl) }.getOrNull() ?: return null
        return if (clean.startsWith("/")) "$normalizedBase$clean" else "$normalizedBase/$clean"
    }

    /**
     * Opens a dedicated Mix Detail bottom sheet showing sleeve header, Play, Shuffle,
     * steering pills (if seasonal), and full tracklist.
     */
    fun openMixDetail(mix: ContextualMixUi) {
        mixDetailJob?.cancel()
        val gen = mixDetailGen.incrementAndGet()
        _uiState.update {
            it.copy(
                selectedMixDetail = MixDetailUi(
                    mix = mix,
                    tracks = emptyList(),
                    isLoading = true,
                    error = null,
                ),
            )
        }
        mixDetailJob = viewModelScope.launch {
            val resolved = resolveMixTracks(mix)
            if (mixDetailGen.get() != gen) return@launch
            resolved.fold(
                onSuccess = { tracks ->
                    _uiState.update { state ->
                        val cur = state.selectedMixDetail ?: return@update state
                        if (cur.mix.slug != mix.slug) return@update state
                        state.copy(
                            selectedMixDetail = cur.copy(
                                tracks = tracks,
                                isLoading = false,
                                error = null,
                            ),
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { state ->
                        val cur = state.selectedMixDetail ?: return@update state
                        if (cur.mix.slug != mix.slug) return@update state
                        state.copy(
                            selectedMixDetail = cur.copy(
                                isLoading = false,
                                error = err.localizedMessage ?: "Failed to load ${mix.title}",
                            ),
                        )
                    }
                },
            )
        }
    }

    fun closeMixDetail() {
        mixDetailJob?.cancel()
        mixDetailGen.incrementAndGet()
        _uiState.update { it.copy(selectedMixDetail = null) }
    }

    fun playMixShuffled(mix: ContextualMixUi, tracks: List<FfiTrack>) {
        if (tracks.isEmpty()) {
            playContextualMix(mix)
            return
        }
        playQueue(tracks.shuffled(), startIndex = 0, sourceLabel = mix.title)
    }

    private suspend fun resolveMixTracks(mix: ContextualMixUi): Result<List<FfiTrack>> {
        val core = SoulbeetCoreProvider.getOrNull()
        val cfg = _uiState.value.config

        if (cfg.isConfigured && !cfg.offlineOnly) {
            val remote = apiClient.fetchContextualMixPlaylist(cfg, mix.slug)
            if (remote.isSuccess) {
                val mixTracks = remote.getOrDefault(emptyList())
                val ids = mixTracks.map { it.songId }
                val localById = if (core != null && ids.isNotEmpty()) {
                    withContext(Dispatchers.IO) {
                        runCatching { core.getTracksByIds(ids) }
                            .getOrDefault(emptyList())
                            .associateBy { it.id }
                    }
                } else {
                    emptyMap()
                }
                val tracks = mixTracks.map { mt ->
                    localById[mt.songId]?.let { local ->
                        if (!mt.owned && !local.isDiscovery && !local.starred) {
                            local.copy(isDiscovery = true)
                        } else {
                            local
                        }
                    } ?: FfiTrack(
                        id = mt.songId,
                        title = mt.title,
                        artistId = null,
                        artistName = mt.artist,
                        albumId = null,
                        albumName = mt.album.orEmpty(),
                        trackNumber = null,
                        discNumber = null,
                        durationSecs = mt.durationSecs ?: 0L,
                        year = null,
                        genre = null,
                        bitRate = null,
                        suffix = null,
                        contentType = null,
                        sizeBytes = null,
                        coverArtId = mt.songId.takeIf { it.isNotBlank() },
                        path = null,
                        starred = mt.starred,
                        userRating = mt.rating.toLong(),
                        playCount = 0L,
                        lastPlayedAt = null,
                        musicbrainzId = null,
                        isDiscovery = !mt.owned,
                        updatedAt = 0L,
                    )
                }
                return Result.success(tracks)
            }
        }

        // Offline or network fallback: resolve from synced local playlist if available
        val syncedId = mix.navidromePlaylistId?.takeIf(String::isNotBlank)
            ?: _uiState.value.playlists.firstOrNull { pl ->
                pl.slug.equals(mix.slug, ignoreCase = true) || pl.name.equals(mix.title, ignoreCase = true)
            }?.id
        if (core != null && syncedId != null) {
            val localTracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByPlaylist(syncedId) }.getOrDefault(emptyList())
            }
            return Result.success(localTracks)
        }
        return Result.failure(IllegalStateException("Connect online or pin ${mix.title} to inspect tracks"))
    }

    /**
     * Click-through navigation from Now Playing "PLAYING FROM" header.
     */
    fun navigateFromNowPlayingSource() {
        val state = _uiState.value
        val pb = state.playback
        if (pb.currentTrackId == null) return
        val source = pb.sourceLabel?.trim().orEmpty()
        setShowNowPlayingSheet(false)

        if (source.equals("Discovery Triage", ignoreCase = true) || source.equals("Discovery", ignoreCase = true)) {
            selectTab(AppTab.DISCOVER)
            return
        }
        if (source.equals("Starred", ignoreCase = true)) {
            setLibraryCategory(LibraryCategory.STARRED)
            selectTab(AppTab.LIBRARY)
            return
        }
        if (source.equals("Cached", ignoreCase = true) || source.equals("Offline Downloaded", ignoreCase = true)) {
            setLibraryCategory(LibraryCategory.OFFLINE)
            selectTab(AppTab.LIBRARY)
            return
        }
        if (source.isNotEmpty()) {
            state.contextualMixes.firstOrNull { it.title.equals(source, ignoreCase = true) }?.let { mix ->
                openMixDetail(mix)
                return
            }
            state.playlists.firstOrNull { it.name.equals(source, ignoreCase = true) }?.let { pl ->
                setLibraryCategory(LibraryCategory.PLAYLISTS)
                selectTab(AppTab.LIBRARY)
                openPlaylistDetail(pl)
                return
            }
            state.albums.firstOrNull { it.name.equals(source, ignoreCase = true) }?.let { al ->
                setLibraryCategory(LibraryCategory.ALBUMS)
                selectTab(AppTab.LIBRARY)
                openAlbumDetail(al)
                return
            }
            state.artists.firstOrNull { it.name.equals(source, ignoreCase = true) }?.let { ar ->
                setLibraryCategory(LibraryCategory.ARTISTS)
                selectTab(AppTab.LIBRARY)
                openArtistDetail(ar)
                return
            }
        }
        // Fallback: open current album if known, otherwise search source or album
        navigateFromNowPlayingAlbum()
    }

    /**
     * Click-through navigation from Now Playing track title / album to the album detail or Search.
     */
    fun navigateFromNowPlayingAlbum() {
        val state = _uiState.value
        val pb = state.playback
        if (pb.currentTrackId == null) return
        setShowNowPlayingSheet(false)

        val albumId = state.currentTrackDetails?.albumId
        val matchedAlbum = albumId?.let { id -> state.albums.firstOrNull { it.id == id } }
            ?: pb.album.trim().takeIf { it.isNotEmpty() }?.let { albumName ->
                state.albums.firstOrNull { it.name.equals(albumName, ignoreCase = true) }
            }
        if (matchedAlbum != null) {
            setLibraryCategory(LibraryCategory.ALBUMS)
            selectTab(AppTab.LIBRARY)
            openAlbumDetail(matchedAlbum)
            return
        }
        val query = pb.album.trim().ifEmpty { pb.title.trim() }
        if (query.isNotEmpty()) {
            setSearchFilter(if (pb.album.isNotBlank()) SearchFilter.ALBUMS else SearchFilter.ALL)
            selectTab(AppTab.SEARCH)
            submitSearch(query)
        }
    }

    /**
     * Click-through navigation from Now Playing artist text to the artist detail or Search.
     */
    fun navigateFromNowPlayingArtist() {
        val state = _uiState.value
        val pb = state.playback
        if (pb.currentTrackId == null) return
        setShowNowPlayingSheet(false)

        val artistId = state.currentTrackDetails?.artistId
        val matchedArtist = artistId?.let { id -> state.artists.firstOrNull { it.id == id } }
            ?: pb.artist.trim().takeIf { it.isNotEmpty() }?.let { artistName ->
                state.artists.firstOrNull { it.name.equals(artistName, ignoreCase = true) }
            }
        if (matchedArtist != null) {
            setLibraryCategory(LibraryCategory.ARTISTS)
            selectTab(AppTab.LIBRARY)
            openArtistDetail(matchedArtist)
            return
        }
        val query = pb.artist.trim()
        if (query.isNotEmpty()) {
            setSearchFilter(SearchFilter.ARTISTS)
            selectTab(AppTab.SEARCH)
            submitSearch(query)
        }
    }

    // =========================================================================
    // Curation (Keep, Star, Rate, 5-Second Undo Drop, Multi-Listener Guard)
    // =========================================================================

    fun keepDiscoveryTrack(trackId: String, discoveryTrackId: String? = null, title: String = "Track") {
        val guardKeys = listOfNotNull(trackId, discoveryTrackId)
            .filter { it.isNotBlank() }
            .distinct()
        if (guardKeys.isEmpty() || guardKeys.any { it in inFlightTriageIds }) return
        inFlightTriageIds.addAll(guardKeys)

        val hasTrackId = trackId.isNotBlank()
        val hasDiscoveryId = !discoveryTrackId.isNullOrBlank()
        val prevDeck = _uiState.value.triageDeck
        val prevPlaybackCtx = if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
            _uiState.value.playback.toTrackActionContext()
        } else {
            null
        }

        // Synchronous 0ms optimistic UI update before launching IO/MediaController work.
        hiddenTriageIds.update { it + guardKeys }
        _uiState.update { state ->
            state.copy(
                inFlightTriageIds = state.inFlightTriageIds + guardKeys,
                triageDeck = state.triageDeck.filterNot {
                    (hasDiscoveryId && it.discovery.id == discoveryTrackId) ||
                        (hasTrackId && it.discovery.songId == trackId)
                },
                playback = if (hasTrackId && state.playback.currentTrackId == trackId) {
                    state.playback.copy(isPendingDiscovery = false)
                } else {
                    state.playback
                },
            )
        }
        prevPlaybackCtx?.let { ctx ->
            SoulbeetMediaRepository.shared.updateTrackContext(
                ctx.copy(isPendingDiscovery = false),
            )
        }

        viewModelScope.launch {
            try {
                val core = SoulbeetCoreProvider.getOrNull()
                    ?: throw IllegalStateException("Core client is not initialized")
                val handledBySession = if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                    mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_KEEP_DISCOVERY)
                } else {
                    false
                }
                if (!handledBySession) {
                    withContext(Dispatchers.IO) {
                        core.enqueueMutation(
                            FfiOutboxMutation.Keep(
                                songId = trackId,
                                discoveryTrackId = discoveryTrackId,
                                targetFolderId = null,
                            ),
                        )
                        SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                    }
                    if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                        _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                            SoulbeetMediaRepository.shared.updateTrackContext(
                                ctx.copy(isPendingDiscovery = false),
                            )
                        }
                    }
                }
                refreshLibrarySnapshot()
                hiddenTriageIds.update { it - guardKeys.toSet() }
                showNotice("Kept \"$title\" in Library")
            } catch (e: Exception) {
                hiddenTriageIds.update { it - guardKeys.toSet() }
                _uiState.update { state ->
                    state.copy(
                        triageDeck = prevDeck,
                        playback = if (prevPlaybackCtx != null && hasTrackId && state.playback.currentTrackId == trackId) {
                            state.playback.copy(isPendingDiscovery = prevPlaybackCtx.isPendingDiscovery)
                        } else {
                            state.playback
                        },
                    )
                }
                if (prevPlaybackCtx != null && hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                    SoulbeetMediaRepository.shared.updateTrackContext(prevPlaybackCtx)
                }
                refreshLibrarySnapshot()
                showNotice("Failed to keep \"$title\": ${e.localizedMessage ?: "error"}", isError = true)
            } finally {
                inFlightTriageIds.removeAll(guardKeys.toSet())
                _uiState.update { it.copy(inFlightTriageIds = it.inFlightTriageIds - guardKeys.toSet()) }
            }
        }
    }

    fun starAndKeepDiscoveryTrack(trackId: String, discoveryTrackId: String? = null, title: String = "Track") {
        val guardKeys = listOfNotNull(trackId, discoveryTrackId)
            .filter { it.isNotBlank() }
            .distinct()
        if (guardKeys.isEmpty() || guardKeys.any { it in inFlightTriageIds }) return
        inFlightTriageIds.addAll(guardKeys)

        val hasTrackId = trackId.isNotBlank()
        val hasDiscoveryId = !discoveryTrackId.isNullOrBlank()
        val prevDeck = _uiState.value.triageDeck
        val prevPlaybackCtx = if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
            _uiState.value.playback.toTrackActionContext()
        } else {
            null
        }

        // Synchronous 0ms optimistic UI update before launching IO work.
        hiddenTriageIds.update { it + guardKeys }
        _uiState.update { state ->
            state.copy(
                inFlightTriageIds = state.inFlightTriageIds + guardKeys,
                triageDeck = state.triageDeck.filterNot {
                    (hasDiscoveryId && it.discovery.id == discoveryTrackId) ||
                        (hasTrackId && it.discovery.songId == trackId)
                },
                playback = if (hasTrackId && state.playback.currentTrackId == trackId) {
                    state.playback.copy(isPendingDiscovery = false, isStarred = true)
                } else {
                    state.playback
                },
            )
        }
        prevPlaybackCtx?.let { ctx ->
            SoulbeetMediaRepository.shared.updateTrackContext(
                ctx.copy(isStarred = true, isPendingDiscovery = false),
            )
        }

        viewModelScope.launch {
            try {
                val core = SoulbeetCoreProvider.getOrNull()
                    ?: throw IllegalStateException("Core client is not initialized")
                withContext(Dispatchers.IO) {
                    core.enqueueMutation(
                        FfiOutboxMutation.Star(
                            songId = trackId,
                            discoveryTrackId = discoveryTrackId,
                        ),
                    )
                    SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                }
                if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                    _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                        SoulbeetMediaRepository.shared.updateTrackContext(
                            ctx.copy(isStarred = true, isPendingDiscovery = false),
                        )
                    }
                }
                refreshLibrarySnapshot()
                hiddenTriageIds.update { it - guardKeys.toSet() }
                showNotice("Starred & kept \"$title\"")
            } catch (e: Exception) {
                hiddenTriageIds.update { it - guardKeys.toSet() }
                _uiState.update { state ->
                    state.copy(
                        triageDeck = prevDeck,
                        playback = if (prevPlaybackCtx != null && hasTrackId && state.playback.currentTrackId == trackId) {
                            state.playback.copy(
                                isPendingDiscovery = prevPlaybackCtx.isPendingDiscovery,
                                isStarred = prevPlaybackCtx.isStarred,
                            )
                        } else {
                            state.playback
                        },
                    )
                }
                if (prevPlaybackCtx != null && hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                    SoulbeetMediaRepository.shared.updateTrackContext(prevPlaybackCtx)
                }
                refreshLibrarySnapshot()
                showNotice("Failed to star & keep \"$title\": ${e.localizedMessage ?: "error"}", isError = true)
            } finally {
                inFlightTriageIds.removeAll(guardKeys.toSet())
                _uiState.update { it.copy(inFlightTriageIds = it.inFlightTriageIds - guardKeys.toSet()) }
            }
        }
    }

    fun dropDiscoveryTrackWithUndo(
        trackId: String,
        title: String,
        artist: String,
        discoveryTrackId: String? = null,
        sourceLabel: String? = "Discovery",
    ) {
        val guardKeys = listOfNotNull(trackId, discoveryTrackId)
            .filter { it.isNotBlank() }
            .distinct()
        if (guardKeys.isEmpty() || guardKeys.any { it in inFlightTriageIds }) return
        val hasTrackId = trackId.isNotBlank()
        val hasDiscoveryId = !discoveryTrackId.isNullOrBlank()
        hiddenTriageIds.update { it + guardKeys }
        _uiState.update { state ->
            state.copy(
                triageDeck = state.triageDeck.filterNot {
                    (hasDiscoveryId && it.discovery.id == discoveryTrackId) ||
                        (hasTrackId && it.discovery.songId == trackId)
                },
            )
        }
        if (hasTrackId) {
            mediaBridge.removeTrackFromQueue(trackId)
        }
        undoController.scheduleDrop(
            PendingDropAction(
                trackId = trackId,
                title = title,
                artist = artist,
                discoveryTrackId = discoveryTrackId,
                mode = PendingDropMode.DropDiscovery,
                sourceLabel = sourceLabel,
                createdAtMs = System.currentTimeMillis(),
            ),
        )
    }

    fun undoPendingDrop() {
        undoController.undo()
    }

    fun toggleStarTrack(trackId: String, currentlyStarred: Boolean, discoveryTrackId: String? = null) {
        viewModelScope.launch {
            val handledBySession = if (_uiState.value.playback.currentTrackId == trackId) {
                mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_STAR_TOGGLE)
            } else {
                false
            }
            if (!handledBySession) {
                val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
                val mutation = if (currentlyStarred) {
                    FfiOutboxMutation.Unstar(songId = trackId, discoveryTrackId = discoveryTrackId)
                } else {
                    FfiOutboxMutation.Star(songId = trackId, discoveryTrackId = discoveryTrackId)
                }
                withContext(Dispatchers.IO) {
                    runCatching {
                        core.enqueueMutation(mutation)
                        SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                    }
                }
                if (_uiState.value.playback.currentTrackId == trackId) {
                    _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                        SoulbeetMediaRepository.shared.updateTrackContext(
                            ctx.copy(
                                isStarred = !currentlyStarred,
                                isPendingDiscovery = if (!currentlyStarred) false else ctx.isPendingDiscovery,
                            ),
                        )
                    }
                }
            }
            refreshLibrarySnapshot()
        }
    }

    fun rateTrack(trackId: String, rating: Int, discoveryTrackId: String? = null) {
        val clamped = rating.coerceIn(0, 5)
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            withContext(Dispatchers.IO) {
                runCatching {
                    core.enqueueMutation(
                        FfiOutboxMutation.Rate(
                            songId = trackId,
                            rating = clamped.toUByte(),
                            discoveryTrackId = discoveryTrackId,
                        ),
                    )
                    SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                }
            }
            if (_uiState.value.playback.currentTrackId == trackId) {
                _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                    SoulbeetMediaRepository.shared.updateTrackContext(
                        ctx.copy(userRating = clamped),
                    )
                }
            }
            if (clamped in 1..2) {
                val state = _uiState.value
                val knownTrack = state.currentTrackDetails?.takeIf { it.id == trackId }
                    ?: state.queueTracks.firstOrNull { it.id == trackId }
                    ?: state.libraryTracks.firstOrNull { it.id == trackId }
                    ?: withContext(Dispatchers.IO) {
                        runCatching { core.getTrack(trackId) }.getOrNull()
                            ?: PlaybackSessionStore.getFallbackTracks(appContext, listOf(trackId))[trackId]
                    }
                val title = knownTrack?.title
                    ?: if (state.playback.currentTrackId == trackId) state.playback.title else ""
                val artist = knownTrack?.artistName
                    ?: if (state.playback.currentTrackId == trackId) state.playback.artist else ""
                if (artist.isNotBlank() && title.isNotBlank()) {
                    submitPlaybackFeedback(
                        songId = trackId,
                        artist = artist,
                        track = title,
                        genre = knownTrack?.genre,
                        signal = PlaybackFeedbackSignal.LOW_RATING,
                    )
                }
            }
            refreshLibrarySnapshot()
        }
    }

    /**
     * Initiates Multi-Listener Delete Guard inspection before removing a permanent library track.
     */
    fun requestLibraryTrackRemoval(songId: String, title: String, artist: String) {
        viewModelScope.launch {
            _uiState.update { it.copy(isLoadingGuard = true) }
            val cfg = _uiState.value.config
            val preview = if (cfg.offlineOnly || !cfg.isConfigured) {
                DeleteGuardPreviewUi(
                    songId = songId,
                    trackTitle = title,
                    trackArtist = artist,
                    isPendingDiscovery = false,
                    discoveryTrackId = null,
                    canDelete = false,
                    soleOwner = false,
                    otherListeners = emptyList(),
                    ownPlaylists = emptyList(),
                    blockReason = "Offline mode active — confirming will unstar and rate 1★ to hide from your mixes without deleting files.",
                    offlineFallback = true,
                )
            } else {
                apiClient.fetchGuardPreview(cfg, songId, title, artist).getOrElse {
                    DeleteGuardPreviewUi(
                        songId = songId,
                        trackTitle = title,
                        trackArtist = artist,
                        isPendingDiscovery = false,
                        discoveryTrackId = null,
                        canDelete = false,
                        soleOwner = false,
                        otherListeners = emptyList(),
                        ownPlaylists = emptyList(),
                        blockReason = "Could not verify household listeners right now — confirming will unstar and hide from your mixes safely.",
                        offlineFallback = true,
                    )
                }
            }
            _uiState.update { it.copy(isLoadingGuard = false, guardSheetPreview = preview) }
        }
    }

    fun dismissGuardSheet() {
        _uiState.update { it.copy(guardSheetPreview = null) }
    }

    /**
     * Fetches the pre-delete summary for an album and opens `AlbumDeleteGuardSheet`.
     */
    fun requestAlbumDeletion(albumId: String, albumName: String, artistName: String) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to delete albums", isError = true)
            return
        }
        if (_uiState.value.albumDeleteInFlight) return
        albumGuardPreviewJob?.cancel()
        val gen = albumGuardPreviewGen.incrementAndGet()
        albumGuardPreviewJob = viewModelScope.launch {
            _uiState.update { it.copy(isLoadingGuard = true) }
            val outcome = apiClient.fetchAlbumGuardPreview(cfg, albumId, albumName, artistName)
            if (albumGuardPreviewGen.get() != gen) return@launch
            outcome.fold(
                onSuccess = { preview ->
                    _uiState.update {
                        it.copy(
                            isLoadingGuard = false,
                            albumGuardSheetPreview = preview,
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { it.copy(isLoadingGuard = false) }
                    showNotice(
                        err.localizedMessage ?: "Could not inspect album for deletion",
                        isError = true,
                    )
                },
            )
        }
    }

    fun dismissAlbumGuardSheet() {
        if (_uiState.value.albumDeleteInFlight) return
        albumGuardPreviewJob?.cancel()
        albumGuardPreviewJob = null
        albumGuardPreviewGen.incrementAndGet()
        _uiState.update { it.copy(isLoadingGuard = false, albumGuardSheetPreview = null) }
    }

    fun confirmAlbumDeletion(preview: AlbumDeleteGuardPreviewUi) {
        if (preview.isHardBlocked) {
            _uiState.update { it.copy(albumGuardSheetPreview = null) }
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to delete albums", isError = true)
            return
        }
        if (_uiState.value.albumDeleteInFlight) return
        _uiState.update { it.copy(albumDeleteInFlight = true) }
        val protectOnly = preview.isProtectAll
        viewModelScope.launch {
            try {
                val idempotencyKey = "drop-album-${preview.albumId}-${System.currentTimeMillis()}"
                val result = apiClient.dropAlbum(
                    config = cfg,
                    albumId = preview.albumId,
                    idempotencyKey = idempotencyKey,
                    protectOnly = protectOnly,
                )
                result.fold(
                    onSuccess = { res ->
                        val deletedSet = res.deletedSongIds.toSet()
                        val protectedSet = res.protectedSongIds.toSet()
                        for (sid in res.deletedSongIds) {
                            mediaBridge.removeTrackFromQueue(sid)
                        }
                        if (protectedSet.isNotEmpty() && _uiState.value.playback.currentTrackId in protectedSet) {
                            mediaBridge.skipNext()
                        }
                        val fullAlbumRemoved = !protectOnly &&
                            res.protectedTracks == 0 &&
                            res.blockedTracks == 0 &&
                            (res.deletedTracks > 0 || res.droppedDiscoveryTracks > 0)

                        val pinTarget = FfiPinTarget.Album(preview.albumId)
                        val cancelledPinTargets = mutableListOf<FfiPinTarget>()
                        if (fullAlbumRemoved) {
                            cancelledPinTargets.add(pinTarget)
                        }
                        for (sid in res.deletedSongIds) {
                            cancelledPinTargets.add(FfiPinTarget.Track(sid))
                        }
                        for (target in cancelledPinTargets) {
                            val activePinJob = pinOperationJobs.remove(target)
                            activePinJob?.cancel()
                            if (activePinJob != null) {
                                withTimeoutOrNull(1_500L) {
                                    runCatching { activePinJob.join() }
                                }
                            }
                        }

                        val core = SoulbeetCoreProvider.getOrNull()
                        if (core != null) {
                            withContext(Dispatchers.IO) {
                                if (fullAlbumRemoved) {
                                    runCatching { core.deleteAlbumLocal(preview.albumId) }
                                } else if (res.deletedSongIds.isNotEmpty()) {
                                    runCatching { core.deleteTracksLocal(res.deletedSongIds) }
                                }
                            }
                        }

                        if (fullAlbumRemoved && _uiState.value.selectedContainer?.id == preview.albumId) {
                            containerDetailJob?.cancel()
                            containerDetailJob = null
                            containerDetailGeneration.incrementAndGet()
                        }

                        fun updateTrackList(tracks: List<FfiTrack>): List<FfiTrack> {
                            return tracks.mapNotNull { track ->
                                when {
                                    track.id in deletedSet -> null
                                    track.id in protectedSet -> track.copy(starred = false, userRating = 1L)
                                    else -> track
                                }
                            }
                        }

                        val cancelledTargetSet = cancelledPinTargets.toSet()
                        _uiState.update { state ->
                            val nextContainer = state.selectedContainer?.let { container ->
                                when {
                                    fullAlbumRemoved && container.id == preview.albumId -> null
                                    deletedSet.isNotEmpty() || protectedSet.isNotEmpty() -> container.copy(
                                        tracks = updateTrackList(container.tracks),
                                    )
                                    else -> container
                                }
                            }
                            if (fullAlbumRemoved && state.selectedContainer?.id == preview.albumId) {
                                clearSavedContainerNavState()
                            }
                            state.copy(
                                albumGuardSheetPreview = null,
                                albumDeleteInFlight = false,
                                albums = if (fullAlbumRemoved) {
                                    state.albums.filterNot { it.id == preview.albumId }
                                } else {
                                    state.albums
                                },
                                quickResume = if (fullAlbumRemoved) {
                                    state.quickResume.filterNot {
                                        it.id == "alb:${preview.albumId}" || it.id == "album:${preview.albumId}"
                                    }
                                } else {
                                    state.quickResume
                                },
                                pinnedTargets = if (cancelledTargetSet.isNotEmpty()) {
                                    state.pinnedTargets.filterNot { it.target in cancelledTargetSet }
                                } else {
                                    state.pinnedTargets
                                },
                                pinningTargets = if (cancelledTargetSet.isNotEmpty()) {
                                    state.pinningTargets - cancelledTargetSet
                                } else {
                                    state.pinningTargets
                                },
                                unpinningTargets = if (cancelledTargetSet.isNotEmpty()) {
                                    state.unpinningTargets - cancelledTargetSet
                                } else {
                                    state.unpinningTargets
                                },
                                libraryTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    updateTrackList(state.libraryTracks)
                                } else {
                                    state.libraryTracks
                                },
                                starredTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    state.starredTracks.filterNot { it.id in deletedSet || it.id in protectedSet }
                                } else {
                                    state.starredTracks
                                },
                                recentTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    updateTrackList(state.recentTracks)
                                } else {
                                    state.recentTracks
                                },
                                offlineTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    updateTrackList(state.offlineTracks)
                                } else {
                                    state.offlineTracks
                                },
                                offlineTrackIds = if (deletedSet.isNotEmpty()) {
                                    state.offlineTrackIds - deletedSet
                                } else {
                                    state.offlineTrackIds
                                },
                                selectedContainer = nextContainer,
                            )
                        }
                        showNotice(res.message)
                        refreshLibrarySnapshot()
                    },
                    onFailure = { err ->
                        _uiState.update { it.copy(albumDeleteInFlight = false) }
                        showNotice(
                            err.localizedMessage ?: "Album deletion failed",
                            isError = true,
                        )
                    },
                )
            } finally {
                _uiState.update { it.copy(albumDeleteInFlight = false) }
            }
        }
    }

    fun confirmGuardedRemoval(preview: DeleteGuardPreviewUi) {
        _uiState.update { it.copy(guardSheetPreview = null) }
        val mode = preview.toPendingDropMode()
        if (_uiState.value.playback.currentTrackId == preview.songId) {
            mediaBridge.skipNext()
        }
        val sourceLabel = when (mode) {
            PendingDropMode.DropDiscovery -> "Discovery"
            PendingDropMode.DeleteFromLibrary -> "Library"
            PendingDropMode.UnstarAndHide -> "your mixes"
        }
        undoController.scheduleDrop(
            PendingDropAction(
                trackId = preview.songId,
                title = preview.trackTitle,
                artist = preview.trackArtist,
                discoveryTrackId = preview.discoveryTrackId,
                mode = mode,
                sourceLabel = sourceLabel,
                createdAtMs = System.currentTimeMillis(),
            ),
        )
    }

    private suspend fun commitDropMutation(action: PendingDropAction) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        val keysToRelease = listOfNotNull(action.trackId, action.discoveryTrackId)
            .filter { it.isNotBlank() }
            .toSet()
        val enqueued = withContext(Dispatchers.IO) {
            runCatching {
                for (mutation in action.toMutations()) {
                    core.enqueueMutation(mutation)
                }
                SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
            }.isSuccess
        }
        if (!enqueued && keysToRelease.isNotEmpty()) {
            hiddenTriageIds.update { it - keysToRelease }
        }
        if (enqueued && action.mode == PendingDropMode.DeleteFromLibrary && action.trackId.isNotBlank()) {
            withContext(Dispatchers.Main.immediate) {
                mediaBridge.removeTrackFromQueue(action.trackId)
            }
            val trackPinTarget = FfiPinTarget.Track(action.trackId)
            val activePinJob = pinOperationJobs.remove(trackPinTarget)
            activePinJob?.cancel()
            if (activePinJob != null) {
                withTimeoutOrNull(1_500L) {
                    runCatching { activePinJob.join() }
                }
            }
            withContext(Dispatchers.IO) {
                runCatching { core.deleteTracksLocal(listOf(action.trackId)) }
            }
            _uiState.update { state ->
                state.copy(
                    libraryTracks = state.libraryTracks.filterNot { it.id == action.trackId },
                    starredTracks = state.starredTracks.filterNot { it.id == action.trackId },
                    recentTracks = state.recentTracks.filterNot { it.id == action.trackId },
                    offlineTracks = state.offlineTracks.filterNot { it.id == action.trackId },
                    offlineTrackIds = state.offlineTrackIds - action.trackId,
                    pinnedTargets = state.pinnedTargets.filterNot { it.target == trackPinTarget },
                    pinningTargets = state.pinningTargets - trackPinTarget,
                    unpinningTargets = state.unpinningTargets - trackPinTarget,
                    selectedContainer = state.selectedContainer?.let { container ->
                        container.copy(
                            tracks = container.tracks.filterNot { it.id == action.trackId },
                        )
                    },
                )
            }
        }
        refreshLibrarySnapshot()
        if (enqueued && keysToRelease.isNotEmpty()) {
            hiddenTriageIds.update { it - keysToRelease }
        }
        if (enqueued && action.artist.isNotBlank() && action.title.isNotBlank()) {
            val genre = withContext(Dispatchers.IO) {
                action.trackId.takeIf { it.isNotBlank() }?.let { id ->
                    runCatching { core.getTrack(id)?.genre }.getOrNull()
                        ?: PlaybackSessionStore.getFallbackTracks(appContext, listOf(id))[id]?.genre
                }
            }
            submitPlaybackFeedback(
                songId = action.trackId.takeIf { it.isNotBlank() },
                artist = action.artist,
                track = action.title,
                genre = genre,
                signal = PlaybackFeedbackSignal.DROP,
            )
        }
    }

    // =========================================================================
    // Discover 2.0: Culture Steering & Taste DNA
    // =========================================================================

    fun steerSeasonalPack(slug: String, steering: CultureSteeringOption) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to steer seasonal culture ratio")
            return
        }
        viewModelScope.launch {
            _uiState.update { it.copy(steeringInFlight = true) }
            apiClient.steerSeasonalPack(cfg, slug, steering).fold(
                onSuccess = { updated ->
                    var shouldReloadDetail = false
                    _uiState.update { state ->
                        val nextMixes = state.contextualMixes.map {
                            if (it.slug == updated.slug) updated else it
                        }
                        val nextDetail = state.selectedMixDetail?.let { detail ->
                            if (detail.mix.slug == updated.slug) {
                                shouldReloadDetail = true
                                detail.copy(mix = updated, isLoading = true)
                            } else {
                                detail
                            }
                        }
                        state.copy(
                            steeringInFlight = false,
                            contextualMixes = nextMixes,
                            selectedMixDetail = nextDetail,
                        )
                    }
                    saveCachedDiscoverySnapshot(mixes = _uiState.value.contextualMixes)
                    if (shouldReloadDetail) {
                        openMixDetail(updated)
                    }
                    showNotice("Steered mix to ${steering.shortLabel}")
                },
                onFailure = { err ->
                    _uiState.update { it.copy(steeringInFlight = false) }
                    showNotice(err.localizedMessage ?: "Unable to update mix steering", isError = true)
                },
            )
        }
    }

    fun setLiveWeatherLocationEnabled(enabled: Boolean) {
        val wasEnabled = _uiState.value.liveWeatherLocationEnabled
        val updatedCfg = _uiState.value.config.copy(liveWeatherLocationEnabled = enabled)
        _uiState.update {
            it.copy(
                config = updatedCfg,
                liveWeatherLocationEnabled = enabled,
            )
        }
        if (wasEnabled != enabled) {
            showNotice(
                if (enabled) {
                    "Live approximate location enabled for weather mixes"
                } else {
                    "Live approximate location disabled"
                },
            )
        }
        contextualMixesJob?.cancel()
        val gen = contextualMixesGen.incrementAndGet()
        contextualMixesJob = viewModelScope.launch {
            prefsStore.setLiveWeatherLocationEnabled(enabled)
            if ((wasEnabled != enabled || enabled) && updatedCfg.isConfigured && !updatedCfg.offlineOnly) {
                fetchContextualMixesWithLocation(updatedCfg)?.let { refreshedMixes ->
                    if (contextualMixesGen.get() == gen) {
                        _uiState.update { it.copy(contextualMixes = refreshedMixes) }
                    }
                }
            }
        }
    }

    fun showMessage(message: String) {
        showNotice(message)
    }

    fun updateCultureProfile(
        homeCountry: String?,
        localCultureRatio: Float,
        weatherCity: String? = null,
    ) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to edit Taste DNA")
            return
        }
        viewModelScope.launch {
            apiClient.updateCultureProfile(cfg, homeCountry, localCultureRatio, weatherCity).fold(
                onSuccess = { updated ->
                    _uiState.update { it.copy(cultureProfile = updated, showCultureEditor = false) }
                    saveCachedDiscoverySnapshot(profile = updated)
                    showNotice("Updated Taste DNA")
                    val latestCfg = _uiState.value.config
                    val gen = contextualMixesGen.incrementAndGet()
                    fetchContextualMixesWithLocation(latestCfg)?.let { refreshedMixes ->
                        if (contextualMixesGen.get() == gen) {
                            _uiState.update { it.copy(contextualMixes = refreshedMixes) }
                            saveCachedDiscoverySnapshot(mixes = refreshedMixes)
                        }
                    }
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Failed to update Taste DNA", isError = true)
                },
            )
        }
    }

    // =========================================================================
    // Unified Search, Remote Drill-Down & 1-Tap Acquire & Play
    // =========================================================================

    fun onSearchQueryChanged(query: String) {
        _uiState.update { it.copy(searchQuery = query) }
        val trimmed = query.trim()
        if (trimmed.isEmpty()) {
            localSearchJob?.cancel()
            remoteSearchJob?.cancel()
            mornyeSearchJob?.cancel()
            mornyeResolveJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchGen.incrementAndGet()
            mornyeSearchGen.incrementAndGet()
            mornyeResolveGen.incrementAndGet()
            lastResolvingMornyeUrl = null
            _uiState.update {
                it.copy(
                    searchResults = null,
                    isSearching = false,
                    isSearchingRemote = false,
                    remoteSearchError = null,
                    mornyeSearchResults = null,
                    isSearchingMornye = false,
                    mornyeSearchError = null,
                    isResolvingMornyeUrl = false,
                    mornyeResolveError = null,
                )
            }
            return
        }
        if (SoulbeetApiClient.looksLikeMusicUrl(trimmed)) {
            localSearchJob?.cancel()
            remoteSearchJob?.cancel()
            mornyeSearchJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchGen.incrementAndGet()
            mornyeSearchGen.incrementAndGet()
            _uiState.update {
                it.copy(
                    isSearching = false,
                    isSearchingRemote = false,
                    isSearchingMornye = false,
                    mornyeSearchError = null,
                )
            }
            if (!_uiState.value.config.offlineOnly) {
                launchMornyeUrlResolve(
                    url = trimmed,
                    delayMs = REMOTE_SEARCH_DEBOUNCE_MS,
                    openSheetImmediately = false,
                    titleHint = null,
                )
            }
            return
        }
        mornyeResolveJob?.cancel()
        mornyeResolveGen.incrementAndGet()
        lastResolvingMornyeUrl = null
        _uiState.update {
            it.copy(
                isResolvingMornyeUrl = false,
                mornyeResolveError = null,
            )
        }
        launchSplitSearch(
            query = trimmed,
            localDelayMs = LOCAL_SEARCH_DEBOUNCE_MS,
            remoteDelayMs = REMOTE_SEARCH_DEBOUNCE_MS,
            isOfflineOnly = _uiState.value.config.offlineOnly,
        )
    }

    fun submitSearch(query: String = _uiState.value.searchQuery) {
        val trimmed = query.trim()
        _uiState.update { it.copy(searchQuery = trimmed) }
        if (trimmed.isEmpty()) {
            localSearchJob?.cancel()
            remoteSearchJob?.cancel()
            mornyeSearchJob?.cancel()
            mornyeResolveJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchGen.incrementAndGet()
            mornyeSearchGen.incrementAndGet()
            mornyeResolveGen.incrementAndGet()
            lastResolvingMornyeUrl = null
            _uiState.update {
                it.copy(
                    searchResults = null,
                    isSearching = false,
                    isSearchingRemote = false,
                    remoteSearchError = null,
                    mornyeSearchResults = null,
                    isSearchingMornye = false,
                    mornyeSearchError = null,
                    isResolvingMornyeUrl = false,
                    mornyeResolveError = null,
                )
            }
            return
        }
        if (SoulbeetApiClient.looksLikeMusicUrl(trimmed)) {
            if (_uiState.value.config.offlineOnly) {
                showNotice("Connect online to resolve music links")
                return
            }
            localSearchJob?.cancel()
            remoteSearchJob?.cancel()
            mornyeSearchJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchGen.incrementAndGet()
            mornyeSearchGen.incrementAndGet()
            launchMornyeUrlResolve(
                url = trimmed,
                delayMs = 0L,
                openSheetImmediately = true,
                titleHint = null,
            )
            return
        }
        viewModelScope.launch { prefsStore.addRecentSearch(trimmed) }
        launchSplitSearch(
            query = trimmed,
            localDelayMs = 0L,
            remoteDelayMs = 0L,
            isOfflineOnly = _uiState.value.config.offlineOnly,
        )
    }

    fun clearRecentSearches() {
        viewModelScope.launch { prefsStore.clearRecentSearches() }
    }

    fun setSearchFilter(filter: SearchFilter) {
        _uiState.update { it.copy(searchFilter = filter) }
    }

    fun toggleMornyeProvider(providerId: String) {
        val current = _uiState.value.selectedMornyeProviders
        val next = if (providerId in current) current - providerId else current + providerId
        _uiState.update { it.copy(selectedMornyeProviders = next) }
        val activeQuery = _uiState.value.searchQuery.trim()
        if (activeQuery.isNotEmpty() && !SoulbeetApiClient.looksLikeMusicUrl(activeQuery)) {
            mornyeSearchJob?.cancel()
            val mGen = mornyeSearchGen.incrementAndGet()
            if (next.isEmpty() || _uiState.value.config.offlineOnly || !_uiState.value.mornyeAvailable) {
                _uiState.update {
                    it.copy(
                        mornyeSearchResults = null,
                        isSearchingMornye = false,
                        mornyeSearchError = null,
                    )
                }
            } else {
                _uiState.update { it.copy(isSearchingMornye = true, mornyeSearchError = null) }
                mornyeSearchJob = viewModelScope.launch {
                    runMornyeSearch(
                        query = activeQuery,
                        sources = next.toList(),
                        gen = mGen,
                    )
                }
            }
        }
    }

    fun openMornyeAlbum(album: MornyeSearchAlbum) {
        val url = album.externalUrl?.trim()?.takeIf { it.isNotEmpty() }
        if (url == null) {
            showNotice("No link available for \"${album.title}\"", isError = true)
            return
        }
        launchMornyeUrlResolve(
            url = url,
            delayMs = 0L,
            openSheetImmediately = true,
            titleHint = album.title,
        )
    }

    fun openMornyePlaylist(playlist: MornyeSearchPlaylist) {
        val url = playlist.externalUrl?.trim()?.takeIf { it.isNotEmpty() }
        if (url == null) {
            showNotice("No link available for \"${playlist.title}\"", isError = true)
            return
        }
        launchMornyeUrlResolve(
            url = url,
            delayMs = 0L,
            openSheetImmediately = true,
            titleHint = playlist.title,
        )
    }

    fun retryMornyeResolve() {
        val url = lastResolvingMornyeUrl ?: _uiState.value.searchQuery.trim().takeIf {
            SoulbeetApiClient.looksLikeMusicUrl(it)
        } ?: return
        launchMornyeUrlResolve(
            url = url,
            delayMs = 0L,
            openSheetImmediately = true,
            titleHint = _uiState.value.mornyeResolveTitleHint,
        )
    }

    fun closeMornyeResolvePreview() {
        mornyeResolveJob?.cancel()
        mornyeResolveGen.incrementAndGet()
        lastResolvingMornyeUrl = null
        val keepInlinePreview = SoulbeetApiClient.looksLikeMusicUrl(_uiState.value.searchQuery.trim())
        _uiState.update {
            it.copy(
                isResolvingMornyeUrl = false,
                mornyeResolveSheetOpen = false,
                mornyeResolveTitleHint = if (keepInlinePreview) it.mornyeResolveTitleHint else null,
                mornyeResolveError = if (keepInlinePreview) it.mornyeResolveError else null,
                mornyeResolvedPreview = if (keepInlinePreview) it.mornyeResolvedPreview else null,
            )
        }
    }

    fun reopenMornyePreview() {
        if (_uiState.value.mornyeResolvedPreview != null) {
            _uiState.update { it.copy(mornyeResolveSheetOpen = true) }
        }
    }

    fun openMornyeDownloadOptions(preview: MornyeResolveResponse) {
        val inputs = preview.tracks.map { t ->
            MornyeAcquireTrackInput(
                title = t.title,
                artist = t.artist,
                album = t.album,
                durationSecs = t.durationSecs,
                externalUrl = t.externalUrl,
                isrc = t.isrc,
                inLibrary = t.inLibrary,
            )
        }
        _uiState.update {
            it.copy(
                mornyeDownloadOptions = MornyeDownloadOptionsUi(
                    title = preview.title,
                    tracks = inputs,
                    defaultCreatePlaylist = preview.kind.equals("playlist", ignoreCase = true),
                    suggestedPlaylistName = preview.title,
                ),
                mornyeBatchError = null,
            )
        }
    }

    fun dismissMornyeDownloadOptions() {
        _uiState.update {
            it.copy(
                mornyeDownloadOptions = null,
                isSubmittingMornyeBatch = false,
                mornyeBatchError = null,
            )
        }
    }

    fun acquireMornyeBatch(
        backend: MornyeAcquireBackend,
        quality: MornyeAcquireQuality,
        createPlaylist: Boolean,
        playlistName: String?,
        skipInLibrary: Boolean,
    ) {
        val options = _uiState.value.mornyeDownloadOptions ?: return
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            _uiState.update {
                it.copy(mornyeBatchError = "Connect online to queue downloads")
            }
            return
        }
        if (_uiState.value.isSubmittingMornyeBatch) return

        val resolvedPlaylistName = if (createPlaylist) {
            playlistName?.trim()?.takeIf { it.isNotEmpty() } ?: options.suggestedPlaylistName
        } else {
            null
        }
        val batchRequest = MornyeAcquireBatchRequest(
            tracks = options.tracks,
            backend = backend,
            quality = quality,
            createPlaylist = createPlaylist,
            playlistName = resolvedPlaylistName,
            skipInLibrary = skipInLibrary,
        )

        _uiState.update { it.copy(isSubmittingMornyeBatch = true, mornyeBatchError = null) }
        viewModelScope.launch {
            val result = apiClient.acquireMornyeBatch(cfg, batchRequest)
            result.fold(
                onSuccess = { resp ->
                    _uiState.update {
                        it.copy(
                            mornyeDownloadOptions = null,
                            isSubmittingMornyeBatch = false,
                            mornyeBatchError = null,
                            mornyeResolveSheetOpen = false,
                            mornyeResolvedPreview = null,
                        )
                    }
                    val count = resp.queuedCount
                    val label = if (count == 1) "1 track" else "$count tracks"
                    showNotice("Added $label to queue")
                    refreshTransferSnapshotAsync()
                    viewModelScope.launch {
                        delay(650L)
                        refreshTransferSnapshotAsync()
                    }
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            isSubmittingMornyeBatch = false,
                            mornyeBatchError = err.localizedMessage ?: "Failed to queue download",
                        )
                    }
                },
            )
        }
    }

    fun acquireMornyeTrack(track: MornyeSearchTrack) {
        val match = FfiOnlineTrackMatch(
            id = track.id,
            mbid = "",
            releaseMbid = null,
            title = track.title,
            artist = track.artist,
            artistId = null,
            album = track.album.orEmpty(),
            albumId = null,
            durationSecs = (track.durationSecs ?: 0L).coerceAtLeast(0L).toUInt(),
            year = null,
            coverUrl = track.coverUrl,
            variantLabel = null,
            provider = track.source,
        )
        acquireAndPlayTrack(match)
    }

    fun acquireMornyeResolvedTrack(track: MornyeResolvedTrack) {
        val matchedId = track.matchedSongId?.trim()?.takeIf { it.isNotEmpty() }
        if (track.inLibrary && matchedId != null) {
            viewModelScope.launch {
                playLibrarySongById(matchedId, track.title)
            }
            return
        }
        val match = FfiOnlineTrackMatch(
            id = track.externalUrl ?: "${track.artist}::${track.title}::${track.index}",
            mbid = "",
            releaseMbid = null,
            title = track.title,
            artist = track.artist,
            artistId = null,
            album = track.album.orEmpty(),
            albumId = null,
            durationSecs = (track.durationSecs ?: 0L).coerceAtLeast(0L).toUInt(),
            year = null,
            coverUrl = track.coverUrl,
            variantLabel = null,
            provider = "mornye",
        )
        acquireAndPlayTrack(match)
    }

    fun searchDeepCatalogMusicBrainz() {
        val trimmed = _uiState.value.searchQuery.trim()
        if (trimmed.isEmpty()) return
        if (_uiState.value.config.offlineOnly) {
            showNotice("Connect online to search MusicBrainz")
            return
        }
        remoteSearchJob?.cancel()
        val rGen = remoteSearchGen.incrementAndGet()
        _uiState.update { it.copy(isSearchingRemote = true, remoteSearchError = null) }
        remoteSearchJob = viewModelScope.launch {
            runRemoteSearch(query = trimmed, provider = "musicbrainz", gen = rGen, isOfflineOnly = false)
        }
    }

    private fun launchSplitSearch(
        query: String,
        localDelayMs: Long,
        remoteDelayMs: Long,
        isOfflineOnly: Boolean,
    ) {
        localSearchJob?.cancel()
        remoteSearchJob?.cancel()
        mornyeSearchJob?.cancel()
        val lGen = localSearchGen.incrementAndGet()
        val rGen = remoteSearchGen.incrementAndGet()
        val mGen = mornyeSearchGen.incrementAndGet()

        val shouldSearchMornye = !isOfflineOnly &&
            _uiState.value.mornyeAvailable &&
            _uiState.value.selectedMornyeProviders.isNotEmpty()
        val selectedProviders = _uiState.value.selectedMornyeProviders.toList()

        _uiState.update {
            it.copy(
                isSearching = true,
                isSearchingRemote = !isOfflineOnly,
                remoteSearchError = null,
                isSearchingMornye = shouldSearchMornye,
                mornyeSearchError = null,
                mornyeSearchResults = if (!shouldSearchMornye) null else it.mornyeSearchResults,
            )
        }

        localSearchJob = viewModelScope.launch {
            if (localDelayMs > 0L) delay(localDelayMs)
            runLocalSearch(query = query, gen = lGen, isOfflineOnly = isOfflineOnly)
        }

        if (!isOfflineOnly) {
            remoteSearchJob = viewModelScope.launch {
                if (remoteDelayMs > 0L) delay(remoteDelayMs)
                runRemoteSearch(query = query, provider = null, gen = rGen, isOfflineOnly = false)
            }
        }

        if (shouldSearchMornye) {
            mornyeSearchJob = viewModelScope.launch {
                if (remoteDelayMs > 0L) delay(remoteDelayMs)
                runMornyeSearch(query = query, sources = selectedProviders, gen = mGen)
            }
        }
    }

    private suspend fun runMornyeSearch(
        query: String,
        sources: List<String>,
        gen: Long,
    ) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly || sources.isEmpty()) {
            if (mornyeSearchGen.get() == gen) {
                _uiState.update { it.copy(isSearchingMornye = false) }
            }
            return
        }
        val result = apiClient.searchMornye(cfg, query = query, sources = sources, limit = 15)
        if (mornyeSearchGen.get() != gen || !_uiState.value.searchQuery.trim().equals(query, ignoreCase = true)) {
            return
        }
        result.fold(
            onSuccess = { resp ->
                _uiState.update {
                    it.copy(
                        mornyeSearchResults = resp,
                        isSearchingMornye = false,
                        mornyeSearchError = null,
                    )
                }
            },
            onFailure = { err ->
                _uiState.update {
                    it.copy(
                        isSearchingMornye = false,
                        mornyeSearchError = err.localizedMessage ?: "Provider search failed",
                    )
                }
            },
        )
    }

    private fun launchMornyeUrlResolve(
        url: String,
        delayMs: Long,
        openSheetImmediately: Boolean,
        titleHint: String?,
    ) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) {
            showNotice("Connect online to resolve music links")
            return
        }
        if (mornyeResolveJob?.isActive == true && lastResolvingMornyeUrl == url) {
            if (openSheetImmediately) {
                _uiState.update { it.copy(mornyeResolveSheetOpen = true) }
            }
            return
        }
        mornyeResolveJob?.cancel()
        val gen = mornyeResolveGen.incrementAndGet()
        lastResolvingMornyeUrl = url
        _uiState.update {
            it.copy(
                isResolvingMornyeUrl = true,
                mornyeResolveSheetOpen = openSheetImmediately || it.mornyeResolveSheetOpen,
                mornyeResolveTitleHint = titleHint ?: it.mornyeResolveTitleHint,
                mornyeResolveError = null,
                mornyeResolvedPreview = if (openSheetImmediately) null else it.mornyeResolvedPreview,
            )
        }
        mornyeResolveJob = viewModelScope.launch {
            if (delayMs > 0L) delay(delayMs)
            val result = apiClient.resolveMornyeUrl(cfg, url)
            if (mornyeResolveGen.get() != gen) return@launch
            result.fold(
                onSuccess = { resolved ->
                    _uiState.update {
                        it.copy(
                            isResolvingMornyeUrl = false,
                            mornyeResolveError = null,
                            mornyeResolvedPreview = resolved,
                            mornyeResolveSheetOpen = true,
                            mornyeResolveTitleHint = resolved.title,
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            isResolvingMornyeUrl = false,
                            mornyeResolveError = err.localizedMessage ?: "Failed to resolve music link",
                        )
                    }
                },
            )
        }
    }

    private suspend fun runLocalSearch(query: String, gen: Long, isOfflineOnly: Boolean) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null) {
            if (localSearchGen.get() == gen) {
                _uiState.update { it.copy(isSearching = false) }
            }
            return
        }
        val local = try {
            withContext(Dispatchers.IO) {
                core.searchLocal(query = query, limit = 30u)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
        if (localSearchGen.get() != gen || !_uiState.value.searchQuery.trim().equals(query, ignoreCase = true)) {
            return
        }
        _uiState.update { state ->
            state.copy(
                searchResults = if (local != null) {
                    mergeLocalSearchResults(
                        current = state.searchResults,
                        local = local,
                        isOfflineOnly = isOfflineOnly,
                    )
                } else {
                    state.searchResults
                },
                isSearching = false,
            )
        }
    }

    private suspend fun runRemoteSearch(query: String, provider: String?, gen: Long, isOfflineOnly: Boolean) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null || isOfflineOnly) {
            if (remoteSearchGen.get() == gen) {
                _uiState.update { it.copy(isSearchingRemote = false) }
            }
            return
        }
        try {
            val remote = withContext(Dispatchers.IO) {
                core.searchRemote(query = query, provider = provider, limit = 20u)
            }
            if (remoteSearchGen.get() != gen || !_uiState.value.searchQuery.trim().equals(query, ignoreCase = true)) {
                return
            }
            _uiState.update { state ->
                state.copy(
                    searchResults = mergeRemoteCatalogResults(
                        current = state.searchResults,
                        query = query,
                        remote = remote,
                    ),
                    isSearchingRemote = false,
                    remoteSearchError = null,
                )
            }
            resolveOwnedRemoteTracksFor(remote.tracks)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (remoteSearchGen.get() != gen) return
            _uiState.update {
                it.copy(
                    isSearchingRemote = false,
                    remoteSearchError = e.localizedMessage ?: "Catalog search failed",
                )
            }
        }
    }

    fun openRemoteAlbum(album: FfiOnlineAlbumMatch, returnToArtist: FfiOnlineArtistMatch? = null) {
        if (_uiState.value.config.offlineOnly) {
            showNotice("Connect online to view catalog album")
            return
        }
        remoteAlbumJob?.cancel()
        downloadAlbumJob?.cancel()
        downloadAlbumGen.incrementAndGet()
        val gen = remoteAlbumGen.incrementAndGet()
        _uiState.update {
            it.copy(
                remoteAlbumDetail = RemoteAlbumDetailUi(
                    album = album,
                    tracks = emptyList(),
                    isLoading = true,
                    error = null,
                    isDownloading = false,
                    downloadMessage = null,
                    downloadIsError = false,
                    returnToArtist = returnToArtist,
                ),
            )
        }
        remoteAlbumJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (remoteAlbumGen.get() == gen) {
                    _uiState.update { state ->
                        state.copy(
                            remoteAlbumDetail = state.remoteAlbumDetail?.copy(
                                isLoading = false,
                                error = "Core client is not initialized",
                            ),
                        )
                    }
                }
                return@launch
            }
            try {
                val detail: FfiRemoteAlbumDetail = withContext(Dispatchers.IO) {
                    core.getRemoteAlbum(album.id)
                }
                if (remoteAlbumGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            album = detail.album,
                            tracks = detail.tracks,
                            isLoading = false,
                            error = null,
                        ),
                    )
                }
                resolveOwnedRemoteTracksFor(detail.tracks)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (remoteAlbumGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isLoading = false,
                            error = e.localizedMessage ?: "Failed to load album tracks",
                        ),
                    )
                }
            }
        }
    }

    fun closeRemoteAlbum() {
        remoteAlbumJob?.cancel()
        remoteAlbumGen.incrementAndGet()
        downloadAlbumJob?.cancel()
        downloadAlbumGen.incrementAndGet()
        val returnArtist = _uiState.value.remoteAlbumDetail?.returnToArtist
        val currentArtistSheet = _uiState.value.remoteArtistDetail
        _uiState.update { it.copy(remoteAlbumDetail = null) }
        if (returnArtist != null && currentArtistSheet == null) {
            openRemoteArtist(returnArtist)
        }
    }

    fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            _uiState.update { state ->
                val current = state.remoteAlbumDetail ?: return@update state
                if (current.album.id != album.id) return@update state
                state.copy(
                    remoteAlbumDetail = current.copy(
                        isDownloading = false,
                        downloadMessage = "Connect online to download albums",
                        downloadIsError = true,
                    ),
                )
            }
            return
        }
        val activeDetail = _uiState.value.remoteAlbumDetail
        if (activeDetail != null && activeDetail.album.id == album.id && activeDetail.isDownloading) {
            return
        }
        downloadAlbumJob?.cancel()
        val gen = downloadAlbumGen.incrementAndGet()
        _uiState.update { state ->
            val current = state.remoteAlbumDetail ?: return@update state
            if (current.album.id != album.id) return@update state
            state.copy(
                remoteAlbumDetail = current.copy(
                    isDownloading = true,
                    downloadMessage = null,
                    downloadIsError = false,
                ),
            )
        }
        downloadAlbumJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (downloadAlbumGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    if (current.album.id != album.id) return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isDownloading = false,
                            downloadMessage = "Core client is not initialized",
                            downloadIsError = true,
                        ),
                    )
                }
                return@launch
            }
            try {
                withContext(Dispatchers.IO) {
                    core.downloadRemoteAlbum(album)
                }
                if (downloadAlbumGen.get() != gen) return@launch
                val displayMsg = formatDownloadAlbumQueuedMessage(album.title)
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    if (current.album.id != album.id) return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isDownloading = false,
                            downloadMessage = displayMsg,
                            downloadIsError = false,
                        ),
                    )
                }
                showNotice(displayMsg)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (downloadAlbumGen.get() != gen) return@launch
                val errMsg = e.localizedMessage ?: "Failed to queue album download"
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    if (current.album.id != album.id) return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isDownloading = false,
                            downloadMessage = errMsg,
                            downloadIsError = true,
                        ),
                    )
                }
            }
        }
    }

    fun openRemoteArtist(artist: FfiOnlineArtistMatch) {
        if (_uiState.value.config.offlineOnly) {
            showNotice("Connect online to view catalog artist")
            return
        }
        remoteAlbumJob?.cancel()
        remoteAlbumGen.incrementAndGet()
        downloadAlbumJob?.cancel()
        downloadAlbumGen.incrementAndGet()
        remoteArtistJob?.cancel()
        val gen = remoteArtistGen.incrementAndGet()
        _uiState.update {
            it.copy(
                remoteAlbumDetail = null,
                remoteArtistDetail = RemoteArtistDetailUi(
                    artist = artist,
                    detail = null,
                    isLoading = true,
                    error = null,
                ),
            )
        }
        remoteArtistJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (remoteArtistGen.get() == gen) {
                    _uiState.update { state ->
                        state.copy(
                            remoteArtistDetail = state.remoteArtistDetail?.copy(
                                isLoading = false,
                                error = "Core client is not initialized",
                            ),
                        )
                    }
                }
                return@launch
            }
            try {
                val detail = withContext(Dispatchers.IO) {
                    core.getRemoteArtist(artistId = artist.id, name = artist.name)
                }
                if (remoteArtistGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteArtistDetail ?: return@update state
                    if (detail != null) {
                        state.copy(
                            remoteArtistDetail = current.copy(
                                artist = detail.artist,
                                detail = detail,
                                isLoading = false,
                                error = null,
                            ),
                        )
                    } else {
                        state.copy(
                            remoteArtistDetail = current.copy(
                                isLoading = false,
                                error = "Artist details were not found in the catalog",
                            ),
                        )
                    }
                }
                if (detail != null) {
                    resolveOwnedRemoteTracksFor(detail.topTracks)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (remoteArtistGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteArtistDetail ?: return@update state
                    state.copy(
                        remoteArtistDetail = current.copy(
                            isLoading = false,
                            error = e.localizedMessage ?: "Failed to load artist details",
                        ),
                    )
                }
            }
        }
    }

    fun closeRemoteArtist() {
        remoteArtistJob?.cancel()
        _uiState.update { it.copy(remoteArtistDetail = null) }
    }

    fun acquireAndPlayTrack(match: FfiOnlineTrackMatch) {
        val key = acquireTrackKey(match)
        val currentState = _uiState.value.acquireStates[key]
        val ownedTrack = _uiState.value.ownedRemoteTracks[key]

        when (currentState) {
            RemoteAcquireUiState.Queuing -> return
            is RemoteAcquireUiState.Queued -> {
                setShowTransfersSheet(true)
                return
            }
            is RemoteAcquireUiState.NeedsChoice -> {
                openSourceChoicePicker(key)
                return
            }
            is RemoteAcquireUiState.InLibrary -> {
                if (ownedTrack != null) {
                    playTrack(ownedTrack, sourceLabel = "Catalog")
                } else {
                    viewModelScope.launch {
                        playLibrarySongById(currentState.songId, match.title)
                    }
                }
                return
            }
            null -> {
                if (ownedTrack != null) {
                    playTrack(ownedTrack, sourceLabel = "Catalog")
                    return
                }
            }
        }

        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Acquire requires an online connection")
            return
        }

        viewModelScope.launch {
            _uiState.update {
                it.copy(acquireStates = it.acquireStates + (key to RemoteAcquireUiState.Queuing))
            }

            // Connect shared acquire WS before HTTP POST so early server-pushed stages cannot be missed.
            ensureAcquireUpdatesSocket(cfg)

            val outcome = apiClient.acquireAndPlay(
                config = cfg,
                artist = match.artist,
                title = match.title,
                album = match.album.trim().takeIf { it.isNotEmpty() },
                recordingMbid = match.mbid.trim().takeIf { it.isNotEmpty() },
                durationSecs = match.durationSecs.toLong().takeIf { it > 0L },
            )
            when (outcome) {
                is AcquireAndPlayOutcome.AlreadyOwned -> {
                    val resolvedTrack = syncAndFindTrackById(outcome.songId)
                    _uiState.update { st ->
                        st.copy(
                            acquireStates = st.acquireStates + (
                                key to RemoteAcquireUiState.InLibrary(outcome.songId)
                            ),
                            ownedRemoteTracks = if (resolvedTrack != null) {
                                st.ownedRemoteTracks + (key to resolvedTrack)
                            } else {
                                st.ownedRemoteTracks
                            },
                        )
                    }
                    showNotice("\"${match.title}\" is already in your library — tap to play")
                }

                is AcquireAndPlayOutcome.Queued -> {
                    val now = System.currentTimeMillis()
                    val entry = AcquireTrackingEntry(
                        requestId = outcome.requestId,
                        trackKey = key,
                        title = match.title,
                        artist = match.artist,
                        queuedAtMs = now,
                    )
                    activeAcquireEntries[outcome.requestId] = entry
                    _uiState.update { st ->
                        st.copy(
                            acquireStates = st.acquireStates + (
                                key to RemoteAcquireUiState.Queued(
                                    requestId = outcome.requestId,
                                    stageLabel = "QUEUED",
                                    title = match.title,
                                    artist = match.artist,
                                    isDownloading = false,
                                    queuedAtMs = now,
                                )
                            ),
                        )
                    }
                    showNotice("Queued \"${match.title}\" — tracking in Transfers")
                    replayBufferedAcquireEvents(outcome.requestId)
                    scheduleAcquireWatchdog(outcome.requestId, entry)
                    refreshTransferSnapshotAsync()
                }

                is AcquireAndPlayOutcome.Failed -> {
                    _uiState.update { it.copy(acquireStates = it.acquireStates - key) }
                    showNotice(outcome.message, isError = true)
                }
            }
        }
    }

    fun openSourceChoicePicker(trackKey: String) {
        val state = _uiState.value.acquireStates[trackKey] as? RemoteAcquireUiState.NeedsChoice ?: return
        _uiState.update {
            it.copy(
                activeSourceChoice = ActiveSourceChoiceUi(
                    trackKey = trackKey,
                    title = state.title,
                    artist = state.artist,
                    requestId = state.requestId,
                    searchId = state.searchId,
                    bestScore = state.bestScore,
                    threshold = state.threshold,
                    candidates = state.candidates,
                ),
            )
        }
    }

    fun dismissSourceChoicePicker() {
        _uiState.update { it.copy(activeSourceChoice = null) }
    }

    fun pickAcquireCandidate(candidate: AcquireCandidateGroup) {
        val choice = _uiState.value.activeSourceChoice ?: return
        if (choice.isSubmitting) return
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            _uiState.update {
                it.copy(activeSourceChoice = choice.copy(error = "Connect online to queue download"))
            }
            return
        }

        _uiState.update {
            it.copy(activeSourceChoice = choice.copy(isSubmitting = true, error = null))
        }

        viewModelScope.launch {
            ensureAcquireUpdatesSocket(cfg)
            val result = apiClient.queueManualDownload(
                config = cfg,
                searchId = choice.searchId,
                candidate = candidate,
            )
            result.fold(
                onSuccess = {
                    val now = System.currentTimeMillis()
                    val entry = AcquireTrackingEntry(
                        requestId = choice.requestId,
                        trackKey = choice.trackKey,
                        title = choice.title,
                        artist = choice.artist,
                        queuedAtMs = now,
                    )
                    activeAcquireEntries[choice.requestId] = entry
                    _uiState.update { st ->
                        st.copy(
                            activeSourceChoice = null,
                            acquireStates = st.acquireStates + (
                                choice.trackKey to RemoteAcquireUiState.Queued(
                                    requestId = choice.requestId,
                                    stageLabel = "DOWNLOADING",
                                    title = choice.title,
                                    artist = choice.artist,
                                    isDownloading = true,
                                    queuedAtMs = now,
                                )
                            ),
                        )
                    }
                    scheduleAcquireWatchdog(choice.requestId, entry)
                    refreshTransferSnapshotAsync()
                    showNotice("Downloading \"${choice.title}\" from ${candidate.source}")
                },
                onFailure = { err ->
                    _uiState.update { st ->
                        val cur = st.activeSourceChoice ?: return@update st
                        st.copy(
                            activeSourceChoice = cur.copy(
                                isSubmitting = false,
                                error = err.localizedMessage ?: "Failed to queue source",
                            ),
                        )
                    }
                },
            )
        }
    }

    private suspend fun ensureAcquireUpdatesSocket(cfg: PersistedAppConfig) {
        val normalizedUrl = cfg.serverUrl.trim().trimEnd('/')
        var wasReconnect = false
        val needsOpen = acquireWsMutex.withLock {
            val current = acquireWsSocket
            if (current != null && acquireWsServerUrl == normalizedUrl) {
                false
            } else {
                current?.cancel()
                acquireWsSocket = null
                acquireWsServerUrl = normalizedUrl
                wasReconnect = acquireWsHadDisconnect
                true
            }
        }
        if (!needsOpen) return

        val opened = apiClient.connectAcquireUpdatesSocket(
            config = cfg,
            onEvent = { requestId, event ->
                handleIncomingAcquireEvent(requestId, event)
            },
            onDisconnected = { _ ->
                viewModelScope.launch {
                    val hasPending = activeAcquireEntries.isNotEmpty() ||
                        _uiState.value.acquireStates.values.any { it is RemoteAcquireUiState.Queued }
                    acquireWsMutex.withLock {
                        acquireWsSocket = null
                        if (hasPending) {
                            acquireWsHadDisconnect = true
                        }
                    }
                    if (hasPending) {
                        delay(1_500L)
                        val latestCfg = _uiState.value.config
                        val stillPending = activeAcquireEntries.isNotEmpty() ||
                            _uiState.value.acquireStates.values.any { it is RemoteAcquireUiState.Queued }
                        if (stillPending && !latestCfg.offlineOnly && latestCfg.isConfigured) {
                            ensureAcquireUpdatesSocket(latestCfg)
                            refreshTransferSnapshotAsync()
                        }
                    }
                }
            },
        )
        var reconnectedNow = false
        acquireWsMutex.withLock {
            if (opened != null && acquireWsServerUrl == normalizedUrl) {
                acquireWsSocket?.cancel()
                acquireWsSocket = opened
                if (wasReconnect) {
                    acquireWsHadDisconnect = false
                    reconnectedNow = true
                }
            } else {
                opened?.cancel()
            }
        }
        if (reconnectedNow) {
            refreshTransferSnapshotAsync()
            reconcilePendingAcquires()
        }
    }

    private fun closeAcquireUpdatesSocket() {
        acquireWatchdogJobs.values.forEach { it.cancel() }
        acquireWatchdogJobs.clear()
        activeAcquireEntries.clear()
        earlyAcquireEvents.clear()
        acquireWsSocket?.cancel()
        acquireWsSocket = null
        acquireWsServerUrl = null
        acquireWsHadDisconnect = false
    }

    private fun handleIncomingAcquireEvent(requestId: String, event: AcquireWsEvent) {
        val entry = activeAcquireEntries[requestId]
        if (entry == null) {
            val now = System.currentTimeMillis()
            earlyAcquireEvents.entries.removeIf { (_, events) ->
                events.lastOrNull()?.first?.let { now - it > 60_000L } ?: true
            }
            val list = earlyAcquireEvents.computeIfAbsent(requestId) { java.util.Collections.synchronizedList(mutableListOf()) }
            list.add(now to event)
            return
        }
        viewModelScope.launch {
            applyAcquireEvent(entry, event)
        }
    }

    private fun replayBufferedAcquireEvents(requestId: String) {
        val buffered = earlyAcquireEvents.remove(requestId) ?: return
        val entry = activeAcquireEntries[requestId] ?: return
        val snapshot = synchronized(buffered) { buffered.map { it.second } }
        if (snapshot.isEmpty()) return
        viewModelScope.launch {
            snapshot.forEach { event ->
                if (activeAcquireEntries.containsKey(requestId)) {
                    applyAcquireEvent(entry, event)
                }
            }
        }
    }

    private suspend fun applyAcquireEvent(entry: AcquireTrackingEntry, event: AcquireWsEvent) {
        when (event) {
            is AcquireWsEvent.Progress -> {
                val previous = _uiState.value.acquireStates[entry.trackKey]
                if (previous is RemoteAcquireUiState.InLibrary) return
                val becameDownloading = event.isDownloading &&
                    (previous as? RemoteAcquireUiState.Queued)?.isDownloading != true
                _uiState.update { st ->
                    val existing = st.acquireStates[entry.trackKey]
                    if (existing is RemoteAcquireUiState.InLibrary) {
                        st
                    } else {
                        val queuedAtMs = (existing as? RemoteAcquireUiState.Queued)?.queuedAtMs ?: entry.queuedAtMs
                        st.copy(
                            acquireStates = st.acquireStates + (
                                entry.trackKey to RemoteAcquireUiState.Queued(
                                    requestId = entry.requestId,
                                    stageLabel = event.stageLabel,
                                    title = entry.title,
                                    artist = entry.artist,
                                    isDownloading = event.isDownloading,
                                    queuedAtMs = queuedAtMs,
                                )
                            ),
                        )
                    }
                }
                if (becameDownloading) {
                    refreshTransferSnapshotAsync()
                }
            }

            is AcquireWsEvent.NeedsManualChoice -> {
                if (event.candidates.isEmpty()) {
                    cleanupAcquireTracking(entry.requestId)
                    _uiState.update { it.copy(acquireStates = it.acquireStates - entry.trackKey) }
                    showNotice("No Soulseek sources matched \"${entry.title}\"", isError = true)
                    return
                }
                _uiState.update { st ->
                    st.copy(
                        acquireStates = st.acquireStates + (
                            entry.trackKey to RemoteAcquireUiState.NeedsChoice(
                                requestId = entry.requestId,
                                title = entry.title,
                                artist = entry.artist,
                                searchId = event.searchId,
                                bestScore = event.bestScore,
                                threshold = event.threshold,
                                candidates = event.candidates,
                            )
                        ),
                    )
                }
                refreshTransferSnapshotAsync()
                showNotice("\"${entry.title}\" needs a source choice — tap Pick Source")
            }

            is AcquireWsEvent.Ready -> {
                cleanupAcquireTracking(entry.requestId)
                val songId = event.songId?.takeIf { it.isNotBlank() }
                val resolvedTrack = if (songId != null) {
                    syncAndFindTrackById(songId)
                } else {
                    withContext(Dispatchers.IO) {
                        runCatching { SoulbeetCoreProvider.getOrNull()?.syncNow(forceFull = false) }
                    }
                    refreshLibrarySnapshot()
                    null
                }
                val resolvedSongId = songId ?: resolvedTrack?.id
                _uiState.update { st ->
                    val nextAcquireStates = if (resolvedSongId != null) {
                        st.acquireStates + (entry.trackKey to RemoteAcquireUiState.InLibrary(resolvedSongId))
                    } else {
                        st.acquireStates - entry.trackKey
                    }
                    val nextOwned = if (resolvedTrack != null) {
                        st.ownedRemoteTracks + (entry.trackKey to resolvedTrack)
                    } else {
                        st.ownedRemoteTracks
                    }
                    val nextChoice = st.activeSourceChoice?.takeUnless { it.requestId == entry.requestId }
                    st.copy(
                        acquireStates = nextAcquireStates,
                        ownedRemoteTracks = nextOwned,
                        activeSourceChoice = nextChoice,
                    )
                }
                refreshTransferSnapshotAsync()
                showNotice("\"${entry.title}\" added to library")
            }

            is AcquireWsEvent.Failed -> {
                cleanupAcquireTracking(entry.requestId)
                _uiState.update { st ->
                    st.copy(
                        acquireStates = st.acquireStates - entry.trackKey,
                        activeSourceChoice = st.activeSourceChoice?.takeUnless { it.requestId == entry.requestId },
                    )
                }
                refreshTransferSnapshotAsync()
                showNotice(event.message, isError = true)
            }
        }
    }

    private fun scheduleAcquireWatchdog(requestId: String, entry: AcquireTrackingEntry) {
        acquireWatchdogJobs.remove(requestId)?.cancel()
        acquireWatchdogJobs[requestId] = viewModelScope.launch {
            val reconcileCheckDelayMs = STALE_ACQUIRE_CLEAR_THRESHOLD_MS + 5_000L
            delay(reconcileCheckDelayMs)
            if (!activeAcquireEntries.containsKey(requestId)) return@launch
            refreshTransferSnapshotAsync()
            delay((10 * 60 * 1000L) - reconcileCheckDelayMs)
            if (!activeAcquireEntries.containsKey(requestId)) return@launch
            cleanupAcquireTracking(requestId)
            val current = _uiState.value.acquireStates[entry.trackKey]
            if (current is RemoteAcquireUiState.Queued) {
                _uiState.update { it.copy(acquireStates = it.acquireStates - entry.trackKey) }
                showNotice("\"${entry.title}\" status timed out — check Transfers")
            }
        }
    }

    private fun cleanupAcquireTracking(requestId: String) {
        activeAcquireEntries.remove(requestId)
        acquireWatchdogJobs.remove(requestId)?.cancel()
        if (activeAcquireEntries.isEmpty()) {
            val socket = acquireWsSocket
            acquireWsSocket = null
            acquireWsHadDisconnect = false
            socket?.close(1000, "idle")
        }
    }

    private fun applyTransferSnapshot(snapshot: FfiTransferSnapshot) {
        _uiState.update { it.copy(transferSnapshot = snapshot) }
        reconcilePendingAcquires()
    }

    fun onAppResumed() {
        mediaBridge.ensureConnected()
        checkForAppUpdateIfStale()
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return

        val hasQueued = _uiState.value.acquireStates.values.any { it is RemoteAcquireUiState.Queued }
        if (hasQueued || activeAcquireEntries.isNotEmpty()) {
            viewModelScope.launch {
                ensureAcquireUpdatesSocket(cfg)
            }
            refreshTransferSnapshotAsync()
            reconcilePendingAcquires()
        }

        val nowElapsed = SystemClock.elapsedRealtime()
        val shouldRefresh = lastResumeRefreshElapsedMs == 0L ||
            (nowElapsed - lastResumeRefreshElapsedMs) >= RESUME_REFRESH_THROTTLE_MS
        if (!shouldRefresh) return

        lastResumeRefreshElapsedMs = nowElapsed
        fetchAndRestoreServerSessionIfNewer(cfg, forceCheck = false)
        if (_uiState.value.selectedTab == AppTab.DISCOVER || _uiState.value.contextualMixes.isEmpty()) {
            if (_uiState.value.contextualMixes.isEmpty() ||
                (nowElapsed - lastDiscoveryRefreshElapsedMs) >= RESUME_REFRESH_THROTTLE_MS
            ) {
                viewModelScope.launch {
                    refreshRemoteDiscoveryData(cfg)
                }
            }
        }
    }

    fun onAppStopped() {
        persistCurrentNavState()
        serverSessionPushJob?.cancel()
        serverSessionPushJob = null
        mediaBridge.persistSessionNow()
        appScope.launch {
            runCatching {
                mediaBridge.persistSessionNowAndAwait()
                flushServerSessionPush(useAppScope = true)
            }
        }
    }

    fun reconcilePendingAcquires() {
        if (_uiState.value.acquireStates.values.none { it is RemoteAcquireUiState.Queued }) return
        viewModelScope.launch {
            reconcileAcquiresMutex.withLock {
                val core = SoulbeetCoreProvider.getOrNull()
                val now = System.currentTimeMillis()
                val didSync = reconcilePendingAcquiresState(
                    readState = { _uiState.value },
                    updateState = { transform -> _uiState.update(transform) },
                    searchLocalTracks = { artist, title ->
                        if (core == null) {
                            emptyList()
                        } else {
                            withContext(Dispatchers.IO) {
                                buildList {
                                    runCatching {
                                        core.searchLocal(query = "$title $artist", limit = 15u).localTracks
                                    }.getOrNull()?.let(::addAll)
                                    if (isEmpty() && artist.isNotBlank()) {
                                        runCatching {
                                            core.searchLocal(query = artist, limit = 100u).localTracks
                                        }.getOrNull()?.let(::addAll)
                                    }
                                }
                            }
                        }
                    },
                    refreshLibrary = {
                        if (core != null && !core.isOfflineOnly() && !_uiState.value.config.offlineOnly) {
                            withContext(Dispatchers.IO) {
                                runCatching { core.syncNow(forceFull = false) }
                            }
                            refreshLibrarySnapshot()
                            true
                        } else {
                            false
                        }
                    },
                    onAcquireSettled = { requestId ->
                        cleanupAcquireTracking(requestId)
                    },
                    lastSyncMs = lastAcquireReconcileSyncMs,
                    nowMs = now,
                )
                if (didSync) {
                    lastAcquireReconcileSyncMs = now
                }
            }
        }
    }

    private fun refreshTransferSnapshotAsync() {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        if (_uiState.value.config.offlineOnly) return
        viewModelScope.launch(Dispatchers.IO) {
            val snap = runCatching { core.transferSnapshot() }.getOrNull() ?: return@launch
            applyTransferSnapshot(snap)
            if (!snap.connected && connectTransfersWsJob?.isActive != true) {
                connectTransfersWsJob = viewModelScope.launch(Dispatchers.IO) {
                    runCatching { core.connectTransfersWs() }
                }
            }
        }
    }

    private suspend fun syncAndFindTrackById(songId: String): FfiTrack? {
        val core = SoulbeetCoreProvider.getOrNull() ?: return null
        val track = withContext(Dispatchers.IO) {
            core.getTrack(songId) ?: run {
                runCatching { core.syncNow(forceFull = false) }
                core.getTrack(songId)
            }
        }
        refreshLibrarySnapshot()
        return track
    }

    private suspend fun playLibrarySongById(songId: String, fallbackTitle: String) {
        val track = syncAndFindTrackById(songId)
        if (track != null) {
            playTrack(track, sourceLabel = "Library")
        } else {
            playContainer("${AutoBrowseTree.PREFIX_TRACK}$songId", fallbackTitle)
        }
    }

    private fun resolveOwnedRemoteTracksFor(matches: List<FfiOnlineTrackMatch>) {
        if (matches.isEmpty()) return
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        viewModelScope.launch(Dispatchers.IO) {
            val state = _uiState.value
            val inMemoryPool = buildList {
                addAll(state.libraryTracks)
                state.searchResults?.localTracks?.let(::addAll)
                addAll(state.recentTracks)
            }
            val found = mutableMapOf<String, FfiTrack>()
            val remaining = mutableListOf<Pair<String, FfiOnlineTrackMatch>>()

            for (match in matches) {
                val key = acquireTrackKey(match)
                val cached = state.ownedRemoteTracks[key] ?: findMatchingLocalTrack(match, inMemoryPool)
                if (cached != null) {
                    found[key] = cached
                } else {
                    remaining.add(key to match)
                }
            }

            if (remaining.isNotEmpty()) {
                val searchedByArtist = HashMap<String, List<FfiTrack>>()
                val uniqueArtists = remaining.map { (_, m) -> m.artist.trim() }
                    .filter { it.isNotEmpty() }
                    .distinctBy { it.lowercase(java.util.Locale.ROOT) }
                    .take(12)
                for (artist in uniqueArtists) {
                    val hits = runCatching { core.searchLocal(query = artist, limit = 100u).localTracks }.getOrDefault(emptyList())
                    searchedByArtist[artist.lowercase(java.util.Locale.ROOT)] = hits
                }
                for ((key, match) in remaining) {
                    val artistPool = searchedByArtist[match.artist.trim().lowercase(java.util.Locale.ROOT)].orEmpty()
                    val candidate = findMatchingLocalTrack(match, artistPool)
                        ?: runCatching {
                            core.searchLocal(query = "${match.title} ${match.artist}", limit = 10u).localTracks
                        }.getOrNull()?.let { findMatchingLocalTrack(match, it) }
                    if (candidate != null) {
                        found[key] = candidate
                    }
                }
            }

            if (found.isNotEmpty()) {
                _uiState.update { st ->
                    val updatedAcquire = st.acquireStates.toMutableMap()
                    for ((key, track) in found) {
                        if (updatedAcquire[key] == null || updatedAcquire[key] is RemoteAcquireUiState.InLibrary) {
                            updatedAcquire[key] = RemoteAcquireUiState.InLibrary(track.id)
                        }
                    }
                    st.copy(
                        ownedRemoteTracks = st.ownedRemoteTracks + found,
                        acquireStates = updatedAcquire,
                    )
                }
            }
        }
    }

    // =========================================================================
    // Library Categories, Pinning & Container Drill-Down
    // =========================================================================

    fun setLibraryCategory(category: LibraryCategory) {
        navPrefs.edit().putString(KEY_NAV_LIBRARY_CATEGORY, category.name).apply()
        _uiState.update { it.copy(libraryCategory = category) }
        if (category == LibraryCategory.TRACKS &&
            _uiState.value.libraryTracks.isEmpty() &&
            !_uiState.value.libraryTracksLoading
        ) {
            loadLibraryTracks(reset = true)
        }
    }

    fun loadLibraryTracks(reset: Boolean = true, debounceMs: Long = 0L) {
        libraryTracksJob?.cancel()
        val gen = libraryTracksGen.incrementAndGet()
        val snapshot = _uiState.value
        val startOffset = if (reset) 0 else snapshot.libraryTracksNextOffset
        val query = snapshot.libraryTrackQuery.trim().takeIf { it.isNotEmpty() }
        val sort = snapshot.libraryTrackSort
        val ascending = snapshot.libraryTrackSortAsc
        val offlineOnly = snapshot.config.offlineOnly

        _uiState.update {
            it.copy(
                libraryTracksLoading = true,
                libraryTracksError = null,
            )
        }

        libraryTracksJob = viewModelScope.launch {
            if (debounceMs > 0L) {
                delay(debounceMs)
                if (libraryTracksGen.get() != gen) return@launch
            }
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (libraryTracksGen.get() == gen) {
                    _uiState.update {
                        it.copy(
                            libraryTracksLoading = false,
                            libraryTracksHasMore = false,
                        )
                    }
                }
                return@launch
            }
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    core.listTracks(
                        query = query,
                        sort = sort,
                        ascending = ascending,
                        offlineOnly = offlineOnly,
                        starredOnly = false,
                        limit = 100u,
                        offset = startOffset.toUInt(),
                    )
                }
            }
            if (libraryTracksGen.get() != gen) return@launch
            result.fold(
                onSuccess = { page ->
                    val total = page.totalCount.toLong()
                    val nextOffset = startOffset + page.tracks.size
                    val hasMore = page.tracks.isNotEmpty() && nextOffset.toLong() < total
                    _uiState.update { state ->
                        val merged = if (reset) {
                            page.tracks
                        } else {
                            (state.libraryTracks + page.tracks).distinctBy { it.id }
                        }
                        state.copy(
                            libraryTracks = merged,
                            libraryTracksTotal = total,
                            libraryTracksNextOffset = nextOffset,
                            libraryTracksHasMore = hasMore,
                            libraryTracksLoading = false,
                            libraryTracksError = null,
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            libraryTracksNextOffset = if (reset) 0 else it.libraryTracksNextOffset,
                            libraryTracksLoading = false,
                            libraryTracksHasMore = false,
                            libraryTracksError = err.localizedMessage ?: "Failed to load tracks",
                        )
                    }
                },
            )
        }
    }

    fun loadMoreLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksLoading || !state.libraryTracksHasMore || state.libraryTracksError != null) return
        loadLibraryTracks(reset = false)
    }

    fun retryLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksLoading) return
        loadLibraryTracks(reset = state.libraryTracks.isEmpty() || state.libraryTracksNextOffset == 0)
    }

    fun setLibraryTrackSort(sort: FfiTrackSort) {
        val current = _uiState.value
        val nextAsc = if (current.libraryTrackSort == sort) {
            !current.libraryTrackSortAsc
        } else {
            defaultAscendingForTrackSort(sort)
        }
        _uiState.update {
            it.copy(
                libraryTrackSort = sort,
                libraryTrackSortAsc = nextAsc,
            )
        }
        loadLibraryTracks(reset = true)
    }

    fun toggleLibraryTrackSortOrder() {
        _uiState.update { it.copy(libraryTrackSortAsc = !it.libraryTrackSortAsc) }
        loadLibraryTracks(reset = true)
    }

    fun setLibraryTrackQuery(query: String) {
        _uiState.update { it.copy(libraryTrackQuery = query) }
        loadLibraryTracks(reset = true, debounceMs = if (query.isBlank()) 0L else 200L)
    }

    fun setLibraryQuery(query: String) {
        when (_uiState.value.libraryCategory) {
            LibraryCategory.PLAYLISTS -> _uiState.update { it.copy(libraryPlaylistQuery = query) }
            LibraryCategory.ALBUMS -> _uiState.update { it.copy(libraryAlbumQuery = query) }
            LibraryCategory.ARTISTS -> _uiState.update { it.copy(libraryArtistQuery = query) }
            LibraryCategory.TRACKS -> setLibraryTrackQuery(query)
            else -> Unit
        }
    }

    private suspend fun fetchAllMatchingLibraryTracks(
        core: CoreClient,
        state: AppUiState,
        maxTracks: Int = 5000,
    ): List<FfiTrack> {
        val query = state.libraryTrackQuery.trim().takeIf { it.isNotEmpty() }
        val collected = ArrayList<FfiTrack>()
        val seen = HashSet<String>()
        var offset = 0
        while (collected.size < maxTracks) {
            val remaining = maxTracks - collected.size
            val pageLimit = remaining.coerceAtMost(500).toUInt()
            val page = core.listTracks(
                query = query,
                sort = state.libraryTrackSort,
                ascending = state.libraryTrackSortAsc,
                offlineOnly = state.config.offlineOnly,
                starredOnly = false,
                limit = pageLimit,
                offset = offset.toUInt(),
            )
            if (page.tracks.isEmpty()) break
            for (track in page.tracks) {
                if (seen.add(track.id)) {
                    collected.add(track)
                }
            }
            offset += page.tracks.size
            if (offset.toLong() >= page.totalCount.toLong() || page.tracks.size < pageLimit.toInt()) {
                break
            }
        }
        return collected
    }

    fun playAllLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksTotal <= 0L) return
        if (!state.libraryTracksHasMore &&
            state.libraryTracks.size.toLong() >= state.libraryTracksTotal &&
            state.libraryTracks.isNotEmpty()
        ) {
            libraryTracksActionJob?.cancel()
            playQueue(state.libraryTracks, startIndex = 0, sourceLabel = "Tracks")
            return
        }
        libraryTracksActionJob?.cancel()
        libraryTracksActionJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                runCatching { fetchAllMatchingLibraryTracks(core, state, maxTracks = 5000) }
                    .getOrDefault(state.libraryTracks)
            }
            if (tracks.isNotEmpty()) {
                playQueue(tracks, startIndex = 0, sourceLabel = "Tracks")
            }
        }
    }

    fun playShuffledLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksTotal <= 0L) return
        if (!state.libraryTracksHasMore &&
            state.libraryTracks.size.toLong() >= state.libraryTracksTotal &&
            state.libraryTracks.isNotEmpty()
        ) {
            libraryTracksActionJob?.cancel()
            playQueue(state.libraryTracks.shuffled(), startIndex = 0, sourceLabel = "Tracks (Shuffled)")
            return
        }
        libraryTracksActionJob?.cancel()
        libraryTracksActionJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                runCatching { fetchAllMatchingLibraryTracks(core, state, maxTracks = 5000) }
                    .getOrDefault(state.libraryTracks)
            }
            if (tracks.isNotEmpty()) {
                playQueue(tracks.shuffled(), startIndex = 0, sourceLabel = "Tracks (Shuffled)")
            }
        }
    }

    fun isPinned(target: FfiPinTarget): Boolean =
        _uiState.value.pinnedTargets.any { it.target == target }

    fun togglePin(target: FfiPinTarget, label: String) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        val currentState = _uiState.value
        val currentlyPinned = currentState.pinnedTargets.any { it.target == target }
        val currentlyDownloading = currentState.pinningTargets.containsKey(target)
        val currentlyUnpinning = currentState.unpinningTargets.contains(target)

        if ((currentlyPinned || currentlyDownloading) && !currentlyUnpinning) {
            val priorJob = pinOperationJobs[target]
            priorJob?.cancel()
            _uiState.update { state ->
                val nextPins = state.pinnedTargets.filterNot { it.target == target }
                val nextContainer = state.selectedContainer?.let { cur ->
                    if (cur.pinTarget == target) cur.copy(isPinned = false) else cur
                }
                state.copy(
                    pinnedTargets = nextPins,
                    pinningTargets = state.pinningTargets - target,
                    unpinningTargets = state.unpinningTargets + target,
                    selectedContainer = nextContainer,
                )
            }
            showNotice("Removed offline download for $label")
            lateinit var unpinJob: Job
            unpinJob = viewModelScope.launch(start = CoroutineStart.LAZY) {
                var cancelledByNewerOp = false
                try {
                    if (priorJob != null) {
                        withTimeoutOrNull(1_500L) {
                            runCatching { priorJob.join() }
                        }
                    }
                    ensureActive()
                    val unpinResult = withContext(Dispatchers.IO) {
                        runCatching { core.unpin(target) }
                    }
                    unpinResult.exceptionOrNull()?.let { err ->
                        if (err is CancellationException) throw err
                    }
                    unpinResult.onFailure { err ->
                        showNotice(
                            err.localizedMessage ?: "Failed to remove offline download for $label",
                            isError = true,
                        )
                    }
                } catch (ce: CancellationException) {
                    cancelledByNewerOp = true
                    throw ce
                } finally {
                    if (pinOperationJobs[target] === unpinJob) {
                        pinOperationJobs.remove(target)
                        _uiState.update { it.copy(unpinningTargets = it.unpinningTargets - target) }
                        if (!cancelledByNewerOp) {
                            refreshLibrarySnapshot()
                        }
                    }
                }
            }
            pinOperationJobs[target] = unpinJob
            unpinJob.start()
            return
        }

        // Optimistically show downloading state immediately on tap.
        val priorJob = pinOperationJobs[target]
        priorJob?.cancel()
        val nowEpochSecs = System.currentTimeMillis() / 1000L
        _uiState.update { state ->
            val nextPins = if (state.pinnedTargets.any { it.target == target }) {
                state.pinnedTargets
            } else {
                state.pinnedTargets + FfiPinState(target = target, pinnedAt = nowEpochSecs)
            }
            val nextContainer = state.selectedContainer?.let { cur ->
                if (cur.pinTarget == target) cur.copy(isPinned = true) else cur
            }
            state.copy(
                pinnedTargets = nextPins,
                pinningTargets = state.pinningTargets + (target to PinDownloadProgress(0, 0)),
                unpinningTargets = state.unpinningTargets - target,
                selectedContainer = nextContainer,
            )
        }

        lateinit var downloadJob: Job
        downloadJob = viewModelScope.launch(start = CoroutineStart.LAZY) {
            var cancelledByUser = false
            try {
                if (priorJob != null) {
                    withTimeoutOrNull(1_500L) {
                        runCatching { priorJob.join() }
                    }
                }
                ensureActive()
                val pinResult = withContext(Dispatchers.IO) {
                    runCatching { core.pin(target) }
                }
                pinResult.exceptionOrNull()?.let { err ->
                    if (err is CancellationException) throw err
                }
                val missing = pinResult.getOrElse { err ->
                    _uiState.update { state ->
                        val nextContainer = state.selectedContainer?.let { cur ->
                            if (cur.pinTarget == target) cur.copy(isPinned = false) else cur
                        }
                        state.copy(
                            pinnedTargets = state.pinnedTargets.filterNot { it.target == target },
                            pinningTargets = state.pinningTargets - target,
                            selectedContainer = nextContainer,
                        )
                    }
                    showNotice(
                        err.localizedMessage ?: "Failed to download $label for offline",
                        isError = true,
                    )
                    return@launch
                }

                if (missing.isEmpty()) {
                    showNotice("$label is ready offline")
                    return@launch
                }

                if (core.isOfflineOnly()) {
                    val unit = if (missing.size == 1) "track" else "tracks"
                    showNotice("Saved $label for offline · ${missing.size} $unit will download when online")
                    return@launch
                }

                val immediateBatch = missing.take(IMMEDIATE_PIN_DOWNLOAD_CAP)
                val batchTotal = immediateBatch.size
                _uiState.update { state ->
                    if (pinOperationJobs[target] === downloadJob) {
                        state.copy(
                            pinningTargets = state.pinningTargets + (target to PinDownloadProgress(0, batchTotal)),
                        )
                    } else {
                        state
                    }
                }
                val startMsg = if (missing.size > IMMEDIATE_PIN_DOWNLOAD_CAP) {
                    "Downloading $label for offline (${missing.size} tracks)..."
                } else {
                    val unit = if (missing.size == 1) "track" else "tracks"
                    "Downloading $label for offline (${missing.size} $unit)..."
                }
                showNotice(startMsg)

                val profile = _uiState.value.config.toQualityProfile()
                val completedCount = java.util.concurrent.atomic.AtomicInteger(0)
                val succeededCount = java.util.concurrent.atomic.AtomicInteger(0)
                val failedCount = java.util.concurrent.atomic.AtomicInteger(0)
                val downloadSemaphore = Semaphore(3)

                withContext(Dispatchers.IO) {
                    coroutineScope {
                        immediateBatch.map { trackId ->
                            async {
                                downloadSemaphore.withPermit {
                                    ensureActive()
                                    val outcome = runCatching {
                                        core.downloadTrack(
                                            trackId = trackId,
                                            profile = profile,
                                            pinned = false,
                                            pinSource = label,
                                        )
                                    }
                                    outcome.exceptionOrNull()?.let { err ->
                                        if (err is CancellationException) throw err
                                    }
                                    val succeeded = outcome.isSuccess
                                    if (succeeded) {
                                        succeededCount.incrementAndGet()
                                    } else {
                                        failedCount.incrementAndGet()
                                    }
                                    val done = completedCount.incrementAndGet()
                                    _uiState.update { state ->
                                        val nextOffline = if (succeeded) {
                                            state.offlineTrackIds + trackId
                                        } else {
                                            state.offlineTrackIds
                                        }
                                        val nextPinning = if (state.pinningTargets.containsKey(target)) {
                                            state.pinningTargets + (target to PinDownloadProgress(done, batchTotal))
                                        } else {
                                            state.pinningTargets
                                        }
                                        state.copy(
                                            offlineTrackIds = nextOffline,
                                            pinningTargets = nextPinning,
                                        )
                                    }
                                }
                            }
                        }.awaitAll()
                    }
                }

                val succeeded = succeededCount.get()
                val failed = failedCount.get()
                when {
                    succeeded == 0 && failed > 0 -> {
                        showNotice("Failed to download $label for offline", isError = true)
                    }
                    failed > 0 -> {
                        showNotice(
                            "Downloaded $succeeded of $batchTotal tracks for $label ($failed failed)",
                            isError = true,
                        )
                    }
                    missing.size > IMMEDIATE_PIN_DOWNLOAD_CAP -> {
                        enqueueImmediateAutoCache(_uiState.value.config.qualityProfileKey)
                        showNotice("Downloaded $batchTotal tracks for $label · caching remaining in background")
                    }
                    else -> {
                        showNotice("$label is ready offline")
                    }
                }
            } catch (ce: CancellationException) {
                cancelledByUser = true
                throw ce
            } finally {
                if (pinOperationJobs[target] === downloadJob) {
                    pinOperationJobs.remove(target)
                    _uiState.update { it.copy(pinningTargets = it.pinningTargets - target) }
                    if (!cancelledByUser) {
                        refreshLibrarySnapshot()
                    }
                }
            }
        }
        pinOperationJobs[target] = downloadJob
        downloadJob.start()
    }

    private fun enqueueImmediateAutoCache(qualityProfile: String) {
        runCatching {
            val constraints = Constraints.Builder()
                .setRequiredNetworkType(NetworkType.CONNECTED)
                .build()
            val input = Data.Builder()
                .putBoolean(OfflineSyncWorker.KEY_DRAIN_OUTBOX, false)
                .putBoolean(OfflineSyncWorker.KEY_RUN_SYNC, false)
                .putBoolean(OfflineSyncWorker.KEY_RUN_AUTO_CACHE, true)
                .putString(OfflineSyncWorker.KEY_QUALITY_PROFILE, qualityProfile)
                .build()
            val request = OneTimeWorkRequestBuilder<OfflineSyncWorker>()
                .setConstraints(constraints)
                .setInputData(input)
                .build()
            WorkManager.getInstance(appContext).enqueueUniqueWork(
                WORK_IMMEDIATE_AUTO_CACHE,
                ExistingWorkPolicy.REPLACE,
                request,
            )
        }
    }

    fun openPlaylistDetail(playlist: FfiPlaylist) {
        containerDetailJob?.cancel()
        val gen = containerDetailGeneration.incrementAndGet()
        containerDetailJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByPlaylist(playlist.id) }.getOrDefault(emptyList())
            }
            if (containerDetailGeneration.get() != gen) return@launch
            val target = FfiPinTarget.Playlist(playlist.id)
            val isStaticUser = isOwnedStaticUserPlaylist(playlist, _uiState.value.config.username)
            val kind = if (isStaticUser) ContainerKind.USER_PLAYLIST else ContainerKind.SMART_PLAYLIST
            persistContainerNavState(playlist.id, kind)
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = playlist.id,
                        kind = kind,
                        title = playlist.name,
                        subtitle = if (tracks.size == 1) "1 track" else "${tracks.size} tracks",
                        comment = playlist.comment,
                        coverArtId = playlist.coverArtId,
                        pinTarget = target,
                        isPinned = isPinned(target),
                        tracks = tracks,
                        slug = playlist.slug,
                        playlistKind = playlist.kind,
                    ),
                )
            }
        }
    }

    fun openAlbumDetail(album: FfiAlbum) {
        containerDetailJob?.cancel()
        val gen = containerDetailGeneration.incrementAndGet()
        containerDetailJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByAlbum(album.id) }.getOrDefault(emptyList())
            }
            if (containerDetailGeneration.get() != gen) return@launch
            val target = FfiPinTarget.Album(album.id)
            persistContainerNavState(album.id, ContainerKind.ALBUM)
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = album.id,
                        kind = ContainerKind.ALBUM,
                        title = album.name,
                        subtitle = buildString {
                            append(album.artistName)
                            album.year?.let { y -> append(" · $y") }
                        },
                        coverArtId = album.coverArtId,
                        pinTarget = target,
                        isPinned = isPinned(target),
                        tracks = tracks,
                    ),
                )
            }
        }
    }

    fun openArtistDetail(artist: FfiArtist) {
        containerDetailJob?.cancel()
        val gen = containerDetailGeneration.incrementAndGet()
        containerDetailJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                val albums = runCatching { core.listAlbums(artist.id) }.getOrDefault(emptyList())
                albums.flatMap { al ->
                    if (containerDetailGeneration.get() != gen) return@withContext emptyList()
                    runCatching { core.listTracksByAlbum(al.id) }.getOrDefault(emptyList())
                }
            }
            if (containerDetailGeneration.get() != gen) return@launch
            val target = FfiPinTarget.Artist(artist.id)
            persistContainerNavState(artist.id, ContainerKind.ARTIST)
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = artist.id,
                        kind = ContainerKind.ARTIST,
                        title = artist.name,
                        subtitle = "${artist.albumCount} albums · ${tracks.size} tracks",
                        coverArtId = artist.coverArtId,
                        pinTarget = target,
                        isPinned = isPinned(target),
                        tracks = tracks,
                    ),
                )
            }
        }
    }

    fun closeContainerDetail() {
        containerDetailJob?.cancel()
        containerDetailJob = null
        containerDetailGeneration.incrementAndGet()
        albumGuardPreviewJob?.cancel()
        albumGuardPreviewJob = null
        albumGuardPreviewGen.incrementAndGet()
        clearSavedContainerNavState()
        _uiState.update { it.copy(selectedContainer = null, isLoadingGuard = false) }
    }

    private fun persistCurrentNavState() {
        val state = _uiState.value
        val editor = navPrefs.edit()
            .putString(KEY_NAV_TAB, state.selectedTab.name)
            .putString(KEY_NAV_LIBRARY_CATEGORY, state.libraryCategory.name)
        val container = state.selectedContainer
        if (container != null) {
            editor.putString(KEY_NAV_CONTAINER_ID, container.id)
                .putString(KEY_NAV_CONTAINER_KIND, container.kind.name)
        }
        editor.apply()
    }

    private fun persistContainerNavState(id: String, kind: ContainerKind) {
        navPrefs.edit()
            .putString(KEY_NAV_CONTAINER_ID, id)
            .putString(KEY_NAV_CONTAINER_KIND, kind.name)
            .apply()
    }

    private fun clearSavedContainerNavState() {
        navPrefs.edit()
            .remove(KEY_NAV_CONTAINER_ID)
            .remove(KEY_NAV_CONTAINER_KIND)
            .apply()
    }

    private suspend fun restoreSavedContainerDetail(
        core: CoreClient,
        id: String,
        kind: ContainerKind,
    ) {
        when (kind) {
            ContainerKind.ALBUM -> {
                val album = _uiState.value.albums.firstOrNull { it.id == id }
                    ?: withContext(Dispatchers.IO) { runCatching { core.getAlbum(id) }.getOrNull() }
                if (album != null) {
                    openAlbumDetail(album)
                } else {
                    clearSavedContainerNavState()
                }
            }
            ContainerKind.ARTIST -> {
                val artist = _uiState.value.artists.firstOrNull { it.id == id }
                    ?: withContext(Dispatchers.IO) { runCatching { core.getArtist(id) }.getOrNull() }
                if (artist != null) {
                    openArtistDetail(artist)
                } else {
                    clearSavedContainerNavState()
                }
            }
            ContainerKind.USER_PLAYLIST,
            ContainerKind.SMART_PLAYLIST -> {
                val playlist = _uiState.value.playlists.firstOrNull { it.id == id }
                    ?: withContext(Dispatchers.IO) {
                        runCatching { core.listPlaylists() }.getOrDefault(emptyList()).firstOrNull { it.id == id }
                    }
                if (playlist != null) {
                    openPlaylistDetail(playlist)
                } else {
                    clearSavedContainerNavState()
                }
            }
        }
    }

    // =========================================================================
    // Static Playlist Management (Create, Rename/Edit, Delete, Add/Remove Tracks)
    // =========================================================================

    private fun tryAcquirePlaylistMutation(): Boolean {
        while (true) {
            val current = _uiState.value
            if (current.playlistMutationInFlight) return false
            if (_uiState.compareAndSet(current, current.copy(playlistMutationInFlight = true))) {
                return true
            }
        }
    }

    fun openAddToPlaylist(track: FfiTrack) {
        _uiState.update { it.copy(addToPlaylistTrack = track) }
    }

    fun dismissAddToPlaylist() {
        _uiState.update { it.copy(addToPlaylistTrack = null) }
    }

    fun createPlaylist(
        name: String,
        comment: String? = null,
        initialTrack: FfiTrack? = null,
    ) {
        val trimmedName = name.trim()
        if (trimmedName.isEmpty()) {
            showNotice("Playlist name cannot be empty", isError = true)
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to create a playlist", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        viewModelScope.launch {
            try {
                val result = apiClient.createPlaylist(
                    config = cfg,
                    name = trimmedName,
                    comment = comment?.trim()?.takeIf { it.isNotEmpty() },
                    public = null,
                    songIds = initialTrack?.let { listOf(it.id) },
                )
                result.fold(
                    onSuccess = { created ->
                        _uiState.update {
                            it.copy(
                                addToPlaylistTrack = if (initialTrack != null) null else it.addToPlaylistTrack,
                            )
                        }
                        syncAndRefreshPlaylists()
                        val msg = if (initialTrack != null) {
                            "Created \"${created.name}\" with \"${initialTrack.title}\""
                        } else {
                            "Created playlist \"${created.name}\""
                        }
                        showNotice(msg)
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to create playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    fun updatePlaylist(playlistId: String, name: String, comment: String?) {
        val trimmedName = name.trim()
        if (trimmedName.isEmpty()) {
            showNotice("Playlist name cannot be empty", isError = true)
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to edit playlists", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        viewModelScope.launch {
            try {
                val result = apiClient.updatePlaylist(
                    config = cfg,
                    playlistId = playlistId,
                    name = trimmedName,
                    comment = comment?.trim().orEmpty(),
                    public = null,
                )
                result.fold(
                    onSuccess = { updated ->
                        val resolvedName = updated.name.ifBlank { trimmedName }
                        val resolvedComment = updated.comment.takeIf { it.isNotBlank() }
                        _uiState.update { state ->
                            val nextContainer = state.selectedContainer?.let { cur ->
                                if (cur.isStaticUserPlaylist && cur.id == playlistId) {
                                    cur.copy(
                                        title = resolvedName,
                                        comment = resolvedComment,
                                    )
                                } else {
                                    cur
                                }
                            }
                            val nextPlaylists = state.playlists.map { pl ->
                                if (pl.id == playlistId) {
                                    pl.copy(name = resolvedName, comment = resolvedComment)
                                } else {
                                    pl
                                }
                            }
                            state.copy(
                                playlists = nextPlaylists,
                                selectedContainer = nextContainer,
                            )
                        }
                        syncAndRefreshPlaylists()
                        showNotice("Updated \"$resolvedName\"")
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to update playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    fun deletePlaylist(playlistId: String, playlistName: String): Boolean {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to delete playlists", isError = true)
            return false
        }
        if (!tryAcquirePlaylistMutation()) return false
        _uiState.update { it.copy(deletingPlaylistId = playlistId) }
        viewModelScope.launch {
            try {
                val result = apiClient.deletePlaylist(cfg, playlistId)
                result.fold(
                    onSuccess = {
                        val pinTarget = FfiPinTarget.Playlist(playlistId)
                        val activePinJob = pinOperationJobs.remove(pinTarget)
                        activePinJob?.cancel()
                        if (activePinJob != null) {
                            withTimeoutOrNull(1_500L) {
                                runCatching { activePinJob.join() }
                            }
                        }
                        val core = SoulbeetCoreProvider.getOrNull()
                        if (core != null) {
                            withContext(Dispatchers.IO) {
                                runCatching { core.deletePlaylistLocal(playlistId) }
                            }
                        }
                        if (_uiState.value.selectedContainer?.id == playlistId) {
                            containerDetailJob?.cancel()
                            containerDetailJob = null
                            containerDetailGeneration.incrementAndGet()
                            clearSavedContainerNavState()
                        }
                        _uiState.update { state ->
                            val nextContainer = if (state.selectedContainer?.id == playlistId) {
                                null
                            } else {
                                state.selectedContainer
                            }
                            state.copy(
                                playlists = state.playlists.filterNot { it.id == playlistId },
                                quickResume = state.quickResume.filterNot { it.id == "pl:$playlistId" },
                                pinnedTargets = state.pinnedTargets.filterNot { it.target == pinTarget },
                                pinningTargets = state.pinningTargets - pinTarget,
                                unpinningTargets = state.unpinningTargets - pinTarget,
                                selectedContainer = nextContainer,
                                playlistMutationInFlight = false,
                                deletingPlaylistId = if (state.deletingPlaylistId == playlistId) null else state.deletingPlaylistId,
                            )
                        }
                        showNotice("Deleted playlist \"$playlistName\"")
                        viewModelScope.launch {
                            syncAndRefreshPlaylists()
                        }
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to delete playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { state ->
                    state.copy(
                        playlistMutationInFlight = false,
                        deletingPlaylistId = if (state.deletingPlaylistId == playlistId) null else state.deletingPlaylistId,
                    )
                }
            }
        }
        return true
    }

    fun addTrackToPlaylist(playlist: FfiPlaylist, track: FfiTrack) {
        val cfg = _uiState.value.config
        if (!isOwnedStaticUserPlaylist(playlist, cfg.username)) {
            showNotice("Only playlists you own can be edited", isError = true)
            return
        }
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to add tracks to playlists", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        viewModelScope.launch {
            try {
                val result = apiClient.addPlaylistTracks(cfg, playlist.id, listOf(track.id))
                result.fold(
                    onSuccess = {
                        _uiState.update { it.copy(addToPlaylistTrack = null) }
                        syncAndRefreshPlaylists(reloadContainerPlaylistId = playlist.id)
                        showNotice("Added \"${track.title}\" to \"${playlist.name}\"")
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to add track to playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    /**
     * Removes a track from a static user playlist via `POST /api/playlists/remove-tracks`.
     * Never deletes the user's audio file from the music library.
     */
    fun removeTrackFromPlaylist(playlistId: String, track: FfiTrack) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to edit playlist tracks", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        val openGen = containerDetailGeneration.get()
        var removedEntries: List<Pair<Int, FfiTrack>> = emptyList()
        _uiState.update { state ->
            val cur = state.selectedContainer
            if (cur != null && cur.isStaticUserPlaylist && cur.id == playlistId) {
                val matches = buildList {
                    cur.tracks.forEachIndexed { idx, t ->
                        if (t.id == track.id) add(idx to t)
                    }
                }
                removedEntries = matches
                if (matches.isEmpty()) {
                    state
                } else {
                    val remaining = cur.tracks.filterNot { it.id == track.id }
                    state.copy(
                        selectedContainer = cur.copy(
                            tracks = remaining,
                            subtitle = if (remaining.size == 1) "1 track" else "${remaining.size} tracks",
                        ),
                    )
                }
            } else {
                removedEntries = emptyList()
                state
            }
        }
        viewModelScope.launch {
            try {
                val result = apiClient.removePlaylistTracks(cfg, playlistId, listOf(track.id))
                result.fold(
                    onSuccess = {
                        syncAndRefreshPlaylists(reloadContainerPlaylistId = playlistId)
                        showNotice("Removed \"${track.title}\" from playlist")
                    },
                    onFailure = { err ->
                        if (removedEntries.isNotEmpty() && containerDetailGeneration.get() == openGen) {
                            _uiState.update { state ->
                                if (containerDetailGeneration.get() != openGen) return@update state
                                val cur = state.selectedContainer ?: return@update state
                                if (!cur.isStaticUserPlaylist || cur.id != playlistId) return@update state
                                val restored = cur.tracks.toMutableList()
                                for ((idx, removedTrack) in removedEntries) {
                                    restored.add(idx.coerceIn(0, restored.size), removedTrack)
                                }
                                cur.copy(
                                    tracks = restored,
                                    subtitle = if (restored.size == 1) "1 track" else "${restored.size} tracks",
                                ).let { updated ->
                                    state.copy(selectedContainer = updated)
                                }
                            }
                        }
                        showNotice(err.localizedMessage ?: "Failed to remove track from playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    private suspend fun syncAndRefreshPlaylists(reloadContainerPlaylistId: String? = null) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core != null && !core.isOfflineOnly()) {
            withContext(Dispatchers.IO) {
                runCatching { core.syncNow(forceFull = false) }
            }
        }
        refreshLibrarySnapshot()
        if (reloadContainerPlaylistId != null &&
            _uiState.value.selectedContainer?.id == reloadContainerPlaylistId &&
            core != null
        ) {
            val expectedGen = containerDetailGeneration.get()
            val refreshedTracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByPlaylist(reloadContainerPlaylistId) }.getOrNull()
            }
            if (refreshedTracks != null && containerDetailGeneration.get() == expectedGen) {
                _uiState.update { state ->
                    if (containerDetailGeneration.get() != expectedGen) return@update state
                    val cur = state.selectedContainer ?: return@update state
                    if (cur.id != reloadContainerPlaylistId) return@update state
                    state.copy(
                        selectedContainer = cur.copy(
                            tracks = refreshedTracks,
                            subtitle = if (refreshedTracks.size == 1) "1 track" else "${refreshedTracks.size} tracks",
                        ),
                    )
                }
            }
        }
    }

    // =========================================================================
    // Synced Lyrics & Multi-Device Connect
    // =========================================================================

    fun fetchCurrentTrackLyrics() {
        val pb = _uiState.value.playback
        val songId = pb.currentTrackId ?: return
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            _uiState.update {
                it.copy(
                    isFetchingLyrics = false,
                    lyricsError = "Go online to fetch synced lyrics",
                )
            }
            return
        }
        val fetchId = ++lyricsFetchSeq
        lyricsJob?.cancel()
        lyricsJob = viewModelScope.launch {
            _uiState.update { it.copy(isFetchingLyrics = true, lyricsError = null) }
            try {
                apiClient.fetchLyrics(cfg, songId, pb.artist, pb.title).fold(
                    onSuccess = { data ->
                        if (_uiState.value.playback.currentTrackId != songId) return@fold
                        _uiState.update {
                            it.copy(
                                lyricsData = data,
                                lyricsFetched = true,
                                lyricsError = if (data == null || data.lines.isEmpty()) {
                                    "No lyrics found for this track"
                                } else {
                                    null
                                },
                            )
                        }
                    },
                    onFailure = { err ->
                        if (_uiState.value.playback.currentTrackId != songId) return@fold
                        _uiState.update {
                            it.copy(
                                lyricsFetched = true,
                                lyricsError = err.localizedMessage ?: "Failed to load lyrics",
                            )
                        }
                    },
                )
            } finally {
                if (lyricsFetchSeq == fetchId) {
                    _uiState.update { it.copy(isFetchingLyrics = false) }
                }
            }
        }
    }

    fun claimActiveConnectDevice() {
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            runCatching { core.connectClaimActive() }
            runCatching { core.connectState() }.getOrNull()?.let { st ->
                _uiState.update { it.copy(connectState = st) }
            }
        }
    }

    fun transferPlaybackToDevice(targetDeviceId: String) {
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val pb = _uiState.value.playback
            val snap = buildPlaybackSnapshot(pb, _uiState.value.livePositionMs)
            runCatching {
                core.connectTransferPlaybackTo(targetDeviceId, snap)
            }.onSuccess {
                withContext(Dispatchers.Main) {
                    if (pb.isPlaying) mediaBridge.togglePlayPause()
                    _uiState.update { it.copy(showConnectSheet = false) }
                    showNotice("Transferred playback")
                }
            }.onFailure { err ->
                withContext(Dispatchers.Main) {
                    showNotice(err.localizedMessage ?: "Transfer failed", isError = true)
                }
            }
        }
    }

    private fun pushConnectPlaybackSnapshot(pb: MediaPlaybackUiState) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        if (core.isOfflineOnly() || _uiState.value.connectState?.connected != true) return
        val snap = buildPlaybackSnapshot(pb, _uiState.value.livePositionMs)
        viewModelScope.launch(Dispatchers.IO) {
            runCatching { core.connectUpdateState(snap) }
        }
    }

    private fun buildPlaybackSnapshot(pb: MediaPlaybackUiState, positionMs: Long): FfiPlaybackSnapshot =
        FfiPlaybackSnapshot(
            songId = pb.currentTrackId,
            title = pb.title.takeIf { it.isNotBlank() },
            artist = pb.artist.takeIf { it.isNotBlank() },
            album = pb.album.takeIf { it.isNotBlank() },
            coverArtId = pb.coverArtId,
            isPlaying = pb.isPlaying,
            positionMs = positionMs.coerceAtLeast(0L).toULong(),
            durationMs = pb.durationMs.coerceAtLeast(0L).toULong(),
            queueSongIds = pb.queueTrackIds,
            queueIndex = pb.currentIndex.coerceAtLeast(0).toUInt(),
            volume = 1.0f,
            isPendingDiscovery = pb.isPendingDiscovery,
            updatedAtUnix = System.currentTimeMillis() / 1_000L,
        )

    private suspend fun applyIncomingConnectQueue(
        songIds: List<String>,
        startIndex: Int,
        startPositionMs: Long,
        autoPlay: Boolean,
        sourceLabel: String,
        activeSongId: String? = null,
        activeIsPendingDiscovery: Boolean = false,
    ) {
        if (songIds.isEmpty()) return
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        val tracks = withContext(Dispatchers.IO) {
            val byId = runCatching { core.getTracksByIds(songIds) }
                .getOrDefault(emptyList())
                .associateBy { it.id }
            songIds.mapNotNull { byId[it] }
        }.let { hydrated ->
            if (!activeIsPendingDiscovery || hydrated.isEmpty()) {
                hydrated
            } else {
                val safeIdx = startIndex.coerceIn(0, hydrated.lastIndex)
                hydrated.mapIndexed { idx, track ->
                    if (idx == safeIdx &&
                        (activeSongId.isNullOrBlank() || activeSongId == track.id) &&
                        !track.isDiscovery
                    ) {
                        track.copy(isDiscovery = true)
                    } else {
                        track
                    }
                }
            }
        }
        if (tracks.isEmpty()) return
        serverSessionSyncGen.incrementAndGet()
        withContext(Dispatchers.Main) {
            mediaBridge.playQueueAtPosition(
                tracks = tracks,
                startIndex = startIndex.coerceIn(0, tracks.lastIndex),
                startPositionMs = startPositionMs.coerceAtLeast(0L),
                autoPlay = autoPlay,
                offlineIds = _uiState.value.offlineTrackIds,
                sourceLabel = sourceLabel,
            )
            showNotice("Playback handed off to this phone")
        }
    }

    // =========================================================================
    // Internal Data Loaders & CoreEventListener
    // =========================================================================

    private fun attachCoreListener(core: CoreClient) {
        eventListenerAttachedCore = WeakReference(core)
        val vmRef = WeakReference(this)
        core.setEventListener(
            object : CoreEventListener {
                override fun onConnectStateChanged(state: FfiConnectState) {
                    vmRef.get()?._uiState?.update { it.copy(connectState = state) }
                }

                override fun onConnectEvent(event: FfiConnectEvent) {
                    val vm = vmRef.get() ?: return
                    if (event is FfiConnectEvent.Command) {
                        val cmd = event.command
                        vm.viewModelScope.launch {
                            when (cmd) {
                                is FfiConnectCommand.Play -> {
                                    if (!vm._uiState.value.playback.isPlaying) vm.togglePlayPause()
                                }
                                is FfiConnectCommand.Pause -> {
                                    if (vm._uiState.value.playback.isPlaying) vm.togglePlayPause()
                                }
                                is FfiConnectCommand.TogglePlay -> vm.togglePlayPause()
                                is FfiConnectCommand.Next -> vm.skipNext()
                                is FfiConnectCommand.Previous -> vm.skipPrevious()
                                is FfiConnectCommand.Seek -> vm.seekTo(cmd.positionMs.toLong())
                                is FfiConnectCommand.LoadQueue -> {
                                    vm.applyIncomingConnectQueue(
                                        songIds = cmd.songIds,
                                        startIndex = cmd.startIndex.toInt(),
                                        startPositionMs = cmd.startPositionMs.toLong(),
                                        autoPlay = cmd.autoplay,
                                        sourceLabel = "Connect",
                                    )
                                }
                                is FfiConnectCommand.TransferPlayback -> {
                                    val snap = cmd.snapshot
                                    val ids = snap.queueSongIds.ifEmpty {
                                        listOfNotNull(snap.songId)
                                    }
                                    vm.applyIncomingConnectQueue(
                                        songIds = ids,
                                        startIndex = snap.queueIndex.toInt(),
                                        startPositionMs = snap.positionMs.toLong(),
                                        autoPlay = snap.isPlaying,
                                        sourceLabel = "Transferred",
                                        activeSongId = snap.songId,
                                        activeIsPendingDiscovery = snap.isPendingDiscovery,
                                    )
                                }
                                else -> Unit
                            }
                        }
                    }
                }

                override fun onSyncCompleted(report: FfiSyncReport) {
                    vmRef.get()?.let { vm ->
                        vm.viewModelScope.launch { vm.refreshLibrarySnapshot() }
                    }
                }

                override fun onOutboxDrained(report: FfiDrainReport) {
                    vmRef.get()?.let { vm ->
                        vm.viewModelScope.launch { vm.refreshOutboxAndCacheStats() }
                    }
                }

                override fun onCacheChanged(stats: FfiCacheStats) {
                    vmRef.get()?._uiState?.update { it.copy(cacheStats = stats) }
                }
            },
        )
        core.setTransferListener(
            object : TransferEventListener {
                override fun onTransfersChanged(snapshot: FfiTransferSnapshot) {
                    vmRef.get()?.applyTransferSnapshot(snapshot)
                }

                override fun onTransferImported(item: String, title: String, batchId: String?) {
                    vmRef.get()?.onTransferImportedDebounced(title)
                }
            },
        )
    }

    private fun onTransferImportedDebounced(title: String) {
        viewModelScope.launch {
            pendingImportedTitles.add(title)
            transferSyncJob?.cancel()
            transferSyncJob = viewModelScope.launch {
                delay(1500L)
                val activeCore = SoulbeetCoreProvider.getOrNull()
                if (activeCore != null && !activeCore.isOfflineOnly()) {
                    withContext(Dispatchers.IO) {
                        runCatching { activeCore.syncNow(forceFull = false) }
                    }
                    refreshLibrarySnapshot()
                }
                val imported = pendingImportedTitles.toList()
                pendingImportedTitles.clear()
                if (imported.isNotEmpty()) {
                    val notice = when {
                        imported.size > 1 -> "Added ${imported.size} tracks to your library"
                        imported[0].isNotBlank() -> "Added \"${imported[0].trim()}\" to your library"
                        else -> "Added to your library"
                    }
                    showNotice(notice)
                }
            }
        }
    }

    private fun warmCoverArtInBackground(core: CoreClient, maxItems: UInt = 40u) {
        if (core.isOfflineOnly() || _uiState.value.config.offlineOnly) return
        if (coverArtWarmJob?.isActive == true) return
        coverArtWarmJob = viewModelScope.launch(Dispatchers.IO) {
            try {
                core.warmCoverArtCache(maxItems = maxItems, size = 512u)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Best-effort background cover art warming after foreground sync.
            }
        }
    }

    private fun connectWsIfOnline(
        core: CoreClient,
        cfg: PersistedAppConfig = _uiState.value.config,
        force: Boolean = false,
    ) {
        if (core.isOfflineOnly() || cfg.offlineOnly || !cfg.isConfigured) return
        if (!force && connectWsJob?.isActive == true) return
        if (!force && _uiState.value.connectState?.connected == true) return
        connectWsJob?.cancel()
        connectWsJob = viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching { core.connectWs(heartbeatIntervalSecs = 30uL) }
            }
            val transfersResult = withContext(Dispatchers.IO) {
                runCatching { core.connectTransfersWs() }
            }
            result.onFailure { err ->
                android.util.Log.w("SoulbeetConnect", "Failed to connect Soulbeet Connect WebSocket", err)
                if (force) {
                    showNotice("Could not reconnect to Soulbeet Connect", isError = true)
                }
            }
            transfersResult.onFailure { err ->
                android.util.Log.w("SoulbeetTransfers", "Failed to connect Transfers WebSocket", err)
            }
            val liveState = withContext(Dispatchers.IO) {
                runCatching { core.connectState() }.getOrNull()
            }
            val liveTransfers = withContext(Dispatchers.IO) {
                runCatching { core.transferSnapshot() }.getOrNull()
            }
            _uiState.update { st ->
                st.copy(
                    connectState = liveState ?: st.connectState,
                    transferSnapshot = liveTransfers ?: st.transferSnapshot,
                )
            }
            if (liveTransfers != null) {
                reconcilePendingAcquires()
            }
        }
    }

    private suspend fun refreshLibrarySnapshot(refreshTracks: Boolean = true) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        val hidden = hiddenTriageIds.value

        withContext(Dispatchers.IO) {
            val playlists = runCatching { core.listPlaylists() }.getOrDefault(emptyList())
            val artists = runCatching { core.listArtists() }.getOrDefault(emptyList())
            val albums = runCatching { core.listAlbums(null) }.getOrDefault(emptyList())
            val starred = runCatching { core.listStarredTracks() }.getOrDefault(emptyList())
            val discovery = runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                .getOrDefault(emptyList())
            val offlineEntries = runCatching { core.listOfflineTracks() }.getOrDefault(emptyList())
            val offlineIds = offlineEntries.mapTo(HashSet()) { it.trackId }
            val offlineTrackObjs = if (offlineIds.isNotEmpty()) {
                runCatching { core.getTracksByIds(offlineEntries.map { it.trackId }) }
                    .getOrDefault(emptyList())
            } else {
                emptyList()
            }
            val pins = runCatching { core.listPinnedTargets() }.getOrDefault(emptyList())
            val cacheStats = runCatching { core.cacheStats() }.getOrNull()
            val outboxSummary = runCatching { core.outboxSummary() }.getOrNull()

            val triageSongIds = discovery.mapNotNull { it.songId }
            val triageTrackMap = if (triageSongIds.isNotEmpty()) {
                runCatching { core.getTracksByIds(triageSongIds) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
            } else {
                emptyMap()
            }
            val deck = discovery
                .filterNot { d ->
                    (d.id.isNotBlank() && hidden.contains(d.id)) ||
                        (!d.songId.isNullOrBlank() && hidden.contains(d.songId))
                }
                .map { d ->
                    val tr = d.songId?.let { triageTrackMap[it] }?.let { local ->
                        if (!local.isDiscovery && d.status.equals("pending", ignoreCase = true)) {
                            local.copy(isDiscovery = true)
                        } else {
                            local
                        }
                    }
                    TriageCardItem(
                        discovery = d,
                        track = tr,
                        isOfflineCached = d.songId?.let { offlineIds.contains(it) } ?: false,
                    )
                }

            val userPlaylists = playlists.filter { it.kind == "user" }
            val quickItems = buildList {
                for (pl in userPlaylists.take(4)) {
                    val pinned = pins.any { it.target == FfiPinTarget.Playlist(pl.id) }
                    add(
                        QuickResumeItem(
                            id = "pl:${pl.id}",
                            title = pl.name,
                            subtitle = "${pl.songCount} tracks",
                            coverArtId = pl.coverArtId,
                            isOfflineReady = pinned,
                            containerMediaId = "${AutoBrowseTree.PREFIX_PLAYLIST}${pl.id}",
                            isPlaylist = true,
                            playlistSlug = pl.slug,
                            playlistKind = pl.kind,
                        ),
                    )
                }
                for (al in albums.take(6 - size)) {
                    val pinned = pins.any { it.target == FfiPinTarget.Album(al.id) }
                    add(
                        QuickResumeItem(
                            id = "al:${al.id}",
                            title = al.name,
                            subtitle = al.artistName,
                            coverArtId = al.coverArtId,
                            isOfflineReady = pinned,
                            containerMediaId = "${AutoBrowseTree.PREFIX_ALBUM}${al.id}",
                        ),
                    )
                }
            }.take(6)

            val recent = (starred.take(8) + offlineTrackObjs.take(8))
                .distinctBy { it.id }
                .take(12)

            val trackSnap = _uiState.value
            val shouldRefreshTracks = refreshTracks &&
                !trackSnap.libraryTracksLoading &&
                (trackSnap.libraryCategory == LibraryCategory.TRACKS || trackSnap.libraryTracks.isNotEmpty())
            val tracksGenBefore = libraryTracksGen.get()
            val refreshedTracks: Triple<List<FfiTrack>, Long, Int>? = if (shouldRefreshTracks) {
                val targetWindow = maxOf(trackSnap.libraryTracksNextOffset, trackSnap.libraryTracks.size)
                    .coerceIn(100, 2000)
                runCatching {
                    val query = trackSnap.libraryTrackQuery.trim().takeIf { it.isNotEmpty() }
                    val collected = ArrayList<FfiTrack>()
                    val seen = HashSet<String>()
                    var offset = 0
                    var total = 0L
                    while (offset < targetWindow) {
                        val remaining = targetWindow - offset
                        val pageLimit = remaining.coerceAtMost(500).toUInt()
                        val page = core.listTracks(
                            query = query,
                            sort = trackSnap.libraryTrackSort,
                            ascending = trackSnap.libraryTrackSortAsc,
                            offlineOnly = trackSnap.config.offlineOnly,
                            starredOnly = false,
                            limit = pageLimit,
                            offset = offset.toUInt(),
                        )
                        total = page.totalCount.toLong()
                        if (page.tracks.isEmpty()) break
                        for (track in page.tracks) {
                            if (seen.add(track.id)) {
                                collected.add(track)
                            }
                        }
                        offset += page.tracks.size
                        if (offset.toLong() >= total || page.tracks.size < pageLimit.toInt()) {
                            break
                        }
                    }
                    Triple(collected.toList(), total, offset)
                }.getOrNull()
            } else {
                null
            }

            _uiState.update { state ->
                val mergedPins = buildList {
                    for (pin in pins) {
                        if (pin.target !in state.unpinningTargets) {
                            add(pin)
                        }
                    }
                    val existing = mapTo(HashSet()) { it.target }
                    val nowSecs = System.currentTimeMillis() / 1000L
                    for (activeTarget in state.pinningTargets.keys) {
                        if (activeTarget !in existing && activeTarget !in state.unpinningTargets) {
                            add(FfiPinState(target = activeTarget, pinnedAt = nowSecs))
                        }
                    }
                }
                val nextContainer = state.selectedContainer?.let { cur ->
                    val target = cur.pinTarget
                    if (target != null &&
                        !state.pinningTargets.containsKey(target) &&
                        target !in state.unpinningTargets
                    ) {
                        cur.copy(isPinned = mergedPins.any { it.target == target })
                    } else {
                        cur
                    }
                }
                val applyTracks = refreshedTracks != null &&
                    !state.libraryTracksLoading &&
                    libraryTracksGen.get() == tracksGenBefore
                val updatedTracks = if (applyTracks) refreshedTracks!!.first else state.libraryTracks
                val updatedTotal = if (applyTracks) refreshedTracks!!.second else state.libraryTracksTotal
                val updatedNextOffset = if (applyTracks) refreshedTracks!!.third else state.libraryTracksNextOffset
                val updatedHasMore = if (applyTracks) {
                    updatedTracks.isNotEmpty() && updatedNextOffset.toLong() < updatedTotal
                } else {
                    state.libraryTracksHasMore
                }
                state.copy(
                    quickResume = quickItems,
                    playlists = playlists,
                    artists = artists,
                    albums = albums,
                    libraryTracks = updatedTracks,
                    libraryTracksTotal = updatedTotal,
                    libraryTracksNextOffset = updatedNextOffset,
                    libraryTracksHasMore = updatedHasMore,
                    libraryTracksError = if (applyTracks) null else state.libraryTracksError,
                    starredTracks = starred,
                    discoveryTracks = discovery,
                    triageDeck = deck,
                    offlineTrackIds = offlineIds,
                    offlineTracks = offlineTrackObjs,
                    pinnedTargets = mergedPins,
                    selectedContainer = nextContainer,
                    cacheStats = cacheStats,
                    outboxSummary = outboxSummary,
                    recentTracks = recent,
                )
            }
            val currentSnapshot = _uiState.value
            val visibleRemoteTracks = buildList<FfiOnlineTrackMatch> {
                currentSnapshot.searchResults?.onlineTracks?.let(::addAll)
                currentSnapshot.remoteAlbumDetail?.tracks?.let(::addAll)
                currentSnapshot.remoteArtistDetail?.detail?.topTracks?.let(::addAll)
            }
            if (visibleRemoteTracks.isNotEmpty()) {
                resolveOwnedRemoteTracksFor(visibleRemoteTracks)
            }
        }
    }

    private suspend fun refreshOutboxAndCacheStats() {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        withContext(Dispatchers.IO) {
            val cacheStats = runCatching { core.cacheStats() }.getOrNull()
            val outbox = runCatching { core.outboxSummary() }.getOrNull()
            _uiState.update { it.copy(cacheStats = cacheStats, outboxSummary = outbox) }
        }
    }

    private suspend fun fetchContextualMixesWithLocation(
        cfg: PersistedAppConfig,
    ): List<ContextualMixUi>? {
        val hour = LocalTime.now().hour
        val coords = if (cfg.liveWeatherLocationEnabled) {
            if (!CoarseLocationProvider.hasCoarseLocationPermission(appContext)) {
                // Reconcile persisted flag if permission was revoked in Android Settings.
                prefsStore.setLiveWeatherLocationEnabled(false)
                _uiState.update { state ->
                    state.copy(
                        config = state.config.copy(liveWeatherLocationEnabled = false),
                        liveWeatherLocationEnabled = false,
                    )
                }
                null
            } else {
                withContext(Dispatchers.IO) {
                    CoarseLocationProvider.getCoarseCoordinates(appContext)
                }
            }
        } else {
            null
        }
        return apiClient.fetchContextualMixes(
            config = cfg,
            localHour = hour,
            lat = coords?.first,
            lon = coords?.second,
        )
            .getOrNull()
            ?.filterNot { it.kind == "seasonal" && it.trackCount == 0 }
    }

    private suspend fun refreshMornyeSources(
        cfg: PersistedAppConfig = _uiState.value.config,
    ) {
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val gen = mornyeSourcesGen.incrementAndGet()
        val fetched = apiClient.fetchMornyeSources(cfg).getOrNull() ?: return
        if (mornyeSourcesGen.get() != gen) return
        _uiState.update { state ->
            val enabledIds = fetched.searchProviders.filter { it.enabled }.map { it.id }.toSet()
            val nextSelected = state.selectedMornyeProviders
                .intersect(enabledIds)
                .ifEmpty { enabledIds }
            state.copy(
                mornyeSources = fetched,
                selectedMornyeProviders = nextSelected,
            )
        }
    }

    private suspend fun refreshRemoteDiscoveryData(
        cfg: PersistedAppConfig = _uiState.value.config,
    ) {
        if (!cfg.isConfigured || cfg.offlineOnly) return
        discoveryRefreshMutex.withLock {
            val gen = contextualMixesGen.incrementAndGet()
            coroutineScope {
                val mixesDeferred = async { fetchContextualMixesWithLocation(cfg) }
                val profileDeferred = async { apiClient.fetchCultureProfile(cfg).getOrNull() }
                val mornyeDeferred = async { refreshMornyeSources(cfg) }
                val mixes = mixesDeferred.await()
                val profile = profileDeferred.await()
                mornyeDeferred.await()
                lastDiscoveryRefreshElapsedMs = SystemClock.elapsedRealtime()
                val acceptedMixes = if (mixes != null && contextualMixesGen.get() == gen) mixes else null
                if (acceptedMixes != null || profile != null) {
                    saveCachedDiscoverySnapshot(mixes = acceptedMixes, profile = profile)
                }
                _uiState.update { state ->
                    val nextMixes = acceptedMixes ?: state.contextualMixes
                    val nextProfile = profile ?: state.cultureProfile
                    if (nextMixes == state.contextualMixes && nextProfile == state.cultureProfile) {
                        state
                    } else {
                        state.copy(
                            contextualMixes = nextMixes,
                            cultureProfile = nextProfile,
                        )
                    }
                }
            }
        }
    }

    private fun loadCachedDiscoverySnapshot(): Pair<List<ContextualMixUi>, UserCultureProfileUi?> {
        val mixesRaw = discoveryCachePrefs.getString(KEY_CACHED_MIXES_JSON, null)
        val profileRaw = discoveryCachePrefs.getString(KEY_CACHED_PROFILE_JSON, null)
        val mixes = if (!mixesRaw.isNullOrBlank()) {
            runCatching { SoulbeetApiClient.parseContextualMixesCache(mixesRaw, apiClient) }
                .getOrDefault(emptyList())
        } else {
            emptyList()
        }
        val profile = if (!profileRaw.isNullOrBlank()) {
            runCatching { apiClient.parseCultureProfile(org.json.JSONObject(profileRaw)) }
                .getOrNull()
        } else {
            null
        }
        return mixes to profile
    }

    private fun saveCachedDiscoverySnapshot(
        mixes: List<ContextualMixUi>? = null,
        profile: UserCultureProfileUi? = null,
    ) {
        if (mixes == null && profile == null) return
        runCatching {
            val editor = discoveryCachePrefs.edit()
            if (mixes != null) {
                editor.putString(KEY_CACHED_MIXES_JSON, SoulbeetApiClient.serializeContextualMixesCache(mixes))
            }
            if (profile != null) {
                editor.putString(KEY_CACHED_PROFILE_JSON, SoulbeetApiClient.serializeCultureProfileCache(profile))
            }
            editor.apply()
        }
    }

    private fun loadActiveTrackDetails(
        trackId: String?,
        queueIds: List<String>,
        clearLyrics: Boolean,
    ) {
        if (clearLyrics) {
            lyricsFetchSeq++
            lyricsJob?.cancel()
            _uiState.update {
                it.copy(
                    lyricsData = null,
                    lyricsError = null,
                    isFetchingLyrics = false,
                    lyricsFetched = false,
                )
            }
        }
        if (trackId.isNullOrBlank()) {
            _uiState.update {
                it.copy(currentTrackDetails = null, currentDiscoveryInfo = null, queueTracks = emptyList())
            }
            return
        }
        if (clearLyrics && _uiState.value.showLyricsPanel) {
            fetchCurrentTrackLyrics()
        }
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val fallbackById = PlaybackSessionStore.getFallbackTracks(
                appContext,
                (queueIds + trackId).distinct(),
            )
            val details = runCatching { core.getTrack(trackId) }.getOrNull() ?: fallbackById[trackId]
            val discovery = runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                .getOrDefault(emptyList())
                .firstOrNull { it.songId == trackId }
            val queue = if (queueIds.isNotEmpty()) {
                val byId = runCatching { core.getTracksByIds(queueIds) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
                queueIds.mapNotNull { id -> byId[id] ?: fallbackById[id] }
            } else {
                emptyList()
            }
            _uiState.update {
                it.copy(
                    currentTrackDetails = details,
                    currentDiscoveryInfo = discovery,
                    queueTracks = queue,
                )
            }
        }
    }

    private fun fetchAndRestoreServerSessionIfNewer(
        cfg: PersistedAppConfig = _uiState.value.config,
        forceCheck: Boolean = false,
    ) {
        if (!cfg.isConfigured || cfg.offlineOnly) return
        if (_uiState.value.playback.isPlaying || jamHostPlayingActive || _uiState.value.jamRoom != null) {
            return
        }
        val nowMs = System.currentTimeMillis()
        if (!forceCheck && nowMs - lastServerSessionFetchAtMs < SERVER_SESSION_FETCH_COOLDOWN_MS) {
            return
        }
        lastServerSessionFetchAtMs = nowMs
        val gen = serverSessionSyncGen.incrementAndGet()
        serverSessionFetchJob?.cancel()
        serverSessionFetchJob = viewModelScope.launch {
            val serverSession = apiClient.getPlaybackSession(cfg).getOrNull() ?: return@launch
            if (serverSession.queue.isEmpty()) return@launch
            if (serverSessionSyncGen.get() != gen) return@launch
            if (_uiState.value.playback.isPlaying || jamHostPlayingActive || _uiState.value.jamRoom != null) {
                return@launch
            }

            val core = SoulbeetCoreProvider.getOrNull()
            val localUpdatedAtMs = withContext(Dispatchers.IO) {
                PlaybackSessionStore.getLocalUpdatedAtMs(appContext, core)
            }
            val localQueueEmpty = _uiState.value.playback.queueTrackIds.isEmpty() && mediaBridge.mediaItemCount == 0
            if (!localQueueEmpty && serverSession.updatedAt <= localUpdatedAtMs) {
                return@launch
            }

            withContext(Dispatchers.IO) {
                PlaybackSessionStore.saveSession(
                    core = core,
                    queueTrackIds = serverSession.queue.map { it.id },
                    currentIndex = serverSession.currentIndex,
                    positionMs = serverSession.positionMs,
                    isPlaying = false,
                    sourceLabel = serverSession.sourceLabel,
                    nowUnixSec = serverSession.updatedAt / 1_000L,
                    nowUnixMs = serverSession.updatedAt,
                    context = appContext,
                    fallbackTracks = serverSession.queue.map { it.toPersistedTrackMetadata() },
                )
            }

            if (serverSessionSyncGen.get() != gen || _uiState.value.playback.isPlaying) return@launch
            mediaBridge.ensureConnected()
            withTimeoutOrNull(5_000L) {
                mediaBridge.isConnected.first { it }
            }
            if (serverSessionSyncGen.get() != gen || _uiState.value.playback.isPlaying) return@launch
            mediaBridge.applyRestoredSession(force = true)
        }
    }

    private fun scheduleServerSessionPush(payload: PersistedSessionSyncPayload) {
        pendingServerSyncPayload.set(payload)
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        serverSessionPushJob?.cancel()
        serverSessionPushJob = viewModelScope.launch {
            delay(SERVER_SESSION_PUSH_DEBOUNCE_MS)
            flushServerSessionPush(useAppScope = false)
        }
    }

    private fun flushServerSessionPush(useAppScope: Boolean = false) {
        val payload = pendingServerSyncPayload.getAndSet(null) ?: return
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return

        val scope = if (useAppScope) appScope else viewModelScope
        scope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull()
            val ids = payload.queue.map { it.id }
            val byId = if (core != null && ids.isNotEmpty()) {
                runCatching { core.getTracksByIds(ids) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
            } else {
                emptyMap()
            }
            val queueDto = payload.queue.map { meta ->
                byId[meta.id]?.let { PlaybackQueueTrackDto.fromFfiTrack(it) }
                    ?: PlaybackQueueTrackDto.fromPersistedMetadata(meta)
            }
            runCatching {
                apiClient.putPlaybackSession(
                    config = cfg,
                    queue = queueDto,
                    currentIndex = payload.currentIndex,
                    positionMs = payload.positionMs,
                    isPlaying = payload.isPlaying,
                    sourceLabel = payload.sourceLabel,
                    deviceName = "Android",
                    updatedAt = payload.updatedAtMs,
                )
            }
        }
    }

    private fun recordTrackPlayHistory(pb: MediaPlaybackUiState) {
        val songId = pb.currentTrackId?.takeIf { it.isNotBlank() } ?: return
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val playedAtMs = System.currentTimeMillis()
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull()
            val track = runCatching { core?.getTrack(songId) }.getOrNull()
                ?: PlaybackSessionStore.getFallbackTracks(appContext, listOf(songId))[songId]
            val title = track?.title?.takeIf { it.isNotBlank() } ?: pb.title.ifBlank { songId }
            val artist = track?.artistName?.takeIf { it.isNotBlank() } ?: pb.artist
            val album = track?.albumName?.takeIf { it.isNotBlank() } ?: pb.album
            val albumId = track?.albumId
            val coverArt = track?.coverArtId?.takeIf { it.isNotBlank() }
                ?: pb.coverArtId?.takeIf { it.isNotBlank() }
                ?: songId
            val durationSecs = (track?.durationSecs ?: (pb.durationMs / 1_000L)).coerceAtLeast(0L)
            runCatching {
                apiClient.postPlaybackHistory(
                    config = cfg,
                    songId = songId,
                    title = title,
                    artist = artist,
                    album = album,
                    albumId = albumId,
                    coverArt = coverArt,
                    durationSecs = durationSecs,
                    playedAt = playedAtMs,
                )
            }
        }
    }

    private fun submitPlaybackFeedback(
        songId: String?,
        artist: String,
        track: String,
        genre: String?,
        signal: PlaybackFeedbackSignal,
    ) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        if (artist.isBlank() || track.isBlank()) return
        val sourceLabel = _uiState.value.playback.sourceLabel
        viewModelScope.launch {
            val remainingIds = withContext(Dispatchers.Main.immediate) {
                mediaBridge.getRemainingQueueTrackIds()
            }
            val effectiveGenre = genre?.takeIf { it.isNotBlank() } ?: songId?.let { id ->
                withContext(Dispatchers.IO) {
                    val core = SoulbeetCoreProvider.getOrNull()
                    runCatching { core?.getTrack(id)?.genre }.getOrNull()
                        ?: PlaybackSessionStore.getFallbackTracks(appContext, listOf(id))[id]?.genre
                }
            }
            val resp = apiClient.postPlaybackFeedback(
                config = cfg,
                songId = songId,
                artist = artist,
                track = track,
                genre = effectiveGenre,
                signal = signal,
                remainingQueueIds = remainingIds,
            ).getOrNull() ?: return@launch

            if (resp.removeSongIds.isNotEmpty() || resp.replacementTracks.isNotEmpty()) {
                val removeSet = resp.removeSongIds.toSet()
                val replacements = resp.replacementTracks.map { it.toFfiTrack() }
                mediaBridge.refineUpcomingQueue(
                    removeSongIds = removeSet,
                    replacementTracks = replacements,
                    offlineIds = _uiState.value.offlineTrackIds,
                    sourceLabel = sourceLabel,
                )
            }
        }
    }

    fun checkForAppUpdateIfStale() {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly || cfg.serverUrl.isBlank()) return
        if (System.currentTimeMillis() - lastUpdateCheckMs < UPDATE_CHECK_STALE_MS) return
        checkForAppUpdate(cfg.serverUrl, manual = false)
    }

    fun checkForUpdatesNow() {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || cfg.serverUrl.isBlank()) {
            showNotice("Connect to Soulbeet to check for updates")
            return
        }
        checkForAppUpdate(cfg.serverUrl, manual = true)
    }

    private fun checkForAppUpdate(baseUrl: String, manual: Boolean = false) {
        if (baseUrl.isBlank()) return
        lastUpdateCheckMs = System.currentTimeMillis()
        updateCheckJob?.cancel()
        updateCheckJob = viewModelScope.launch {
            if (manual) {
                _uiState.update { it.copy(updateChecking = true, updateError = null) }
            }
            val update = try {
                apiClient.fetchAndroidUpdate(
                    baseUrl = baseUrl,
                    currentVersionCode = BuildConfig.VERSION_CODE,
                )
            } finally {
                _uiState.update { it.copy(updateChecking = false) }
            }
            if (update != null) {
                _uiState.update { it.copy(availableUpdate = update, updateError = null) }
                if (manual) {
                    showNotice("Update available (${update.version})")
                }
            } else if (manual) {
                showNotice("Soulbeet is up to date (${BuildConfig.VERSION_NAME})")
            }
        }
    }

    fun dismissAvailableUpdate() {
        updateDownloadJob?.cancel()
        updateDownloadJob = null
        _uiState.update {
            it.copy(
                availableUpdate = null,
                updateDownloading = false,
                updateDownloadProgress = null,
                updateDownloadStatus = null,
                updateError = null,
            )
        }
    }

    fun installAvailableUpdate() {
        val update = _uiState.value.availableUpdate ?: return
        if (_uiState.value.updateDownloading) return
        updateDownloadJob?.cancel()
        updateDownloadJob = viewModelScope.launch {
            _uiState.update {
                it.copy(
                    updateDownloading = true,
                    updateDownloadProgress = null,
                    updateDownloadStatus = "Starting download…",
                    updateError = null,
                )
            }
            val apkFile = File(appContext.cacheDir, "updates/soulbeet-update.apk")
            try {
                apiClient.downloadAndVerifyApk(
                    url = update.url,
                    expectedSha256 = update.sha256,
                    destFile = apkFile,
                    onProgress = { downloadedBytes, totalBytes ->
                        val downloadedMb = downloadedBytes / (1024.0 * 1024.0)
                        val progress: Float?
                        val status: String
                        if (totalBytes > 0L) {
                            val clamped = (downloadedBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f)
                            val percent = (clamped * 100f).roundToInt().coerceIn(0, 100)
                            val totalMb = totalBytes / (1024.0 * 1024.0)
                            progress = clamped
                            status = String.format(
                                Locale.US,
                                "Downloading %.1f / %.1f MB (%d%%)",
                                downloadedMb,
                                totalMb,
                                percent,
                            )
                        } else {
                            progress = null
                            status = String.format(Locale.US, "Downloading %.1f MB…", downloadedMb)
                        }
                        _uiState.update {
                            it.copy(
                                updateDownloadProgress = progress,
                                updateDownloadStatus = status,
                            )
                        }
                    },
                )
                val apkUri = FileProvider.getUriForFile(
                    appContext,
                    "${appContext.packageName}.updateprovider",
                    apkFile,
                )
                val intent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(apkUri, "application/vnd.android.package-archive")
                    flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK
                }
                appContext.startActivity(intent)
                _uiState.update {
                    it.copy(
                        updateDownloading = false,
                        updateDownloadProgress = null,
                        updateDownloadStatus = null,
                    )
                }
            } catch (e: CancellationException) {
                _uiState.update {
                    it.copy(
                        updateDownloading = false,
                        updateDownloadProgress = null,
                        updateDownloadStatus = null,
                    )
                }
                throw e
            } catch (e: Exception) {
                _uiState.update {
                    it.copy(
                        updateDownloading = false,
                        updateDownloadProgress = null,
                        updateDownloadStatus = null,
                        updateError = e.localizedMessage ?: "Failed to download update",
                    )
                }
            }
        }
    }

    fun dismissNotice() {
        bannerClearJob?.cancel()
        bannerClearJob = null
        _uiState.update { it.copy(notice = null) }
    }

    private fun showNotice(message: String, isError: Boolean = false) {
        bannerClearJob?.cancel()
        val next = UiNotice(message = message, isError = isError)
        _uiState.update { it.copy(notice = next) }
        val durationMs = if (isError) ERROR_NOTICE_DURATION_MS else INFO_NOTICE_DURATION_MS
        bannerClearJob = viewModelScope.launch {
            delay(durationMs)
            _uiState.update { if (it.notice == next) it.copy(notice = null) else it }
        }
    }

    companion object {
        private const val OIDC_REDIRECT_URI = "soulbeet://auth/callback"
        private const val IMMEDIATE_PIN_DOWNLOAD_CAP = 25
        private const val INFO_NOTICE_DURATION_MS = 3_000L
        private const val ERROR_NOTICE_DURATION_MS = 4_500L
        private const val WORK_IMMEDIATE_AUTO_CACHE = "soulbeet_immediate_auto_cache"
        private const val LOCAL_SEARCH_DEBOUNCE_MS = 60L
        private const val REMOTE_SEARCH_DEBOUNCE_MS = 250L
        private const val UPDATE_CHECK_STALE_MS = 15L * 60L * 1000L
        private const val RESUME_REFRESH_THROTTLE_MS = 60_000L
        private const val SERVER_SESSION_PUSH_DEBOUNCE_MS = 1_500L
        private const val SERVER_SESSION_FETCH_COOLDOWN_MS = 60_000L
        private const val PLAYBACK_PREFS_NAME = "soulbeet_playback_prefs"
        private const val KEY_AUTO_CONTINUE_ENABLED = "auto_continue_enabled"
        private const val NAV_PREFS_NAME = "soulbeet_nav_state_v1"
        private const val DISCOVERY_CACHE_PREFS_NAME = "soulbeet_discovery_cache_v1"
        private const val KEY_CACHED_MIXES_JSON = "cached_mixes_json"
        private const val KEY_CACHED_PROFILE_JSON = "cached_profile_json"
        private const val KEY_NAV_TAB = "selected_tab"
        private const val KEY_NAV_LIBRARY_CATEGORY = "library_category"
        private const val KEY_NAV_CONTAINER_ID = "container_id"
        private const val KEY_NAV_CONTAINER_KIND = "container_kind"
        private const val AUTO_CONTINUE_LIMIT = 12

        private fun parseSavedTab(raw: String?): AppTab =
            AppTab.entries.firstOrNull { it.name == raw } ?: AppTab.HOME

        private fun parseSavedLibraryCategory(raw: String?): LibraryCategory =
            LibraryCategory.entries.firstOrNull { it.name == raw } ?: LibraryCategory.PLAYLISTS

        private fun parseSavedContainerKind(raw: String?): ContainerKind? =
            ContainerKind.entries.firstOrNull { it.name == raw }
        internal const val STALE_ACQUIRE_SYNC_THRESHOLD_MS = 25_000L
        internal const val STALE_ACQUIRE_CLEAR_THRESHOLD_MS = 60_000L
        internal const val STALE_ACQUIRE_SYNC_COOLDOWN_MS = 10_000L
    }
}

/**
 * Stable per-row key for tracking in-flight Acquire & Play progress on catalog search results.
 * Prefers a non-empty MusicBrainz recording MBID, then a non-empty provider track ID (so Deezer
 * tracks without MBIDs remain collision-free), and finally falls back to Unicode `Locale.ROOT`
 * `artist::title::album`.
 */
internal fun acquireTrackKey(
    mbid: String?,
    artist: String,
    title: String,
    album: String? = null,
    trackId: String? = null,
): String {
    val trimmedMbid = mbid?.trim().orEmpty()
    if (trimmedMbid.isNotEmpty()) {
        return "mbid:${trimmedMbid.lowercase(java.util.Locale.ROOT)}"
    }
    val trimmedTrackId = trackId?.trim().orEmpty()
    if (trimmedTrackId.isNotEmpty()) {
        return "id:${trimmedTrackId.lowercase(java.util.Locale.ROOT)}"
    }
    val normArtist = artist.trim().lowercase(java.util.Locale.ROOT)
    val normTitle = title.trim().lowercase(java.util.Locale.ROOT)
    val normAlbum = album?.trim().orEmpty().lowercase(java.util.Locale.ROOT)
    return "$normArtist::$normTitle::$normAlbum"
}

internal fun acquireTrackKey(match: FfiOnlineTrackMatch): String = acquireTrackKey(
    mbid = match.mbid,
    artist = match.artist,
    title = match.title,
    album = match.album,
    trackId = match.id,
)

internal fun mergeLocalSearchResults(
    current: FfiSearchResults?,
    local: FfiSearchResults,
    isOfflineOnly: Boolean,
): FfiSearchResults {
    val preserveRemote = !isOfflineOnly &&
        current != null &&
        current.query.trim().equals(local.query.trim(), ignoreCase = true)
    return if (preserveRemote) {
        local.copy(
            offlineOnly = false,
            onlineTracks = current!!.onlineTracks,
            onlineAlbums = current.onlineAlbums,
            onlineArtists = current.onlineArtists,
            remoteProvider = current.remoteProvider,
            remoteFallbackUsed = current.remoteFallbackUsed,
        )
    } else {
        local.copy(offlineOnly = isOfflineOnly)
    }
}

internal fun mergeRemoteCatalogResults(
    current: FfiSearchResults?,
    query: String,
    remote: FfiRemoteCatalogResults,
): FfiSearchResults {
    val base = current?.takeIf { it.query.trim().equals(query.trim(), ignoreCase = true) }
        ?: FfiSearchResults(
            query = query,
            offlineOnly = false,
            elapsedMs = 0uL,
            localTracks = emptyList(),
            localAlbums = emptyList(),
            localArtists = emptyList(),
            onlineTracks = emptyList(),
            onlineAlbums = emptyList(),
            onlineArtists = emptyList(),
            remoteProvider = null,
            remoteFallbackUsed = false,
        )
    return base.copy(
        offlineOnly = false,
        onlineTracks = remote.tracks,
        onlineAlbums = remote.albums,
        onlineArtists = remote.artists,
        remoteProvider = remote.provider,
        remoteFallbackUsed = remote.fallbackUsed,
    )
}

internal fun formatFanCount(fanCount: ULong?): String? {
    val count = fanCount ?: return null
    if (count == 0uL) return null
    return when {
        count >= 1_000_000uL -> {
            val millions = count.toDouble() / 1_000_000.0
            val formatted = String.format(java.util.Locale.ROOT, "%.1f", millions).removeSuffix(".0")
            "${formatted}M fans"
        }
        count >= 1_000uL -> {
            val thousands = count.toDouble() / 1_000.0
            val formatted = String.format(java.util.Locale.ROOT, "%.1f", thousands).removeSuffix(".0")
            "${formatted}K fans"
        }
        count == 1uL -> "1 fan"
        else -> "$count fans"
    }
}

internal fun formatReleaseYear(releaseDate: String?): String? {
    val trimmed = releaseDate?.trim().orEmpty()
    if (trimmed.length < 4) return null
    val prefix = trimmed.substring(0, 4)
    return if (prefix.all { it.isDigit() }) prefix else null
}

internal fun formatRemoteAlbumMeta(album: FfiOnlineAlbumMatch): String {
    val parts = mutableListOf<String>()
    formatReleaseYear(album.releaseDate)?.let { parts.add(it) }
    val types = album.releaseTypes.map { it.trim() }.filter { it.isNotEmpty() }
    if (types.isNotEmpty()) {
        parts.add(types.joinToString(" / "))
    }
    val trackCount = album.trackCount
    if (trackCount != null && trackCount > 0u) {
        parts.add(if (trackCount == 1u) "1 track" else "$trackCount tracks")
    }
    return parts.joinToString(" · ")
}

internal fun formatDownloadAlbumQueuedMessage(albumTitle: String): String {
    val trimmed = albumTitle.trim()
    return if (trimmed.isNotEmpty()) {
        "Queued \"$trimmed\" for download"
    } else {
        "Queued album for download"
    }
}

internal fun defaultAscendingForTrackSort(sort: FfiTrackSort): Boolean = when (sort) {
    FfiTrackSort.TITLE,
    FfiTrackSort.ARTIST,
    FfiTrackSort.ALBUM,
    -> true
    FfiTrackSort.RECENTLY_ADDED,
    FfiTrackSort.PLAY_COUNT,
    FfiTrackSort.RATING,
    FfiTrackSort.YEAR,
    FfiTrackSort.DURATION,
    -> false
}

internal fun trackSortLabel(sort: FfiTrackSort): String = when (sort) {
    FfiTrackSort.TITLE -> "Title"
    FfiTrackSort.ARTIST -> "Artist"
    FfiTrackSort.ALBUM -> "Album"
    FfiTrackSort.RECENTLY_ADDED -> "Recently Added"
    FfiTrackSort.PLAY_COUNT -> "Most Played"
    FfiTrackSort.RATING -> "Rating"
    FfiTrackSort.YEAR -> "Year"
    FfiTrackSort.DURATION -> "Duration"
}

private val MULTI_SPACE_REGEX = Regex("\\s+")

internal fun normalizeAcquireLookupText(raw: String): String =
    raw.trim()
        .lowercase(java.util.Locale.ROOT)
        .replace(MULTI_SPACE_REGEX, " ")

internal fun normalizeAcquireLookupKey(artist: String, title: String): String =
    "${normalizeAcquireLookupText(artist)}::${normalizeAcquireLookupText(title)}"

internal fun findMatchingLocalTrack(
    artist: String,
    title: String,
    candidates: List<FfiTrack>,
): FfiTrack? {
    val targetTitle = normalizeAcquireLookupText(title)
    val targetArtist = normalizeAcquireLookupText(artist)
    if (targetTitle.isEmpty() || targetArtist.isEmpty()) return null

    var looseMatch: FfiTrack? = null
    for (candidate in candidates) {
        val candTitle = normalizeAcquireLookupText(candidate.title)
        if (candTitle != targetTitle) continue
        val candArtist = normalizeAcquireLookupText(candidate.artistName)
        if (candArtist == targetArtist) {
            return candidate
        }
        if (looseMatch == null && (candArtist.contains(targetArtist) || targetArtist.contains(candArtist))) {
            looseMatch = candidate
        }
    }
    return looseMatch
}

internal fun findMatchingLocalTrack(
    match: FfiOnlineTrackMatch,
    candidates: List<FfiTrack>,
): FfiTrack? = findMatchingLocalTrack(
    artist = match.artist,
    title = match.title,
    candidates = candidates,
)

private val TERMINAL_TRANSFER_STATES = setOf(
    FfiTransferState.IN_LIBRARY,
    FfiTransferState.FAILED,
    FfiTransferState.CANCELLED,
)

internal fun transferItemMatchesQueued(
    item: FfiTransferItem,
    queued: RemoteAcquireUiState.Queued,
): Boolean {
    val reqId = queued.requestId.trim()
    if (reqId.isNotEmpty() && (item.id == reqId || item.item == reqId || item.batchId == reqId)) {
        return true
    }
    val itemKey = normalizeAcquireLookupKey(item.artist, item.title)
    val queuedKey = normalizeAcquireLookupKey(queued.artist, queued.title)
    return itemKey != "::" && itemKey == queuedKey
}

internal fun hasMatchingActiveTransfer(
    queued: RemoteAcquireUiState.Queued,
    snapshot: FfiTransferSnapshot?,
): Boolean {
    if (snapshot == null) return false
    val reqId = queued.requestId.trim()
    val allItems = snapshot.items + snapshot.groups.flatMap { it.items }
    if (allItems.any { it.state !in TERMINAL_TRANSFER_STATES && transferItemMatchesQueued(it, queued) }) {
        return true
    }
    return reqId.isNotEmpty() && snapshot.groups.any { group ->
        (group.groupId == reqId || group.batchId == reqId) &&
            group.items.any { it.state !in TERMINAL_TRANSFER_STATES }
    }
}

internal fun hasMatchingInLibraryTransfer(
    queued: RemoteAcquireUiState.Queued,
    snapshot: FfiTransferSnapshot?,
): Boolean {
    if (snapshot == null) return false
    val allItems = snapshot.items + snapshot.groups.flatMap { it.items }
    return allItems.any { it.state == FfiTransferState.IN_LIBRARY && transferItemMatchesQueued(it, queued) }
}

internal fun hasMatchingTerminalTransfer(
    queued: RemoteAcquireUiState.Queued,
    snapshot: FfiTransferSnapshot?,
): Boolean {
    if (snapshot == null) return false
    val allItems = snapshot.items + snapshot.groups.flatMap { it.items }
    return allItems.any {
        (it.state == FfiTransferState.FAILED || it.state == FfiTransferState.CANCELLED) &&
            transferItemMatchesQueued(it, queued)
    }
}

internal fun hasZeroActiveServerTransfers(snapshot: FfiTransferSnapshot): Boolean {
    if (snapshot.activeCount > 0u) return false
    val allItems = snapshot.items + snapshot.groups.flatMap { it.items }
    return allItems.none { item ->
        item.isActive ||
            item.state == FfiTransferState.QUEUED ||
            item.state == FfiTransferState.DOWNLOADING ||
            item.state == FfiTransferState.ORGANIZING
    }
}

private fun AppUiState.localAcquireTrackPool(): List<FfiTrack> = buildList {
    addAll(libraryTracks)
    searchResults?.localTracks?.let(::addAll)
    addAll(recentTracks)
    addAll(starredTracks)
    addAll(offlineTracks)
    addAll(queueTracks)
    triageDeck.mapNotNullTo(this) { it.track }
}

/**
 * Reconciles pending `RemoteAcquireUiState.Queued` entries against the local library and server
 * transfer snapshot so WS drops or completed background imports never leave stale queued entries.
 * Returns `true` if a library refresh was triggered.
 */
internal suspend fun reconcilePendingAcquiresState(
    readState: () -> AppUiState,
    updateState: ((AppUiState) -> AppUiState) -> Unit,
    searchLocalTracks: suspend (artist: String, title: String) -> List<FfiTrack>,
    refreshLibrary: suspend () -> Boolean,
    onAcquireSettled: (requestId: String) -> Unit,
    lastSyncMs: Long = 0L,
    nowMs: Long = System.currentTimeMillis(),
): Boolean {
    val initialState = readState()
    val queuedEntries = initialState.acquireStates.entries.mapNotNull { (key, value) ->
        (value as? RemoteAcquireUiState.Queued)?.let { key to it }
    }
    if (queuedEntries.isEmpty()) return false

    suspend fun resolveInLibrary(
        artist: String,
        title: String,
        inMemoryPool: List<FfiTrack>,
    ): FfiTrack? {
        findMatchingLocalTrack(artist, title, inMemoryPool)?.let { return it }
        val searched = searchLocalTracks(artist, title)
        return if (searched.isNotEmpty()) findMatchingLocalTrack(artist, title, searched) else null
    }

    val initialPool = initialState.localAcquireTrackPool()
    val matchedNow = linkedMapOf<String, FfiTrack>()
    val settledNow = linkedSetOf<String>()
    val unresolved = mutableListOf<Pair<String, RemoteAcquireUiState.Queued>>()

    for ((trackKey, queued) in queuedEntries) {
        val found = resolveInLibrary(queued.artist, queued.title, initialPool)
        if (found != null) {
            matchedNow[trackKey] = found
            settledNow.add(queued.requestId)
        } else {
            unresolved.add(trackKey to queued)
        }
    }

    if (matchedNow.isNotEmpty()) {
        updateState { st ->
            val nextAcquire = st.acquireStates.toMutableMap()
            for ((trackKey, track) in matchedNow) {
                if (nextAcquire[trackKey] is RemoteAcquireUiState.Queued) {
                    nextAcquire[trackKey] = RemoteAcquireUiState.InLibrary(track.id)
                }
            }
            st.copy(
                acquireStates = nextAcquire,
                ownedRemoteTracks = st.ownedRemoteTracks + matchedNow,
                activeSourceChoice = st.activeSourceChoice?.takeUnless { it.requestId in settledNow },
            )
        }
        settledNow.forEach(onAcquireSettled)
    }

    if (unresolved.isEmpty()) return false

    val currentSnapshot = readState().transferSnapshot
    val candidatesForCheck = unresolved.filter { (_, queued) ->
        if (hasMatchingActiveTransfer(queued, currentSnapshot)) return@filter false
        val ageMs = (nowMs - queued.queuedAtMs).coerceAtLeast(0L)
        ageMs >= MainViewModel.STALE_ACQUIRE_SYNC_THRESHOLD_MS ||
            hasMatchingInLibraryTransfer(queued, currentSnapshot)
    }
    if (candidatesForCheck.isEmpty()) return false

    val syncAllowed = lastSyncMs == 0L ||
        (nowMs - lastSyncMs) >= MainViewModel.STALE_ACQUIRE_SYNC_COOLDOWN_MS
    val didSync = if (syncAllowed) refreshLibrary() else false

    val stateAfterSync = readState()
    val postSyncPool = stateAfterSync.localAcquireTrackPool()
    val latestSnapshot = stateAfterSync.transferSnapshot

    val matchedAfterSync = linkedMapOf<String, FfiTrack>()
    val staleToClear = mutableListOf<Pair<String, String>>()
    val settledAfterSync = linkedSetOf<String>()

    for ((trackKey, queued) in candidatesForCheck) {
        val found = resolveInLibrary(queued.artist, queued.title, postSyncPool)
        if (found != null) {
            matchedAfterSync[trackKey] = found
            settledAfterSync.add(queued.requestId)
        } else if (latestSnapshot != null && !hasMatchingActiveTransfer(queued, latestSnapshot)) {
            val ageMs = (nowMs - queued.queuedAtMs).coerceAtLeast(0L)
            val canClearAsStale = ageMs >= MainViewModel.STALE_ACQUIRE_CLEAR_THRESHOLD_MS &&
                (hasZeroActiveServerTransfers(latestSnapshot) || hasMatchingTerminalTransfer(queued, latestSnapshot))
            if (canClearAsStale) {
                staleToClear.add(trackKey to queued.requestId)
                settledAfterSync.add(queued.requestId)
            }
        }
    }

    if (matchedAfterSync.isNotEmpty() || staleToClear.isNotEmpty()) {
        updateState { st ->
            val nextAcquire = st.acquireStates.toMutableMap()
            for ((trackKey, track) in matchedAfterSync) {
                if (nextAcquire[trackKey] is RemoteAcquireUiState.Queued) {
                    nextAcquire[trackKey] = RemoteAcquireUiState.InLibrary(track.id)
                }
            }
            for ((trackKey, reqId) in staleToClear) {
                val current = nextAcquire[trackKey]
                if (current is RemoteAcquireUiState.Queued && current.requestId == reqId) {
                    nextAcquire.remove(trackKey)
                }
            }
            st.copy(
                acquireStates = nextAcquire,
                ownedRemoteTracks = st.ownedRemoteTracks + matchedAfterSync,
                activeSourceChoice = st.activeSourceChoice?.takeUnless { it.requestId in settledAfterSync },
            )
        }
        settledAfterSync.forEach(onAcquireSettled)
    }

    return didSync
}
