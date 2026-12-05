package org.soulbeet.app.data

import org.json.JSONArray
import org.json.JSONObject

enum class JamRole(val wireValue: String) {
    HOST("host"),
    GUEST("guest"),
    ;

    companion object {
        fun fromWire(raw: String?): JamRole = when (raw?.trim()?.lowercase()) {
            "host" -> HOST
            else -> GUEST
        }
    }
}

data class JamMemberUi(
    val userId: String,
    val username: String,
    val role: JamRole,
    val listeningLocally: Boolean,
)

data class JamQueueItemInputUi(
    val songId: String,
    val title: String,
    val artist: String,
    val album: String = "",
    val durationSecs: Long? = null,
    val coverArtUrl: String? = null,
) {
    fun toJsonObject(): JSONObject = JSONObject().apply {
        put("song_id", songId)
        put("title", title)
        put("artist", artist)
        put("album", album)
        if (durationSecs != null && durationSecs > 0L) {
            put("duration_secs", durationSecs)
        }
        if (!coverArtUrl.isNullOrBlank()) {
            put("cover_art_url", coverArtUrl)
        }
    }
}

data class JamQueueItemUi(
    val id: String,
    val songId: String,
    val title: String,
    val artist: String,
    val album: String = "",
    val durationSecs: Long? = null,
    val coverArtUrl: String? = null,
    val addedByUserId: String,
    val addedByUsername: String,
)

data class JamPlaybackStateUi(
    val currentIndex: Int = 0,
    val isPlaying: Boolean = false,
    val positionMs: Long = 0L,
    val serverTimeMs: Long = 0L,
)

data class JamSummaryUi(
    val roomId: String,
    val code: String,
    val hostUsername: String,
    val memberCount: Int,
    val currentTrackTitle: String?,
    val currentTrackArtist: String?,
    val isPublic: Boolean,
)

data class JamRoomUi(
    val roomId: String,
    val code: String,
    val hostUserId: String,
    val isPublic: Boolean,
    val guestsCanControl: Boolean,
    val members: List<JamMemberUi>,
    val queue: List<JamQueueItemUi>,
    val playback: JamPlaybackStateUi,
) {
    fun memberForUsername(username: String): JamMemberUi? {
        val clean = username.trim()
        if (clean.isEmpty()) return null
        return members.firstOrNull { it.username.equals(clean, ignoreCase = true) }
    }

    fun isHost(username: String): Boolean {
        val member = memberForUsername(username) ?: return false
        return member.role == JamRole.HOST || member.userId == hostUserId
    }

    fun canControlPlayback(username: String): Boolean =
        isHost(username) || guestsCanControl

    val currentQueueItem: JamQueueItemUi?
        get() = queue.getOrNull(playback.currentIndex)
}

sealed interface JamPlaybackAction {
    data object Play : JamPlaybackAction
    data object Pause : JamPlaybackAction
    data object TogglePlay : JamPlaybackAction
    data object Next : JamPlaybackAction
    data object Previous : JamPlaybackAction
    data class Seek(val positionMs: Long) : JamPlaybackAction
    data class JumpTo(val index: Int) : JamPlaybackAction

    fun toJsonObject(): JSONObject = JSONObject().apply {
        when (this@JamPlaybackAction) {
            Play -> put("type", "play")
            Pause -> put("type", "pause")
            TogglePlay -> put("type", "toggle_play")
            Next -> put("type", "next")
            Previous -> put("type", "previous")
            is Seek -> {
                put("type", "seek")
                put("position_ms", positionMs.coerceAtLeast(0L))
            }
            is JumpTo -> {
                put("type", "jump_to")
                put("index", index.coerceAtLeast(0))
            }
        }
    }
}

sealed interface JamClientMessage {
    data class Ping(val clientTsMs: Long) : JamClientMessage
    data class QueueAdd(val item: JamQueueItemInputUi) : JamClientMessage
    data class QueueRemove(val itemId: String) : JamClientMessage
    data class QueueReorder(val fromIndex: Int, val toIndex: Int) : JamClientMessage
    data class PlaybackControl(val action: JamPlaybackAction) : JamClientMessage
    data class HostStateSync(
        val currentIndex: Int,
        val isPlaying: Boolean,
        val positionMs: Long,
    ) : JamClientMessage

    data class SetListeningLocally(val enabled: Boolean) : JamClientMessage
    data class SetGuestsCanControl(val enabled: Boolean) : JamClientMessage

    fun toJson(): String = JSONObject().apply {
        when (this@JamClientMessage) {
            is Ping -> {
                put("type", "ping")
                put("client_ts_ms", clientTsMs)
            }
            is QueueAdd -> {
                put("type", "queue_add")
                put("item", item.toJsonObject())
            }
            is QueueRemove -> {
                put("type", "queue_remove")
                put("item_id", itemId)
            }
            is QueueReorder -> {
                put("type", "queue_reorder")
                put("from_index", fromIndex.coerceAtLeast(0))
                put("to_index", toIndex.coerceAtLeast(0))
            }
            is PlaybackControl -> {
                put("type", "playback_control")
                put("action", action.toJsonObject())
            }
            is HostStateSync -> {
                put("type", "host_state_sync")
                put("current_index", currentIndex.coerceAtLeast(0))
                put("is_playing", isPlaying)
                put("position_ms", positionMs.coerceAtLeast(0L))
            }
            is SetListeningLocally -> {
                put("type", "set_listening_locally")
                put("enabled", enabled)
            }
            is SetGuestsCanControl -> {
                put("type", "set_guests_can_control")
                put("enabled", enabled)
            }
        }
    }.toString()
}

