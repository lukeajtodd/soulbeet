package org.soulbeet.app.data

import org.soulbeet.app.LibraryCategory
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiPlaylist

fun filterLibraryPlaylists(playlists: List<FfiPlaylist>, query: String): List<FfiPlaylist> {
    val q = query.trim()
    if (q.isEmpty()) return playlists
    return playlists.filter { it.name.contains(q, ignoreCase = true) }
}

fun filterLibraryAlbums(albums: List<FfiAlbum>, query: String): List<FfiAlbum> {
    val q = query.trim()
    if (q.isEmpty()) return albums
    return albums.filter {
        it.name.contains(q, ignoreCase = true) || it.artistName.contains(q, ignoreCase = true)
    }
}

fun filterLibraryArtists(artists: List<FfiArtist>, query: String): List<FfiArtist> {
    val q = query.trim()
    if (q.isEmpty()) return artists
    return artists.filter { it.name.contains(q, ignoreCase = true) }
}

fun librarySearchPlaceholder(category: LibraryCategory): String = when (category) {
    LibraryCategory.TRACKS -> "Search tracks…"
    LibraryCategory.ALBUMS -> "Search albums…"
    LibraryCategory.ARTISTS -> "Search artists…"
    LibraryCategory.PLAYLISTS -> "Search playlists…"
    else -> "Search…"
}

fun emptyLibrarySearchMessage(category: LibraryCategory, query: String): String {
    val q = query.trim()
    return when (category) {
        LibraryCategory.PLAYLISTS -> "No playlists matching \"$q\""
        LibraryCategory.ALBUMS -> "No albums matching \"$q\""
        LibraryCategory.ARTISTS -> "No artists matching \"$q\""
        LibraryCategory.TRACKS -> "No tracks matching \"$q\""
        else -> "No items matching \"$q\""
    }
}
