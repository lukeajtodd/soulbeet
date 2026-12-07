package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.emptyLibrarySearchMessage
import org.soulbeet.app.data.filterLibraryAlbums
import org.soulbeet.app.data.filterLibraryArtists
import org.soulbeet.app.data.filterLibraryPlaylists
import org.soulbeet.app.data.librarySearchPlaceholder
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiPlaylist

class LibraryFilterTest {

    private fun playlist(id: String, name: String, kind: String = "user"): FfiPlaylist = FfiPlaylist(
        id = id,
        name = name,
        comment = null,
        owner = "alice",
        songCount = 8L,
        durationSecs = 1200L,
        coverArtId = null,
        isSmart = kind != "user",
        kind = kind,
        slug = null,
        changedAt = null,
        updatedAt = 0L,
    )

    private fun album(id: String, name: String, artistName: String): FfiAlbum = FfiAlbum(
        id = id,
        name = name,
        artistId = "ar-$id",
        artistName = artistName,
        year = 2024L,
        genre = "Electronic",
        songCount = 10L,
        durationSecs = 2400L,
        coverArtId = null,
        starred = false,
        createdAt = null,
        updatedAt = 0L,
    )

    private fun artist(id: String, name: String): FfiArtist = FfiArtist(
        id = id,
        name = name,
        albumCount = 3L,
        coverArtId = null,
        starred = false,
        musicbrainzId = null,
        updatedAt = 0L,
    )

    @Test
    fun filterPlaylistsMatchesCaseInsensitiveNameAndTrimsWhitespace() {
        val list = listOf(
            playlist("p1", "Late Night Synth"),
            playlist("p2", "Morning Coffee"),
            playlist("p3", "Winter Mix", kind = "seasonal"),
        )
        assertEquals(list, filterLibraryPlaylists(list, ""))
        assertEquals(list, filterLibraryPlaylists(list, "   "))
        assertEquals(listOf(list[0]), filterLibraryPlaylists(list, "  synth "))
        assertEquals(listOf(list[2]), filterLibraryPlaylists(list, "WINTER"))
        assertTrue(filterLibraryPlaylists(list, "metal").isEmpty())
    }

    @Test
    fun filterAlbumsMatchesAlbumNameOrArtistName() {
        val list = listOf(
            album("al1", "Discovery", "Daft Punk"),
            album("al2", "In Rainbows", "Radiohead"),
            album("al3", "Homework", "Daft Punk"),
        )
        assertEquals(list, filterLibraryAlbums(list, ""))
        assertEquals(listOf(list[1]), filterLibraryAlbums(list, "rainbows"))
        assertEquals(listOf(list[0], list[2]), filterLibraryAlbums(list, "  daft punk "))
        assertEquals(listOf(list[0]), filterLibraryAlbums(list, "DISC"))
        assertTrue(filterLibraryAlbums(list, "boards of canada").isEmpty())
    }

    @Test
    fun filterArtistsMatchesArtistNameCaseInsensitive() {
        val list = listOf(
            artist("ar1", "Boards of Canada"),
            artist("ar2", "Aphex Twin"),
            artist("ar3", "M83"),
        )
        assertEquals(list, filterLibraryArtists(list, ""))
        assertEquals(listOf(list[0]), filterLibraryArtists(list, "CANADA"))
        assertEquals(listOf(list[1]), filterLibraryArtists(list, "  aphex "))
        assertTrue(filterLibraryArtists(list, "burial").isEmpty())
    }

    @Test
    fun contextualPlaceholdersAndEmptyMessagesMatchAllCategories() {
        assertEquals("Search tracks…", librarySearchPlaceholder(LibraryCategory.TRACKS))
        assertEquals("Search albums…", librarySearchPlaceholder(LibraryCategory.ALBUMS))
        assertEquals("Search artists…", librarySearchPlaceholder(LibraryCategory.ARTISTS))
        assertEquals("Search playlists…", librarySearchPlaceholder(LibraryCategory.PLAYLISTS))

        assertEquals(
            "No albums matching \"daft\"",
            emptyLibrarySearchMessage(LibraryCategory.ALBUMS, "  daft "),
        )
        assertEquals(
            "No artists matching \"twin\"",
            emptyLibrarySearchMessage(LibraryCategory.ARTISTS, "twin"),
        )
        assertEquals(
            "No playlists matching \"chill\"",
            emptyLibrarySearchMessage(LibraryCategory.PLAYLISTS, "chill"),
        )
        assertEquals(
            "No tracks matching \"ambient\"",
            emptyLibrarySearchMessage(LibraryCategory.TRACKS, "ambient"),
        )
    }

    @Test
    fun appUiStateResolvesPerCategoryLibraryQuery() {
        val state = AppUiState(
            libraryPlaylistQuery = "synth",
            libraryTrackQuery = "ambient",
            libraryArtistQuery = "daft",
            libraryAlbumQuery = "discovery",
        )
        assertEquals("synth", state.libraryQueryFor(LibraryCategory.PLAYLISTS))
        assertEquals("ambient", state.libraryQueryFor(LibraryCategory.TRACKS))
        assertEquals("daft", state.libraryQueryFor(LibraryCategory.ARTISTS))
        assertEquals("discovery", state.libraryQueryFor(LibraryCategory.ALBUMS))
        assertEquals("", state.libraryQueryFor(LibraryCategory.STARRED))
    }
}