sealed interface JamServerEvent {
    data class Pong(val clientTsMs: Long, val serverTsMs: Long) : JamServerEvent
    data class RoomSnapshot(val room: JamRoomUi) : JamServerEvent
    data class MemberJoined(val member: JamMemberUi) : JamServerEvent
    data class MemberLeft(val userId: String) : JamServerEvent
    data class QueueUpdated(val queue: List<JamQueueItemUi>) : JamServerEvent
    data class PlaybackUpdated(val playback: JamPlaybackStateUi) : JamServerEvent
    data class RoomClosed(val reason: String) : JamServerEvent
    data class Error(val message: String) : JamServerEvent

    companion object {
        fun parse(text: String): JamServerEvent? {
            val obj = runCatching { JSONObject(text) }.getOrNull() ?: return null
            return when (obj.optNonNullString("type")) {
                "pong" -> Pong(
                    clientTsMs = obj.optLong("client_ts_ms", 0L),
                    serverTsMs = obj.optLong("server_ts_ms", 0L),
                )
                "room_snapshot" -> RoomSnapshot(JamJsonParser.parseRoomSnapshot(obj))
                "member_joined" -> MemberJoined(JamJsonParser.parseMember(obj))
                "member_left" -> MemberLeft(userId = obj.optNonNullString("user_id").orEmpty())
                "queue_updated" -> QueueUpdated(
                    queue = JamJsonParser.parseQueue(obj.optJSONArray("queue")),
                )
                "playback_updated" -> PlaybackUpdated(JamJsonParser.parsePlaybackState(obj))
                "room_closed" -> RoomClosed(
                    reason = obj.optNonNullString("reason") ?: "Jam closed",
                )
                "error" -> Error(
                    message = obj.optNonNullString("message") ?: "Jam error",
                )
                else -> null
            }
        }
    }
}

interface JamWsListener {
    fun onOpen() {}
    fun onEvent(event: JamServerEvent)
    fun onFailure(error: Throwable, httpStatus: Int? = null)
    fun onClosed(code: Int, reason: String)
}

internal object JamJsonParser {
    fun parseSummary(obj: JSONObject): JamSummaryUi = JamSummaryUi(
        roomId = obj.optNonNullString("room_id").orEmpty(),
        code = obj.optNonNullString("code").orEmpty(),
        hostUsername = obj.optNonNullString("host_username").orEmpty(),
        memberCount = obj.optInt("member_count", 0).coerceAtLeast(0),
        currentTrackTitle = obj.optNonNullString("current_track_title"),
        currentTrackArtist = obj.optNonNullString("current_track_artist"),
        isPublic = obj.optBoolean("is_public", true),
    )

    fun parseMember(obj: JSONObject): JamMemberUi = JamMemberUi(
        userId = obj.optNonNullString("user_id").orEmpty(),
        username = obj.optNonNullString("username").orEmpty(),
        role = JamRole.fromWire(obj.optNonNullString("role")),
        listeningLocally = obj.optBoolean("listening_locally", false),
    )

    fun parseQueueItem(obj: JSONObject): JamQueueItemUi = JamQueueItemUi(
        id = obj.optNonNullString("id").orEmpty(),
        songId = obj.optNonNullString("song_id").orEmpty(),
        title = obj.optNonNullString("title").orEmpty(),
        artist = obj.optNonNullString("artist").orEmpty(),
        album = obj.optNonNullString("album").orEmpty(),
        durationSecs = if (obj.has("duration_secs") && !obj.isNull("duration_secs")) {
            obj.optLong("duration_secs").takeIf { it > 0L }
        } else {
            null
        },
        coverArtUrl = obj.optNonNullString("cover_art_url"),
        addedByUserId = obj.optNonNullString("added_by_user_id").orEmpty(),
        addedByUsername = obj.optNonNullString("added_by_username").orEmpty(),
    )

    fun parseQueue(arr: JSONArray?): List<JamQueueItemUi> {
        if (arr == null) return emptyList()
        return buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                add(parseQueueItem(item))
            }
        }
    }

    fun parsePlaybackState(obj: JSONObject): JamPlaybackStateUi = JamPlaybackStateUi(
        currentIndex = obj.optInt("current_index", 0).coerceAtLeast(0),
        isPlaying = obj.optBoolean("is_playing", false),
        positionMs = obj.optLong("position_ms", 0L).coerceAtLeast(0L),
        serverTimeMs = obj.optLong("server_time_ms", 0L),
    )

    fun parseRoomSnapshot(obj: JSONObject): JamRoomUi {
        val membersArr = obj.optJSONArray("members")
        val members = if (membersArr != null) {
            buildList(membersArr.length()) {
                for (i in 0 until membersArr.length()) {
                    val m = membersArr.optJSONObject(i) ?: continue
                    add(parseMember(m))
                }
            }
        } else {
            emptyList()
        }
        val playbackObj = obj.optJSONObject("playback") ?: JSONObject()
        return JamRoomUi(
            roomId = obj.optNonNullString("room_id").orEmpty(),
            code = obj.optNonNullString("code").orEmpty(),
            hostUserId = obj.optNonNullString("host_user_id").orEmpty(),
            isPublic = obj.optBoolean("is_public", true),
            guestsCanControl = obj.optBoolean("guests_can_control", true),
            members = members,
            queue = parseQueue(obj.optJSONArray("queue")),
            playback = parsePlaybackState(playbackObj),
        )
    }
}
