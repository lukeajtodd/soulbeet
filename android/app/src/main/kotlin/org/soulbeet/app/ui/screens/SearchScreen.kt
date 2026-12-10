package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil.compose.SubcomposeAsyncImage
import coil.request.ImageRequest
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MornyeDownloadOptionsUi
import org.soulbeet.app.RemoteAcquireUiState
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.MornyeAcquireBackend
import org.soulbeet.app.data.MornyeAcquireQuality
import org.soulbeet.app.data.MornyeResolveResponse
import org.soulbeet.app.data.MornyeResolvedTrack
import org.soulbeet.app.data.MornyeSearchAlbum
import org.soulbeet.app.data.MornyeSearchPlaylist
import org.soulbeet.app.data.MornyeSearchTrack
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.formatFanCount
import org.soulbeet.app.formatReleaseYear
import org.soulbeet.app.formatRemoteAlbumMeta
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.OfflineDot
import org.soulbeet.app.ui.components.PlaylistArtwork
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack
import java.util.Locale

private val QUICK_MOOD_PILLS = listOf(
    "Synthpop",
    "French Electro",
    "Late Night Jazz",
    "Ambient Focus",
    "Drive Rock",
    "Indie Chill",
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SearchScreen(
    state: AppUiState,
    artAuthority: String,
    bottomContentPadding: PaddingValues,
    onQueryChange: (String) -> Unit,
    onSubmitQuery: (String) -> Unit,
    onClearRecents: () -> Unit,
    onSelectFilter: (SearchFilter) -> Unit,
    onPlayTrack: (FfiTrack) -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onStartTrackRadio: (FfiTrack) -> Unit = {},
    onAddToJam: (FfiTrack) -> Unit = {},
    onPlayNext: ((FfiTrack) -> Unit)? = null,
    onAddToQueue: ((FfiTrack) -> Unit)? = null,
    onGoToAlbum: ((FfiTrack) -> Unit)? = null,
    onGoToArtist: ((FfiTrack) -> Unit)? = null,
    onOpenAlbum: (FfiAlbum) -> Unit,
    onOpenArtist: (FfiArtist) -> Unit,
    onOpenPlaylist: (FfiPlaylist) -> Unit,
    onAcquireTrack: (FfiOnlineTrackMatch) -> Unit,
    onOpenRemoteAlbum: (FfiOnlineAlbumMatch) -> Unit,
    onOpenRemoteArtist: (FfiOnlineArtistMatch) -> Unit,
    onSearchDeepCatalog: () -> Unit,
    onToggleMornyeProvider: (String) -> Unit = {},
    onAcquireMornyeTrack: (MornyeSearchTrack) -> Unit = {},
    onOpenMornyeAlbum: (MornyeSearchAlbum) -> Unit = {},
    onOpenMornyePlaylist: (MornyeSearchPlaylist) -> Unit = {},
    onRetryMornyeResolve: () -> Unit = {},
    onReopenMornyePreview: () -> Unit = {},
    modifier: Modifier = Modifier,
    listState: LazyListState = rememberLazyListState(),
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focusManager = LocalFocusManager.current
    val results = state.searchResults

    Column(modifier = modifier.fillMaxSize()) {
        // Sticky Search Input & Filter Pills (All | Tracks | Albums | Artists)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            OutlinedTextField(
                value = state.searchQuery,
                onValueChange = onQueryChange,
                placeholder = {
                    Text(
                        text = when {
                            state.config.offlineOnly -> "Search offline library..."
                            state.mornyeAvailable -> "Search or paste Spotify / Apple / YT Music link..."
                            else -> "Search library & global catalog..."
                        },
                        style = type.body,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                leadingIcon = {
                    Icon(
                        imageVector = Icons.Filled.Search,
                        contentDescription = null,
                        tint = colors.textMuted,
                    )
                },
                trailingIcon = {
                    if (state.searchQuery.isNotEmpty()) {
                        IconButton(
                            onClick = { onQueryChange("") },
                            modifier = Modifier.size(48.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Close,
                                contentDescription = "Clear search",
                                tint = colors.textSecondary,
                            )
                        }
                    }
                },
                singleLine = true,
                shape = SoulbeetShapes.full,
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = colors.leafSolid,
                    unfocusedBorderColor = colors.borderDefault,
                    focusedContainerColor = colors.surfaceHighest,
                    unfocusedContainerColor = colors.surface,
                    focusedTextColor = colors.textPrimary,
                    unfocusedTextColor = colors.textPrimary,
                    cursorColor = colors.leafSolid,
                ),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(
                    onSearch = {
                        focusManager.clearFocus()
                        onSubmitQuery(state.searchQuery)
                    },
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(SearchFilter.entries) { filter ->
                    val selected = state.searchFilter == filter
                    Surface(
                        onClick = { onSelectFilter(filter) },
                        color = if (selected) colors.leafSurface else colors.surfaceHigh,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(
                            1.dp,
                            if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderSubtle,
                        ),
                        modifier = Modifier.heightIn(min = 48.dp),
                    ) {
                        Box(
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = filter.label,
                                style = type.bodySm,
                                color = if (selected) colors.leafText else colors.textSecondary,
                            )
                        }
                    }
                }
            }

            if (state.mornyeAvailable && state.activeMornyeProviders.isNotEmpty()) {
                LazyRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    items(state.activeMornyeProviders, key = { "mp_${it.id}" }) { provider ->
                        val selected = provider.id in state.selectedMornyeProviders
                        val style = mornyeProviderStyle(provider.id)
                        Surface(
                            onClick = { onToggleMornyeProvider(provider.id) },
                            color = if (selected) style.container else colors.surface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(
                                1.dp,
                                if (selected) style.border else colors.borderSubtle,
                            ),
                            modifier = Modifier.heightIn(min = 38.dp),
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                if (selected) {
                                    Icon(
                                        imageVector = Icons.Filled.Check,
                                        contentDescription = null,
                                        tint = style.content,
                                        modifier = Modifier.size(14.dp),
                                    )
                                }
                                Text(
                                    text = provider.name,
                                    style = type.bodySm,
                                    color = if (selected) style.content else colors.textMuted,
                                )
                            }
                        }
                    }
                }
            }
        }

        SeamLightBar(active = state.isSearching || state.isSearchingMornye || state.isResolvingMornyeUrl)

        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(
                start = 16.dp,
                end = 16.dp,
                top = 8.dp,
                bottom = bottomContentPadding.calculateBottomPadding() + 24.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (state.searchQuery.isBlank()) {
                if (state.config.recentSearches.isNotEmpty()) {
                    item(key = "recent_searches") {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = "Recent Searches",
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                                TextButton(onClick = onClearRecents) {
                                    Text("Clear", style = type.monoSm, color = colors.textMuted)
                                }
                            }
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                state.config.recentSearches.forEach { recent ->
                                    Surface(
                                        onClick = {
                                            focusManager.clearFocus()
                                            onSubmitQuery(recent)
                                        },
                                        color = colors.surface,
                                        shape = SoulbeetShapes.full,
                                        border = BorderStroke(1.dp, colors.borderSubtle),
                                        modifier = Modifier.heightIn(min = 48.dp),
                                    ) {
                                        Row(
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Filled.History,
                                                contentDescription = null,
                                                tint = colors.textMuted,
                                                modifier = Modifier.size(16.dp),
                                            )
                                            Text(
                                                text = recent,
                                                style = type.bodySm,
                                                color = colors.textPrimary,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                item(key = "quick_moods") {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(
                            text = "Quick Moods & Genres",
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            QUICK_MOOD_PILLS.forEach { mood ->
                                Surface(
                                    onClick = {
                                        focusManager.clearFocus()
                                        onSubmitQuery(mood)
                                    },
                                    color = colors.surfaceHigh,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.borderDefault),
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Box(
                                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            text = mood,
                                            style = type.bodySm,
                                            color = colors.textPrimary,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            } else if (SoulbeetApiClient.looksLikeMusicUrl(state.searchQuery)) {
                item(key = "mornye_url_resolver_card") {
                    when {
                        state.config.offlineOnly -> {
                            Surface(
                                color = colors.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.borderSubtle),
                            ) {
                                Text(
                                    text = "Connect online to resolve streaming links.",
                                    style = type.body,
                                    color = colors.textSecondary,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(16.dp),
                                )
                            }
                        }

                        state.isResolvingMornyeUrl -> {
                            Surface(
                                color = colors.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.35f)),
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(16.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    CircularProgressIndicator(
                                        color = colors.leafSolid,
                                        strokeWidth = 2.dp,
                                        modifier = Modifier.size(20.dp),
                                    )
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(
                                            text = "Resolving music link...",
                                            style = type.body,
                                            color = colors.textPrimary,
                                        )
                                        Text(
                                            text = state.searchQuery.trim(),
                                            style = type.monoXs,
                                            color = colors.textMuted,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        }

                        state.mornyeResolveError != null -> {
                            Surface(
                                color = colors.crimsonSurface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            ) {
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(16.dp),
                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Text(
                                        text = state.mornyeResolveError,
                                        style = type.bodySm,
                                        color = colors.crimsonText,
                                    )
                                    OutlinedButton(
                                        onClick = onRetryMornyeResolve,
                                        shape = SoulbeetShapes.full,
                                        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.5f)),
                                    ) {
                                        Text("Retry", style = type.bodySm, color = colors.crimsonText)
                                    }
                                }
                            }
                        }

                        state.mornyeResolvedPreview != null -> {
                            val preview = state.mornyeResolvedPreview
                            Surface(
                                onClick = onReopenMornyePreview,
                                color = colors.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.4f)),
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(14.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    RemoteArtwork(
                                        imageUrl = preview.coverUrl,
                                        fallbackTitle = preview.title,
                                        size = 48.dp,
                                        shape = SoulbeetShapes.xs,
                                        preferMusicIcon = true,
                                    )
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(3.dp),
                                    ) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            MornyeSourceBadge(source = preview.source)
                                            Text(
                                                text = preview.kind.uppercase(Locale.ROOT),
                                                style = type.monoXs,
                                                color = colors.textMuted,
                                            )
                                        }
                                        Text(
                                            text = preview.title,
                                            style = type.body,
                                            color = colors.textPrimary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        Text(
                                            text = "${preview.trackCount} tracks · Tap to preview & download",
                                            style = type.monoXs,
                                            color = colors.leafText,
                                        )
                                    }
                                    Icon(
                                        imageVector = Icons.Filled.Link,
                                        contentDescription = "Open preview",
                                        tint = colors.leafText,
                                    )
                                }
                            }
                        }
                    }
                }
            } else {
                val showTracks = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.TRACKS
                val showAlbums = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.ALBUMS
                val showArtists = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.ARTISTS
                val showPlaylists = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.PLAYLISTS
                val showCatalog = !state.config.offlineOnly
                val showMornye = !state.config.offlineOnly && state.mornyeAvailable

                val localArtists = if (showArtists) results?.localArtists.orEmpty() else emptyList()
                val localTracks = if (showTracks) results?.localTracks.orEmpty() else emptyList()
                val localAlbums = if (showAlbums) results?.localAlbums.orEmpty() else emptyList()
                val matchingPlaylists = if (showPlaylists) {
                    val q = state.searchQuery.trim().lowercase(Locale.ROOT)
                    state.playlists.filter { it.name.lowercase(Locale.ROOT).contains(q) }
                } else {
                    emptyList()
                }

                val mornyeTracks = if (showMornye && showTracks) state.mornyeSearchResults?.tracks.orEmpty() else emptyList()
                val mornyeAlbums = if (showMornye && showAlbums) state.mornyeSearchResults?.albums.orEmpty() else emptyList()
                val mornyePlaylists = if (showMornye && showPlaylists) state.mornyeSearchResults?.playlists.orEmpty() else emptyList()

                val onlineArtists = if (showCatalog && showArtists) results?.onlineArtists.orEmpty() else emptyList()
                val onlineTracks = if (showCatalog && showTracks) results?.onlineTracks.orEmpty() else emptyList()
                val onlineAlbums = if (showCatalog && showAlbums) results?.onlineAlbums.orEmpty() else emptyList()

                val hasLibraryHits = localArtists.isNotEmpty() ||
                    localTracks.isNotEmpty() ||
                    localAlbums.isNotEmpty() ||
                    matchingPlaylists.isNotEmpty()
                val hasMornyeHits = mornyeTracks.isNotEmpty() ||
                    mornyeAlbums.isNotEmpty() ||
                    mornyePlaylists.isNotEmpty()
                val hasCatalogHits = onlineArtists.isNotEmpty() ||
                    onlineTracks.isNotEmpty() ||
                    onlineAlbums.isNotEmpty()

                if (results != null) {
                    item(key = "search_telemetry") {
                        val localTotal = results.localTracks.size + results.localAlbums.size + results.localArtists.size
                        val catalogTotal = results.onlineTracks.size + results.onlineAlbums.size + results.onlineArtists.size
                        val mornyeTotal = (state.mornyeSearchResults?.tracks?.size ?: 0) +
                            (state.mornyeSearchResults?.albums?.size ?: 0) +
                            (state.mornyeSearchResults?.playlists?.size ?: 0)
                        val catalogSuffix = when {
                            state.config.offlineOnly -> " · OFFLINE"
                            state.isSearchingRemote -> " · SEARCHING CATALOG..."
                            else -> " · $catalogTotal CATALOG"
                        }
                        val mornyeSuffix = when {
                            !showMornye -> ""
                            state.isSearchingMornye -> " · SEARCHING PROVIDERS..."
                            else -> " · $mornyeTotal STREAMING"
                        }
                        Text(
                            text = "${results.elapsedMs}MS · $localTotal LIBRARY$mornyeSuffix$catalogSuffix",
                            style = type.monoXs,
                            color = colors.textMuted,
                        )
                    }
                }

                // =============================================================
                // Section 1: In Your Library (instant local FTS5)
                // =============================================================
                if (hasLibraryHits) {
                    item(key = "header_library_section") {
                        Text(
                            text = "In Your Library",
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                    }

                    if (localArtists.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_local_artists") {
                                Text(text = "ARTISTS", style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        items(localArtists.take(if (state.searchFilter == SearchFilter.ARTISTS) 25 else 6), key = { "ar_${it.id}" }) { artist ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 56.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .clickable { onOpenArtist(artist) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TrackArtwork(
                                    coverArtId = artist.coverArtId,
                                    artAuthority = artAuthority,
                                    fallbackTitle = artist.name,
                                    size = 44.dp,
                                    shape = SoulbeetShapes.full,
                                    fallbackKind = ArtworkFallbackKind.ARTIST,
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = artist.name,
                                        style = type.body,
                                        color = colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = if (artist.albumCount == 1L) "1 album" else "${artist.albumCount} albums",
                                        style = type.monoSm,
                                        color = colors.textMuted,
                                    )
                                }
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }

                    if (localTracks.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_local_tracks") {
                                Text(text = "TRACKS", style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        items(localTracks.take(if (state.searchFilter == SearchFilter.TRACKS) 30 else 10), key = { "lt_${it.id}" }) { track ->
                            val isCached = state.offlineTrackIds.contains(track.id)
                            val unavailableOffline = state.config.offlineOnly && !isCached
                            TrackRow(
                                title = track.title,
                                artist = track.artistName,
                                durationSecs = track.durationSecs,
                                coverArtId = track.coverArtId,
                                artAuthority = artAuthority,
                                isPlaying = state.playback.currentTrackId == track.id,
                                isOfflineCached = isCached,
                                isUnavailableOffline = unavailableOffline,
                                isPendingDiscovery = track.isDiscovery,
                                isStarred = track.starred,
                                userRating = track.userRating.toInt(),
                                onClick = { onPlayTrack(track) },
                                onStarClick = { onStarTrack(track) },
                                onAddToPlaylistClick = { onAddToPlaylist(track) },
                                onPlayNextClick = if (!unavailableOffline && onPlayNext != null) ({ onPlayNext(track) }) else null,
                                onAddToQueueClick = if (!unavailableOffline && onAddToQueue != null) ({ onAddToQueue(track) }) else null,
                                onGoToAlbumClick = if (onGoToAlbum != null && !track.albumId.isNullOrBlank()) ({ onGoToAlbum(track) }) else null,
                                onGoToArtistClick = if (onGoToArtist != null && (!track.artistId.isNullOrBlank() || track.artistName.isNotBlank())) ({ onGoToArtist(track) }) else null,
                                onStartRadioClick = { onStartTrackRadio(track) },
                                onAddToJamClick = if (state.jamRoom != null) ({ onAddToJam(track) }) else null,
                                onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                            )
                        }
                    }

                    if (localAlbums.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_local_albums") {
                                Text(text = "ALBUMS", style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        items(localAlbums.take(if (state.searchFilter == SearchFilter.ALBUMS) 25 else 6), key = { "al_${it.id}" }) { album ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 56.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .clickable { onOpenAlbum(album) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TrackArtwork(
                                    coverArtId = album.coverArtId,
                                    artAuthority = artAuthority,
                                    fallbackTitle = album.name,
                                    size = 44.dp,
                                    shape = SoulbeetShapes.xs,
                                    fallbackKind = ArtworkFallbackKind.ALBUM,
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = album.name,
                                        style = type.body,
                                        color = colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = buildString {
                                            append(album.artistName)
                                            album.year?.let { y -> append(" · $y") }
                                        },
                                        style = type.bodySm,
                                        color = colors.textSecondary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }

                    if (matchingPlaylists.isNotEmpty()) {
                        item(key = "sub_local_playlists") {
                            Text(text = "PLAYLISTS", style = type.monoXs, color = colors.textMuted)
                        }
                        items(matchingPlaylists.take(8), key = { "pl_${it.id}" }) { pl ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 56.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .clickable { onOpenPlaylist(pl) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                PlaylistArtwork(
                                    name = pl.name,
                                    coverArtId = pl.coverArtId,
                                    artAuthority = artAuthority,
                                    size = 44.dp,
                                    slug = pl.slug,
                                    kind = pl.kind,
                                    shape = SoulbeetShapes.xs,
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = pl.name,
                                        style = type.body,
                                        color = colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = if (pl.songCount == 1L) "1 track" else "${pl.songCount} tracks",
                                        style = type.monoSm,
                                        color = colors.textMuted,
                                    )
                                }
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }
                }

                // =============================================================
                // Section 1B: Streaming Providers (Mornye multi-provider)
                // =============================================================
                if (showMornye && (state.isSearchingMornye || hasMornyeHits || state.mornyeSearchError != null)) {
                    item(key = "header_mornye_section") {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (hasLibraryHits) {
                                HorizontalDivider(
                                    color = colors.borderSubtle,
                                    modifier = Modifier.padding(bottom = 8.dp),
                                )
                            }
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text(
                                    text = "Streaming Providers",
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                                if (state.isSearchingMornye) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        CircularProgressIndicator(
                                            color = colors.leafSolid,
                                            strokeWidth = 2.dp,
                                            modifier = Modifier.size(14.dp),
                                        )
                                        Text(
                                            text = "Searching providers...",
                                            style = type.monoXs,
                                            color = colors.textMuted,
                                        )
                                    }
                                }
                            }
                            if (hasMornyeHits && !state.isSearchingMornye) {
                                Text(
                                    text = "Tap a track to acquire, or open an album or playlist to preview & batch download.",
                                    style = type.bodySm,
                                    color = colors.textMuted,
                                )
                            }
                        }
                    }

                    if (!state.mornyeSearchError.isNullOrBlank() && !state.isSearchingMornye) {
                        item(key = "mornye_search_error") {
                            Surface(
                                color = colors.crimsonSurface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            ) {
                                Text(
                                    text = state.mornyeSearchError,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(14.dp),
                                )
                            }
                        }
                    }

                    if (mornyeTracks.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_mornye_tracks") {
                                Text(text = "TRACKS", style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        itemsIndexed(
                            mornyeTracks,
                            key = { idx, tr -> "mtr_${idx}_${tr.source}_${tr.id}" },
                        ) { _, track ->
                            val match = track.toFfiOnlineTrackMatch()
                            val acqKey = acquireTrackKey(match)
                            val acquireState = resolveRemoteRowAcquireState(state, match, acqKey)
                                ?: if (track.inLibrary) RemoteAcquireUiState.InLibrary("") else null
                            MornyeSearchTrackRow(
                                track = track,
                                acquireState = acquireState,
                                onClick = { onAcquireMornyeTrack(track) },
                            )
                        }
                    }

                    if (mornyeAlbums.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_mornye_albums") {
                                Text(text = "ALBUMS", style = type.monoXs, color = colors.textMuted)
                            }
                            item(key = "mornye_albums_row") {
                                LazyRow(
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    contentPadding = PaddingValues(vertical = 2.dp),
                                ) {
                                    itemsIndexed(
                                        mornyeAlbums,
                                        key = { idx, al -> "mal_${idx}_${al.source}_${al.id}" },
                                    ) { _, album ->
                                        MornyeAlbumCard(
                                            album = album,
                                            onClick = { onOpenMornyeAlbum(album) },
                                            modifier = Modifier.width(152.dp),
                                        )
                                    }
                                }
                            }
                        } else {
                            val albumRows = mornyeAlbums.chunked(2)
                            itemsIndexed(
                                albumRows,
                                key = { idx, row -> "mal_grid_${idx}_${row.first().id}" },
                            ) { _, pair ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    pair.forEach { album ->
                                        MornyeAlbumCard(
                                            album = album,
                                            onClick = { onOpenMornyeAlbum(album) },
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                    if (pair.size == 1) {
                                        Spacer(modifier = Modifier.weight(1f))
                                    }
                                }
                            }
                        }
                    }

                    if (mornyePlaylists.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_mornye_playlists") {
                                Text(text = "PLAYLISTS", style = type.monoXs, color = colors.textMuted)
                            }
                            item(key = "mornye_playlists_row") {
                                LazyRow(
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    contentPadding = PaddingValues(vertical = 2.dp),
                                ) {
                                    itemsIndexed(
                                        mornyePlaylists,
                                        key = { idx, pl -> "mpl_${idx}_${pl.source}_${pl.id}" },
                                    ) { _, playlist ->
                                        MornyePlaylistCard(
                                            playlist = playlist,
                                            onClick = { onOpenMornyePlaylist(playlist) },
                                            modifier = Modifier.width(156.dp),
                                        )
                                    }
                                }
                            }
                        } else {
                            val playlistRows = mornyePlaylists.chunked(2)
                            itemsIndexed(
                                playlistRows,
                                key = { idx, row -> "mpl_grid_${idx}_${row.first().id}" },
                            ) { _, pair ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    pair.forEach { playlist ->
                                        MornyePlaylistCard(
                                            playlist = playlist,
                                            onClick = { onOpenMornyePlaylist(playlist) },
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                    if (pair.size == 1) {
                                        Spacer(modifier = Modifier.weight(1f))
                                    }
                                }
                            }
                        }
                    }
                }

                // =============================================================
                // Section 2: Remote Catalog (debounced Deezer / MusicBrainz)
                // =============================================================
                if (showCatalog && (state.isSearchingRemote || hasCatalogHits || state.remoteSearchError != null)) {
                    item(key = "header_remote_catalog") {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (hasLibraryHits || hasMornyeHits) {
                                HorizontalDivider(
                                    color = colors.borderSubtle,
                                    modifier = Modifier.padding(bottom = 8.dp),
                                )
                            }
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Text(
                                        text = "Catalog",
                                        style = type.titleMd,
                                        color = colors.textPrimary,
                                    )
                                    results?.remoteProvider?.takeIf { it.isNotBlank() && !state.isSearchingRemote }?.let { provider ->
                                        Surface(
                                            color = colors.surfaceHigh,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.borderSubtle),
                                        ) {
                                            Text(
                                                text = provider.uppercase(Locale.ROOT),
                                                style = type.monoXs,
                                                color = colors.textMuted,
                                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                            )
                                        }
                                    }
                                }

                                if (state.isSearchingRemote) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        CircularProgressIndicator(
                                            color = colors.leafSolid,
                                            strokeWidth = 2.dp,
                                            modifier = Modifier.size(14.dp),
                                        )
                                        Text(
                                            text = "Searching catalog...",
                                            style = type.monoXs,
                                            color = colors.textMuted,
                                        )
                                    }
                                }
                            }

                            if (hasCatalogHits && !state.isSearchingRemote) {
                                Text(
                                    text = "Not in library. Tap a track to acquire & play, or open an album or artist.",
                                    style = type.bodySm,
                                    color = colors.textMuted,
                                )
                            }
                        }
                    }

                    if (!state.remoteSearchError.isNullOrBlank() && !state.isSearchingRemote) {
                        item(key = "remote_search_error") {
                            Surface(
                                color = colors.crimsonSurface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            ) {
                                Text(
                                    text = state.remoteSearchError,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(14.dp),
                                )
                            }
                        }
                    }

                    // Remote Artists: horizontal scrollable circular avatar cards
                    if (onlineArtists.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_remote_artists") {
                                Text(text = "ARTISTS", style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        item(key = "remote_artists_row") {
                            LazyRow(
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                                contentPadding = PaddingValues(vertical = 2.dp),
                            ) {
                                itemsIndexed(
                                    onlineArtists,
                                    key = { idx, artist -> "rar_${idx}_${artist.id}" },
                                ) { _, artist ->
                                    RemoteArtistCard(
                                        artist = artist,
                                        onClick = { onOpenRemoteArtist(artist) },
                                    )
                                }
                            }
                        }
                    }

                    // Remote Tracks: clean rows with cover art, variant badge, duration, and 1-tap Acquire & Play
                    if (onlineTracks.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_remote_tracks") {
                                Text(text = "TRACKS", style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        itemsIndexed(
                            onlineTracks,
                            key = { idx, match -> "rtr_${idx}_${acquireTrackKey(match)}" },
                        ) { _, match ->
                            val acqKey = acquireTrackKey(match)
                            RemoteTrackRow(
                                match = match,
                                acquireState = resolveRemoteRowAcquireState(state, match, acqKey),
                                isOfflineCached = state.isTrackOfflineCached(match, acqKey),
                                onClick = { onAcquireTrack(match) },
                            )
                        }
                    }

                    // Remote Albums: horizontal carousel under All, 2-column grid under Albums
                    if (onlineAlbums.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_remote_albums") {
                                Text(text = "ALBUMS", style = type.monoXs, color = colors.textMuted)
                            }
                            item(key = "remote_albums_row") {
                                LazyRow(
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    contentPadding = PaddingValues(vertical = 2.dp),
                                ) {
                                    itemsIndexed(
                                        onlineAlbums,
                                        key = { idx, album -> "ral_${idx}_${album.id}" },
                                    ) { _, album ->
                                        RemoteAlbumCard(
                                            album = album,
                                            onClick = { onOpenRemoteAlbum(album) },
                                            modifier = Modifier.width(144.dp),
                                        )
                                    }
                                }
                            }
                        } else {
                            val albumRows = onlineAlbums.chunked(2)
                            itemsIndexed(
                                albumRows,
                                key = { idx, row -> "ral_grid_${idx}_${row.first().id}" },
                            ) { _, pair ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    pair.forEach { album ->
                                        RemoteAlbumCard(
                                            album = album,
                                            onClick = { onOpenRemoteAlbum(album) },
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                    if (pair.size == 1) {
                                        Spacer(modifier = Modifier.weight(1f))
                                    }
                                }
                            }
                        }
                    }
                }

                // Empty state only when local, Mornye, and remote have settled with 0 shown results
                val totalShown = localArtists.size +
                    localTracks.size +
                    localAlbums.size +
                    matchingPlaylists.size +
                    mornyeTracks.size +
                    mornyeAlbums.size +
                    mornyePlaylists.size +
                    onlineArtists.size +
                    onlineTracks.size +
                    onlineAlbums.size

                if (totalShown == 0 && !state.isSearching && !state.isSearchingRemote && !state.isSearchingMornye) {
                    item(key = "no_results") {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = "No matches for \"${state.searchQuery.trim()}\"",
                                style = type.body,
                                color = colors.textSecondary,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(20.dp),
                            )
                        }
                    }
                }

                // Deep Catalog MusicBrainz Footer
                if (showCatalog && !state.isSearchingRemote && results != null) {
                    val isMusicBrainz = results.remoteProvider.equals("musicbrainz", ignoreCase = true)
                    item(key = "deep_catalog_footer") {
                        if (results.remoteFallbackUsed || isMusicBrainz) {
                            Text(
                                text = "Showing deeper catalog results from MusicBrainz",
                                style = type.bodySm,
                                color = colors.textMuted,
                                textAlign = TextAlign.Center,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 8.dp),
                            )
                        } else {
                            Surface(
                                color = colors.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.borderSubtle),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp)
                                    .clip(SoulbeetShapes.md)
                                    .clickable { onSearchDeepCatalog() },
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 14.dp, vertical = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.Center,
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.Search,
                                        contentDescription = null,
                                        tint = colors.leafText,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Spacer(modifier = Modifier.width(8.dp))
                                    Text(
                                        text = "Didn't find a niche release? Search deeper catalog (MusicBrainz)",
                                        style = type.bodySm,
                                        color = colors.leafText,
                                        textAlign = TextAlign.Center,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun RemoteArtwork(
    imageUrl: String?,
    fallbackTitle: String,
    size: Dp? = null,
    shape: Shape = SoulbeetShapes.xs,
    preferMusicIcon: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val cleanUrl = imageUrl?.trim()?.takeIf { it.isNotEmpty() }
    val sizeMod = if (size != null) modifier.size(size) else modifier

    val placeholder: @Composable (Boolean) -> Unit = { drawBorder ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .clip(shape)
                .background(
                    Brush.linearGradient(
                        colors = listOf(colors.surfaceHigh, colors.surfaceLow),
                        start = Offset.Zero,
                        end = Offset(120f, 120f),
                    ),
                )
                .then(
                    if (drawBorder) Modifier.border(1.dp, colors.borderSubtle, shape) else Modifier,
                ),
            contentAlignment = Alignment.Center,
        ) {
            val initial = fallbackTitle.trim().firstOrNull()?.uppercaseChar()?.toString()
            if (!preferMusicIcon && initial != null) {
                Text(
                    text = initial,
                    style = if (size != null && size >= 96.dp) type.display else type.titleMd,
                    color = colors.textMuted,
                )
            } else {
                Icon(
                    imageVector = Icons.Filled.MusicNote,
                    contentDescription = null,
                    tint = colors.textMuted,
                    modifier = Modifier.size(
                        if (size != null) (size * 0.44f).coerceIn(16.dp, 38.dp) else 28.dp,
                    ),
                )
            }
        }
    }

    if (cleanUrl == null) {
        Box(modifier = sizeMod) { placeholder(true) }
    } else {
        SubcomposeAsyncImage(
            model = ImageRequest.Builder(context)
                .data(cleanUrl)
                .crossfade(true)
                .build(),
            contentDescription = fallbackTitle,
            contentScale = ContentScale.Crop,
            loading = { placeholder(false) },
            error = { placeholder(false) },
            modifier = sizeMod
                .clip(shape)
                .border(1.dp, colors.borderSubtle, shape),
        )
    }
}

@Composable
private fun RemoteArtistCard(
    artist: FfiOnlineArtistMatch,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val subtitle = formatFanCount(artist.fanCount)
        ?: artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() }

    Column(
        modifier = modifier
            .width(104.dp)
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick)
            .padding(horizontal = 4.dp, vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        RemoteArtwork(
            imageUrl = artist.pictureUrl,
            fallbackTitle = artist.name,
            size = 76.dp,
            shape = SoulbeetShapes.full,
            preferMusicIcon = false,
        )
        Text(
            text = artist.name,
            style = type.bodySm,
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
        if (subtitle != null) {
            Text(
                text = subtitle,
                style = type.monoXs,
                color = colors.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
private fun RemoteAlbumCard(
    album: FfiOnlineAlbumMatch,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val year = formatReleaseYear(album.releaseDate)
    val trackCountLabel = album.trackCount?.takeIf { it > 0u }?.let { count ->
        if (count == 1u) "1 track" else "$count tracks"
    }
    val metaLine = listOfNotNull(year, trackCountLabel).joinToString(" · ")

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            RemoteArtwork(
                imageUrl = album.coverUrl,
                fallbackTitle = album.title,
                size = null,
                shape = SoulbeetShapes.sm,
                preferMusicIcon = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(1f),
            )
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = album.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = album.artist,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (metaLine.isNotEmpty()) {
                    Text(
                        text = metaLine,
                        style = type.monoXs,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

private fun resolveRemoteRowAcquireState(
    state: AppUiState,
    match: FfiOnlineTrackMatch,
    acqKey: String = acquireTrackKey(match),
): RemoteAcquireUiState? =
    state.acquireStates[acqKey]
        ?: state.ownedRemoteTracks[acqKey]?.let { RemoteAcquireUiState.InLibrary(it.id) }

@Composable
internal fun RemoteTrackRow(
    match: FfiOnlineTrackMatch,
    acquireState: RemoteAcquireUiState?,
    isOfflineCached: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    trackNumber: Int? = null,
    showCoverArt: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isQueuing = acquireState is RemoteAcquireUiState.Queuing
    val subtitle = buildString {
        append(match.artist)
        val albumName = match.album.trim()
        if (albumName.isNotEmpty()) {
            append(" · ")
            append(albumName)
        }
    }
    val variant = match.variantLabel?.trim()?.takeIf { it.isNotEmpty() }
    val durationText = match.durationSecs.toLong().takeIf { it > 0L }?.let {
        FormattingUtils.formatDurationSecs(it)
    }

    val (pillLabel, pillContainer, pillBorder, pillContentColor) = when (acquireState) {
        RemoteAcquireUiState.Queuing -> listOf(
            "QUEUING…",
            colors.accentSurface,
            colors.accentText.copy(alpha = 0.45f),
            colors.accentText,
        )
        is RemoteAcquireUiState.Queued -> listOf(
            acquireState.stageLabel,
            colors.accentSurface,
            colors.accentText.copy(alpha = 0.45f),
            colors.accentText,
        )
        is RemoteAcquireUiState.NeedsChoice -> listOf(
            "PICK SOURCE",
            colors.goldSurface,
            colors.gold.copy(alpha = 0.55f),
            colors.gold,
        )
        is RemoteAcquireUiState.InLibrary -> listOf(
            "IN LIBRARY",
            colors.leafSurface,
            colors.leafText.copy(alpha = 0.45f),
            colors.leafText,
        )
        null -> listOf(
            "ACQUIRE",
            colors.surfaceHigh,
            colors.borderDefault,
            colors.textPrimary,
        )
    }

    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 60.dp)
                .clip(SoulbeetShapes.sm)
                .clickable(enabled = !isQueuing, onClick = onClick)
                .alpha(if (acquireState != null) 1f else 0.90f)
                .padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (trackNumber != null) {
                Text(
                    text = "$trackNumber",
                    style = type.monoSm,
                    color = colors.textMuted,
                    textAlign = TextAlign.End,
                    modifier = Modifier.width(24.dp),
                )
                Spacer(modifier = Modifier.width(10.dp))
            }

            if (showCoverArt) {
                RemoteArtwork(
                    imageUrl = match.coverUrl,
                    fallbackTitle = match.title,
                    size = 44.dp,
                    shape = SoulbeetShapes.xs,
                    preferMusicIcon = true,
                )
                Spacer(modifier = Modifier.width(12.dp))
            }

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = match.title,
                        style = type.body,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (isOfflineCached) {
                        OfflineDot()
                    }
                    if (variant != null) {
                        Surface(
                            color = colors.accentSurface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                        ) {
                            Text(
                                text = variant.uppercase(Locale.ROOT),
                                style = type.monoXs,
                                color = colors.accentText,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp),
                            )
                        }
                    }
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (durationText != null) {
                        Text(
                            text = durationText,
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }

            Spacer(modifier = Modifier.width(8.dp))

            Surface(
                onClick = onClick,
                enabled = !isQueuing,
                modifier = Modifier.height(32.dp),
                color = pillContainer as androidx.compose.ui.graphics.Color,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, pillBorder as androidx.compose.ui.graphics.Color),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    when (acquireState) {
                        RemoteAcquireUiState.Queuing -> {
                            CircularProgressIndicator(
                                modifier = Modifier.size(12.dp),
                                strokeWidth = 1.5.dp,
                                color = colors.accentText,
                            )
                        }
                        is RemoteAcquireUiState.Queued -> {
                            Icon(
                                imageVector = if (acquireState.isDownloading) {
                                    Icons.Filled.CloudDownload
                                } else {
                                    Icons.Filled.Schedule
                                },
                                contentDescription = acquireState.stageLabel,
                                tint = colors.accentText,
                                modifier = Modifier.size(14.dp),
                            )
                        }
                        is RemoteAcquireUiState.NeedsChoice -> {
                            Icon(
                                imageVector = Icons.Filled.Warning,
                                contentDescription = "Pick Source",
                                tint = colors.gold,
                                modifier = Modifier.size(14.dp),
                            )
                        }
                        is RemoteAcquireUiState.InLibrary -> {
                            Icon(
                                imageVector = Icons.Filled.PlayArrow,
                                contentDescription = "Stream from Library",
                                tint = colors.leafText,
                                modifier = Modifier.size(14.dp),
                            )
                        }
                        null -> {
                            Icon(
                                imageVector = Icons.Filled.CloudDownload,
                                contentDescription = "Acquire track",
                                tint = colors.leafText,
                                modifier = Modifier.size(14.dp),
                            )
                        }
                    }
                    Text(
                        text = pillLabel as String,
                        style = type.monoXs,
                        color = pillContentColor as androidx.compose.ui.graphics.Color,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
        if (isQueuing) {
            SeamLightBar(active = true)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RemoteAlbumDetailSheet(
    detail: RemoteAlbumDetailUi,
    state: AppUiState,
    onDismiss: () -> Unit,
    onBackToArtist: (() -> Unit)?,
    onOpenArtist: (FfiOnlineArtistMatch) -> Unit,
    onDownloadAlbum: () -> Unit,
    onAcquireTrack: (FfiOnlineTrackMatch) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val album = detail.album
    val metaLine = formatRemoteAlbumMeta(album)

    val resolvedArtistId = album.artistId?.trim()?.takeIf { it.isNotEmpty() }
        ?: detail.tracks.firstOrNull { !it.artistId.isNullOrBlank() }?.artistId?.trim()
    val canOpenArtist = detail.returnToArtist != null || resolvedArtistId != null || detail.album.artist.isNotBlank()

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (onBackToArtist != null && detail.returnToArtist != null) {
                Row(
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .clip(SoulbeetShapes.full)
                        .clickable(onClick = onBackToArtist)
                        .padding(end = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = "Back to artist",
                        tint = colors.leafText,
                        modifier = Modifier.size(18.dp),
                    )
                    Text(
                        text = "Back to ${detail.returnToArtist.name}",
                        style = type.bodySm,
                        color = colors.leafText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                RemoteArtwork(
                    imageUrl = album.coverUrl,
                    fallbackTitle = album.title,
                    size = 84.dp,
                    shape = SoulbeetShapes.md,
                    preferMusicIcon = true,
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = album.title,
                        style = type.titleMd,
                        color = colors.textPrimary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(
                        modifier = if (canOpenArtist) {
                            Modifier
                                .clip(SoulbeetShapes.xs)
                                .clickable {
                                    val backTarget = detail.returnToArtist
                                    val matchesBackTarget = backTarget != null && (
                                        (resolvedArtistId != null && backTarget.id == resolvedArtistId) ||
                                            (resolvedArtistId == null && (detail.album.artist.isBlank() || backTarget.name.equals(detail.album.artist.trim(), ignoreCase = true)))
                                        )
                                    if (matchesBackTarget && onBackToArtist != null) {
                                        onBackToArtist.invoke()
                                    } else if (resolvedArtistId != null) {
                                        onOpenArtist(
                                            FfiOnlineArtistMatch(
                                                id = resolvedArtistId,
                                                name = detail.album.artist,
                                                disambiguation = null,
                                                pictureUrl = null,
                                                fanCount = null,
                                                mbid = null,
                                                provider = detail.album.provider,
                                            ),
                                        )
                                    } else if (detail.album.artist.isNotBlank()) {
                                        onOpenArtist(
                                            FfiOnlineArtistMatch(
                                                id = "",
                                                name = detail.album.artist,
                                                disambiguation = null,
                                                pictureUrl = null,
                                                fanCount = null,
                                                mbid = null,
                                                provider = detail.album.provider,
                                            ),
                                        )
                                    }
                                }
                                .padding(vertical = 2.dp)
                        } else {
                            Modifier
                        },
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Text(
                            text = album.artist,
                            style = type.body,
                            color = if (canOpenArtist) colors.leafText else colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (canOpenArtist) {
                            Icon(
                                imageVector = Icons.Filled.ChevronRight,
                                contentDescription = "Open artist",
                                tint = colors.leafText,
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }
                    if (metaLine.isNotEmpty()) {
                        Text(
                            text = metaLine,
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }

            // Prominent Download Album CTA + status feedback
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(
                    onClick = onDownloadAlbum,
                    enabled = !detail.isDownloading,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                        disabledContainerColor = colors.leafSurface,
                        disabledContentColor = colors.leafText,
                    ),
                    shape = SoulbeetShapes.full,
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp),
                ) {
                    if (detail.isDownloading) {
                        CircularProgressIndicator(
                            color = colors.leafText,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text("Queuing Download...", style = type.body)
                    } else {
                        Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text("Download Album", style = type.body)
                    }
                }

                detail.downloadMessage?.let { msg ->
                    Surface(
                        color = if (detail.downloadIsError) colors.crimsonSurface else colors.leafSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(
                            1.dp,
                            if (detail.downloadIsError) {
                                colors.crimsonText.copy(alpha = 0.4f)
                            } else {
                                colors.leafText.copy(alpha = 0.4f)
                            },
                        ),
                    ) {
                        Text(
                            text = msg,
                            style = type.bodySm,
                            color = if (detail.downloadIsError) colors.crimsonText else colors.leafText,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                        )
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            when {
                detail.isLoading -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 24.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Text(
                            text = "Loading tracklist...",
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                detail.error != null -> {
                    Surface(
                        color = colors.crimsonSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                    ) {
                        Text(
                            text = detail.error,
                            style = type.bodySm,
                            color = colors.crimsonText,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                        )
                    }
                }

                detail.tracks.isEmpty() -> {
                    Text(
                        text = "No tracks listed for this release.",
                        style = type.bodySm,
                        color = colors.textMuted,
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                }

                else -> {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 380.dp),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        itemsIndexed(
                            detail.tracks,
                            key = { idx, tr -> "rad_${idx}_${acquireTrackKey(tr)}" },
                        ) { idx, track ->
                            val acqKey = acquireTrackKey(track)
                            RemoteTrackRow(
                                match = track,
                                acquireState = resolveRemoteRowAcquireState(state, track, acqKey),
                                isOfflineCached = state.isTrackOfflineCached(track, acqKey),
                                onClick = { onAcquireTrack(track) },
                                trackNumber = idx + 1,
                                showCoverArt = false,
                            )
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RemoteArtistDetailSheet(
    detail: RemoteArtistDetailUi,
    state: AppUiState,
    onDismiss: () -> Unit,
    onSelectDisambiguationArtist: (FfiOnlineArtistMatch) -> Unit,
    onAcquireTrack: (FfiOnlineTrackMatch) -> Unit,
    onOpenAlbum: (FfiOnlineAlbumMatch) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val artist = detail.detail?.artist ?: detail.artist
    val loaded = detail.detail
    val subtitle = listOfNotNull(
        artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() },
        formatFanCount(artist.fanCount),
    ).joinToString(" · ")
    val providerLabel = (loaded?.provider ?: artist.provider).trim()

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                RemoteArtwork(
                    imageUrl = artist.pictureUrl,
                    fallbackTitle = artist.name,
                    size = 72.dp,
                    shape = SoulbeetShapes.full,
                    preferMusicIcon = false,
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = artist.name,
                        style = type.titleMd,
                        color = colors.textPrimary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (subtitle.isNotEmpty()) {
                        Text(
                            text = subtitle,
                            style = type.bodySm,
                            color = colors.textSecondary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (providerLabel.isNotEmpty()) {
                        Surface(
                            color = colors.surfaceHigh,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = providerLabel.uppercase(Locale.ROOT),
                                style = type.monoXs,
                                color = colors.textMuted,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                            )
                        }
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            when {
                detail.isLoading -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 24.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Text(
                            text = "Loading artist catalog...",
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                detail.error != null -> {
                    Surface(
                        color = colors.crimsonSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                    ) {
                        Text(
                            text = detail.error,
                            style = type.bodySm,
                            color = colors.crimsonText,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                        )
                    }
                }

                loaded != null -> {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 500.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        if (loaded.others.isNotEmpty()) {
                            item(key = "artist_disambiguation") {
                                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text(
                                        text = "OTHER ARTISTS",
                                        style = type.monoXs,
                                        color = colors.textMuted,
                                    )
                                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        itemsIndexed(
                                            loaded.others,
                                            key = { idx, other -> "oth_${idx}_${other.id}" },
                                        ) { _, other ->
                                            val label = buildString {
                                                append(other.name)
                                                other.disambiguation?.trim()?.takeIf { it.isNotEmpty() }?.let { d ->
                                                    append(" (")
                                                    append(d)
                                                    append(")")
                                                }
                                            }
                                            OutlinedButton(
                                                onClick = { onSelectDisambiguationArtist(other) },
                                                shape = SoulbeetShapes.full,
                                                border = BorderStroke(1.dp, colors.borderDefault),
                                                modifier = Modifier.heightIn(min = 48.dp),
                                            ) {
                                                Text(
                                                    text = label,
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if (loaded.topTracks.isNotEmpty()) {
                            item(key = "artist_top_tracks_header") {
                                Text(
                                    text = "Top Tracks",
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                            }
                            itemsIndexed(
                                loaded.topTracks,
                                key = { idx, tr -> "att_${idx}_${acquireTrackKey(tr)}" },
                            ) { _, track ->
                                val acqKey = acquireTrackKey(track)
                                RemoteTrackRow(
                                    match = track,
                                    acquireState = resolveRemoteRowAcquireState(state, track, acqKey),
                                    isOfflineCached = state.isTrackOfflineCached(track, acqKey),
                                    onClick = { onAcquireTrack(track) },
                                )
                            }
                        }

                        if (loaded.albums.isNotEmpty()) {
                            item(key = "artist_albums_header") {
                                Text(
                                    text = "Discography",
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                            }
                            itemsIndexed(
                                loaded.albums,
                                key = { idx, al -> "aal_${idx}_${al.id}" },
                            ) { _, album ->
                                val albumMeta = formatRemoteAlbumMeta(album)
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 60.dp)
                                        .clip(SoulbeetShapes.sm)
                                        .clickable { onOpenAlbum(album) }
                                        .padding(horizontal = 4.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    RemoteArtwork(
                                        imageUrl = album.coverUrl,
                                        fallbackTitle = album.title,
                                        size = 48.dp,
                                        shape = SoulbeetShapes.xs,
                                        preferMusicIcon = true,
                                    )
                                    Spacer(modifier = Modifier.width(12.dp))
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(2.dp),
                                    ) {
                                        Text(
                                            text = album.title,
                                            style = type.body,
                                            color = colors.textPrimary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (albumMeta.isNotEmpty()) {
                                            Text(
                                                text = albumMeta,
                                                style = type.monoXs,
                                                color = colors.textMuted,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                    Icon(
                                        imageVector = Icons.Filled.ChevronRight,
                                        contentDescription = "Open album",
                                        tint = colors.textMuted,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        }

                        if (loaded.topTracks.isEmpty() && loaded.albums.isEmpty()) {
                            item(key = "artist_empty_catalog") {
                                Text(
                                    text = "No top tracks or discography releases available for this artist.",
                                    style = type.bodySm,
                                    color = colors.textMuted,
                                    modifier = Modifier.padding(vertical = 8.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

private data class MornyeProviderBadgeStyle(
    val container: Color,
    val border: Color,
    val content: Color,
)

@Composable
private fun mornyeProviderStyle(source: String): MornyeProviderBadgeStyle {
    val colors = LocalSoulbeetColors.current
    return when (source.trim().lowercase(Locale.ROOT)) {
        "spotify", "spotify-web", "spotify_web" -> MornyeProviderBadgeStyle(
            container = Color(0x241DB954),
            border = Color(0x6634D399),
            content = Color(0xFF6EE7B7),
        )
        "apple_music", "apple-music", "apple" -> MornyeProviderBadgeStyle(
            container = Color(0x24FB7185),
            border = Color(0x66FB7185),
            content = Color(0xFFFDA4AF),
        )
        "youtube_music", "youtube-music", "ytmusic-spotiflac", "yt_music", "ytmusic", "youtube" -> MornyeProviderBadgeStyle(
            container = Color(0x24F59E0B),
            border = Color(0x66FBBF24),
            content = Color(0xFFFCD34D),
        )
        "deezer", "deezer-web" -> MornyeProviderBadgeStyle(
            container = Color(0x24A855F7),
            border = Color(0x66C084FC),
            content = Color(0xFFD8B4FE),
        )
        "tidal", "tidal-web", "tidal_web" -> MornyeProviderBadgeStyle(
            container = Color(0x2406B6D4),
            border = Color(0x6622D3EE),
            content = Color(0xFF67E8F9),
        )
        "qobuz", "qobuz-web", "qobuz_web" -> MornyeProviderBadgeStyle(
            container = Color(0x240EA5E9),
            border = Color(0x6638BDF8),
            content = Color(0xFF7DD3FC),
        )
        else -> MornyeProviderBadgeStyle(
            container = colors.surfaceHigh,
            border = colors.borderDefault,
            content = colors.textSecondary,
        )
    }
}

@Composable
internal fun MornyeSourceBadge(
    source: String,
    modifier: Modifier = Modifier,
) {
    val type = LocalSoulbeetTypography.current
    val style = mornyeProviderStyle(source)
    val label = SoulbeetApiClient.mornyeSourceDisplayName(source)
    if (label.isBlank()) return
    Surface(
        color = style.container,
        shape = SoulbeetShapes.xs,
        border = BorderStroke(1.dp, style.border),
        modifier = modifier,
    ) {
        Text(
            text = label,
            style = type.monoXs,
            color = style.content,
            maxLines = 1,
            softWrap = false,
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
        )
    }
}

private fun MornyeSearchTrack.toFfiOnlineTrackMatch(): FfiOnlineTrackMatch = FfiOnlineTrackMatch(
    id = id,
    mbid = "",
    releaseMbid = null,
    title = title,
    artist = artist,
    artistId = null,
    album = album.orEmpty(),
    albumId = null,
    durationSecs = (durationSecs ?: 0L).coerceAtLeast(0L).toUInt(),
    year = null,
    coverUrl = coverUrl,
    variantLabel = null,
    provider = source,
)

private fun MornyeResolvedTrack.toFfiOnlineTrackMatch(): FfiOnlineTrackMatch = FfiOnlineTrackMatch(
    id = externalUrl ?: "$artist::$title::$index",
    mbid = "",
    releaseMbid = null,
    title = title,
    artist = artist,
    artistId = null,
    album = album.orEmpty(),
    albumId = null,
    durationSecs = (durationSecs ?: 0L).coerceAtLeast(0L).toUInt(),
    year = null,
    coverUrl = coverUrl,
    variantLabel = null,
    provider = "mornye",
)

@Composable
private fun MornyeSearchTrackRow(
    track: MornyeSearchTrack,
    acquireState: RemoteAcquireUiState?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isQueuing = acquireState is RemoteAcquireUiState.Queuing
    val subtitle = buildString {
        append(track.artist)
        track.album?.trim()?.takeIf { it.isNotEmpty() }?.let { alb ->
            append(" · ")
            append(alb)
        }
    }
    val durationText = track.durationSecs?.takeIf { it > 0L }?.let {
        FormattingUtils.formatDurationSecs(it)
    }

    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 60.dp)
                .clip(SoulbeetShapes.sm)
                .clickable(enabled = !isQueuing, onClick = onClick)
                .padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            RemoteArtwork(
                imageUrl = track.coverUrl,
                fallbackTitle = track.title,
                size = 44.dp,
                shape = SoulbeetShapes.xs,
                preferMusicIcon = true,
            )
            Spacer(modifier = Modifier.width(12.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = track.title,
                        style = type.body,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    MornyeSourceBadge(source = track.source)
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (durationText != null) {
                        Text(
                            text = durationText,
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
            Spacer(modifier = Modifier.width(8.dp))
            MornyeAcquirePill(
                acquireState = acquireState,
                onClick = onClick,
            )
        }
        if (isQueuing) {
            SeamLightBar(active = true)
        }
    }
}

@Composable
private fun MornyeAcquirePill(
    acquireState: RemoteAcquireUiState?,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isQueuing = acquireState is RemoteAcquireUiState.Queuing
    val pillLabel: String
    val pillContainer: Color
    val pillBorder: Color
    val pillContentColor: Color
    when (acquireState) {
        RemoteAcquireUiState.Queuing -> {
            pillLabel = "QUEUING…"
            pillContainer = colors.accentSurface
            pillBorder = colors.accentText.copy(alpha = 0.45f)
            pillContentColor = colors.accentText
        }
        is RemoteAcquireUiState.Queued -> {
            pillLabel = acquireState.stageLabel
            pillContainer = colors.accentSurface
            pillBorder = colors.accentText.copy(alpha = 0.45f)
            pillContentColor = colors.accentText
        }
        is RemoteAcquireUiState.NeedsChoice -> {
            pillLabel = "PICK SOURCE"
            pillContainer = colors.goldSurface
            pillBorder = colors.gold.copy(alpha = 0.55f)
            pillContentColor = colors.gold
        }
        is RemoteAcquireUiState.InLibrary -> {
            pillLabel = "IN LIBRARY"
            pillContainer = colors.leafSurface
            pillBorder = colors.leafText.copy(alpha = 0.45f)
            pillContentColor = colors.leafText
        }
        null -> {
            pillLabel = "ACQUIRE"
            pillContainer = colors.surfaceHigh
            pillBorder = colors.borderDefault
            pillContentColor = colors.textPrimary
        }
    }

    Surface(
        onClick = onClick,
        enabled = !isQueuing,
        modifier = Modifier.height(32.dp),
        color = pillContainer,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, pillBorder),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            when (acquireState) {
                RemoteAcquireUiState.Queuing -> CircularProgressIndicator(
                    modifier = Modifier.size(12.dp),
                    strokeWidth = 1.5.dp,
                    color = colors.accentText,
                )
                is RemoteAcquireUiState.Queued -> Icon(
                    imageVector = if (acquireState.isDownloading) {
                        Icons.Filled.CloudDownload
                    } else {
                        Icons.Filled.Schedule
                    },
                    contentDescription = acquireState.stageLabel,
                    tint = colors.accentText,
                    modifier = Modifier.size(14.dp),
                )
                is RemoteAcquireUiState.NeedsChoice -> Icon(
                    imageVector = Icons.Filled.Warning,
                    contentDescription = "Pick Source",
                    tint = colors.gold,
                    modifier = Modifier.size(14.dp),
                )
                is RemoteAcquireUiState.InLibrary -> Icon(
                    imageVector = Icons.Filled.PlayArrow,
                    contentDescription = "In Library",
                    tint = colors.leafText,
                    modifier = Modifier.size(14.dp),
                )
                null -> Icon(
                    imageVector = Icons.Filled.CloudDownload,
                    contentDescription = "Acquire track",
                    tint = colors.leafText,
                    modifier = Modifier.size(14.dp),
                )
            }
            Text(
                text = pillLabel,
                style = type.monoXs,
                color = pillContentColor,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun MornyeAlbumCard(
    album: MornyeSearchAlbum,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val year = formatReleaseYear(album.releaseDate)

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            RemoteArtwork(
                imageUrl = album.coverUrl,
                fallbackTitle = album.title,
                size = null,
                shape = SoulbeetShapes.sm,
                preferMusicIcon = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(1f),
            )
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    MornyeSourceBadge(source = album.source)
                    if (album.inLibrary) {
                        Surface(
                            color = colors.leafSurface,
                            shape = SoulbeetShapes.xs,
                            border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.4f)),
                        ) {
                            Text(
                                text = "IN LIB",
                                style = type.monoXs,
                                color = colors.leafText,
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp),
                            )
                        }
                    }
                }
                Text(
                    text = album.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = listOfNotNull(album.artist, year).joinToString(" · "),
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun MornyePlaylistCard(
    playlist: MornyeSearchPlaylist,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val countLabel = playlist.trackCount?.takeIf { it > 0 }?.let {
        if (it == 1) "1 track" else "$it tracks"
    }
    val meta = listOfNotNull(
        playlist.owner?.trim()?.takeIf { it.isNotEmpty() },
        countLabel,
    ).joinToString(" · ")

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            RemoteArtwork(
                imageUrl = playlist.coverUrl,
                fallbackTitle = playlist.title,
                size = null,
                shape = SoulbeetShapes.sm,
                preferMusicIcon = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(1f),
            )
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                MornyeSourceBadge(source = playlist.source)
                Text(
                    text = playlist.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (meta.isNotEmpty()) {
                    Text(
                        text = meta,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MornyeResolvePreviewSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    onOpenDownloadOptions: (MornyeResolveResponse) -> Unit,
    onAcquireTrack: (MornyeResolvedTrack) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val preview = state.mornyeResolvedPreview

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            when {
                state.isResolvingMornyeUrl && preview == null -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 28.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(22.dp),
                        )
                        Spacer(modifier = Modifier.width(12.dp))
                        Column {
                            Text(
                                text = state.mornyeResolveTitleHint ?: "Resolving link...",
                                style = type.body,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = "Fetching tracklist & matching your library",
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                }

                state.mornyeResolveError != null && preview == null -> {
                    Surface(
                        color = colors.crimsonSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                text = state.mornyeResolveError,
                                style = type.bodySm,
                                color = colors.crimsonText,
                            )
                            OutlinedButton(
                                onClick = onRetry,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.5f)),
                            ) {
                                Text("Retry", style = type.bodySm, color = colors.crimsonText)
                            }
                        }
                    }
                }

                preview != null -> {
                    val total = preview.tracks.size
                    val inLibraryCount = preview.tracks.count { it.inLibrary }
                    val missingCount = (total - inLibraryCount).coerceAtLeast(0)

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        RemoteArtwork(
                            imageUrl = preview.coverUrl,
                            fallbackTitle = preview.title,
                            size = 84.dp,
                            shape = SoulbeetShapes.md,
                            preferMusicIcon = true,
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                MornyeSourceBadge(source = preview.source)
                                Surface(
                                    color = colors.surfaceHigh,
                                    shape = SoulbeetShapes.xs,
                                    border = BorderStroke(1.dp, colors.borderSubtle),
                                ) {
                                    Text(
                                        text = preview.kind.uppercase(Locale.ROOT),
                                        style = type.monoXs,
                                        color = colors.textMuted,
                                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                    )
                                }
                            }
                            Text(
                                text = preview.title,
                                style = type.titleMd,
                                color = colors.textPrimary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = "$total ${if (total == 1) "track" else "tracks"} · $inLibraryCount in library · $missingCount missing",
                                style = type.monoXs,
                                color = colors.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }

                    Button(
                        onClick = { onOpenDownloadOptions(preview) },
                        enabled = total > 0,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.leafSolid,
                            contentColor = colors.leafInk,
                            disabledContainerColor = colors.leafSurface,
                            disabledContentColor = colors.leafText,
                        ),
                        shape = SoulbeetShapes.full,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text("Download All ($total)", style = type.body)
                    }

                    HorizontalDivider(color = colors.borderSubtle)

                    if (preview.tracks.isEmpty()) {
                        Text(
                            text = "No tracks were found in this link.",
                            style = type.bodySm,
                            color = colors.textMuted,
                            modifier = Modifier.padding(vertical = 12.dp),
                        )
                    } else {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 400.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            itemsIndexed(
                                preview.tracks,
                                key = { idx, tr -> "mrp_${idx}_${tr.index}_${tr.title}" },
                            ) { idx, track ->
                                val match = track.toFfiOnlineTrackMatch()
                                val acqKey = acquireTrackKey(match)
                                val liveAcquireState = resolveRemoteRowAcquireState(state, match, acqKey)
                                    ?: if (track.inLibrary) {
                                        RemoteAcquireUiState.InLibrary(track.matchedSongId.orEmpty())
                                    } else {
                                        null
                                    }
                                val durationText = track.durationSecs?.takeIf { it > 0L }?.let {
                                    FormattingUtils.formatDurationSecs(it)
                                }
                                val subtitle = buildString {
                                    append(track.artist)
                                    track.album?.trim()?.takeIf { it.isNotEmpty() }?.let { alb ->
                                        append(" · ")
                                        append(alb)
                                    }
                                }

                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 56.dp)
                                        .clip(SoulbeetShapes.sm)
                                        .clickable { onAcquireTrack(track) }
                                        .padding(horizontal = 6.dp, vertical = 8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "${idx + 1}",
                                        style = type.monoSm,
                                        color = colors.textMuted,
                                        textAlign = TextAlign.End,
                                        modifier = Modifier.width(24.dp),
                                    )
                                    Spacer(modifier = Modifier.width(10.dp))
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(2.dp),
                                    ) {
                                        Text(
                                            text = track.title,
                                            style = type.body,
                                            color = colors.textPrimary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Text(
                                                text = subtitle,
                                                style = type.bodySm,
                                                color = colors.textSecondary,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                                modifier = Modifier.weight(1f, fill = false),
                                            )
                                            if (durationText != null) {
                                                Text(
                                                    text = durationText,
                                                    style = type.monoXs,
                                                    color = colors.textMuted,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                )
                                            }
                                        }
                                    }
                                    Spacer(modifier = Modifier.width(8.dp))
                                    MornyeAcquirePill(
                                        acquireState = liveAcquireState,
                                        onClick = { onAcquireTrack(track) },
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MornyeDownloadOptionsSheet(
    options: MornyeDownloadOptionsUi,
    isSubmitting: Boolean,
    errorMessage: String?,
    onDismiss: () -> Unit,
    onConfirm: (
        backend: MornyeAcquireBackend,
        quality: MornyeAcquireQuality,
        createPlaylist: Boolean,
        playlistName: String?,
        skipInLibrary: Boolean,
    ) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    var selectedBackend by remember(options) { mutableStateOf(MornyeAcquireBackend.AUTO) }
    var selectedQuality by remember(options) { mutableStateOf(MornyeAcquireQuality.LOSSLESS) }
    var createPlaylist by remember(options) { mutableStateOf(options.defaultCreatePlaylist) }
    var playlistName by remember(options) { mutableStateOf(options.suggestedPlaylistName) }
    var skipInLibrary by remember(options) { mutableStateOf(true) }

    val totalCount = options.tracks.size
    val ownedCount = options.tracks.count { it.inLibrary }
    val effectiveCount = if (skipInLibrary) (totalCount - ownedCount).coerceAtLeast(0) else totalCount

    val backendOptions = remember {
        listOf(
            MornyeAcquireBackend.AUTO,
            MornyeAcquireBackend.YOUTUBE_MUSIC,
            MornyeAcquireBackend.SLSKD,
        )
    }

    ModalBottomSheet(
        onDismissRequest = { if (!isSubmitting) onDismiss() },
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "Download Options",
                    style = type.titleMd,
                    color = colors.textPrimary,
                )
                Text(
                    text = "${options.title} · $totalCount ${if (totalCount == 1) "track" else "tracks"}",
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            // Download From
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "DOWNLOAD FROM",
                    style = type.monoXs,
                    color = colors.textMuted,
                )
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    backendOptions.forEach { backend ->
                        val active = selectedBackend == backend
                        Surface(
                            onClick = {
                                if (!isSubmitting) {
                                    selectedBackend = backend
                                    if (backend == MornyeAcquireBackend.YOUTUBE_MUSIC) {
                                        selectedQuality = MornyeAcquireQuality.BEST
                                    }
                                }
                            },
                            color = if (active) colors.leafSurface else colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(
                                1.dp,
                                if (active) colors.leafSolid else colors.borderSubtle,
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 14.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = backend.label,
                                        style = type.body,
                                        color = if (active) colors.leafText else colors.textPrimary,
                                    )
                                    Text(
                                        text = backend.subtitle,
                                        style = type.bodySm,
                                        color = colors.textSecondary,
                                    )
                                }
                                if (active) {
                                    Icon(
                                        imageVector = Icons.Filled.Check,
                                        contentDescription = "Selected",
                                        tint = colors.leafText,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        }
                    }
                }
            }

            // Select Quality
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "SELECT QUALITY",
                    style = type.monoXs,
                    color = colors.textMuted,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    MornyeAcquireQuality.entries.forEach { quality ->
                        val disabledByYtm = selectedBackend == MornyeAcquireBackend.YOUTUBE_MUSIC &&
                            quality == MornyeAcquireQuality.LOSSLESS
                        val active = selectedQuality == quality && !disabledByYtm
                        Surface(
                            onClick = { if (!isSubmitting && !disabledByYtm) selectedQuality = quality },
                            enabled = !isSubmitting && !disabledByYtm,
                            color = when {
                                disabledByYtm -> colors.sunken
                                active -> colors.accentSurface
                                else -> colors.surface
                            },
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(
                                1.dp,
                                when {
                                    disabledByYtm -> colors.borderSubtle
                                    active -> colors.accentText.copy(alpha = 0.55f)
                                    else -> colors.borderSubtle
                                },
                            ),
                            modifier = Modifier
                                .weight(1f)
                                .alpha(if (disabledByYtm) 0.45f else 1f),
                        ) {
                            Column(
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text(
                                    text = quality.label,
                                    style = type.bodySm,
                                    color = if (active) colors.accentText else colors.textPrimary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = quality.subtitle,
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }

            // Skip already in library switch
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderSubtle),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                        Text(
                            text = "Skip already in library",
                            style = type.body,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = if (ownedCount > 0) {
                                "$ownedCount of $totalCount already in your library"
                            } else {
                                "Avoid re-downloading tracks you already own"
                            },
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                    Switch(
                        checked = skipInLibrary,
                        onCheckedChange = { if (!isSubmitting) skipInLibrary = it },
                        colors = SwitchDefaults.colors(
                            checkedThumbColor = colors.leafInk,
                            checkedTrackColor = colors.leafSolid,
                            uncheckedThumbColor = colors.textMuted,
                            uncheckedTrackColor = colors.surfaceHigh,
                        ),
                    )
                }
            }

            // Create Playlist in Library switch + name input
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderSubtle),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                            Text(
                                text = "Create Playlist in Library",
                                style = type.body,
                                color = colors.textPrimary,
                            )
                            Text(
                                text = "Creates or updates a playlist after import",
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                        Switch(
                            checked = createPlaylist,
                            onCheckedChange = { if (!isSubmitting) createPlaylist = it },
                            colors = SwitchDefaults.colors(
                                checkedThumbColor = colors.leafInk,
                                checkedTrackColor = colors.leafSolid,
                                uncheckedThumbColor = colors.textMuted,
                                uncheckedTrackColor = colors.surfaceHigh,
                            ),
                        )
                    }
                    if (createPlaylist) {
                        OutlinedTextField(
                            value = playlistName,
                            onValueChange = { playlistName = it },
                            enabled = !isSubmitting,
                            singleLine = true,
                            placeholder = {
                                Text("Playlist name", style = type.bodySm, color = colors.textMuted)
                            },
                            shape = SoulbeetShapes.sm,
                            colors = OutlinedTextFieldDefaults.colors(
                                focusedBorderColor = colors.leafSolid,
                                unfocusedBorderColor = colors.borderDefault,
                                focusedContainerColor = colors.sunken,
                                unfocusedContainerColor = colors.sunken,
                                focusedTextColor = colors.textPrimary,
                                unfocusedTextColor = colors.textPrimary,
                                cursorColor = colors.leafSolid,
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }

            if (!errorMessage.isNullOrBlank()) {
                Surface(
                    color = colors.crimsonSurface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                ) {
                    Text(
                        text = errorMessage,
                        style = type.bodySm,
                        color = colors.crimsonText,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = onDismiss,
                    enabled = !isSubmitting,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp),
                ) {
                    Text("Cancel", style = type.body, color = colors.textSecondary)
                }

                Button(
                    onClick = {
                        onConfirm(
                            selectedBackend,
                            selectedQuality,
                            createPlaylist,
                            playlistName,
                            skipInLibrary,
                        )
                    },
                    enabled = !isSubmitting && (effectiveCount > 0 || createPlaylist),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                        disabledContainerColor = colors.leafSurface,
                        disabledContentColor = colors.leafText,
                    ),
                    shape = SoulbeetShapes.full,
                    modifier = Modifier
                        .weight(1.6f)
                        .heightIn(min = 48.dp),
                ) {
                    if (isSubmitting) {
                        CircularProgressIndicator(
                            color = colors.leafText,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text("Queueing...", style = type.body)
                    } else {
                        Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        val label = when (effectiveCount) {
                            0 -> "Create Playlist"
                            1 -> "Queue 1 Track"
                            else -> "Queue $effectiveCount Tracks"
                        }
                        Text(label, style = type.body)
                    }
                }
            }
        }
    }
}
