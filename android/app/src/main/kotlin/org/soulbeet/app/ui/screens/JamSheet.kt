package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ExitToApp
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.Headphones
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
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
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.JamPlaybackAction
import org.soulbeet.app.data.JamQueueItemUi
import org.soulbeet.app.data.JamRole
import org.soulbeet.app.data.JamRoomUi
import org.soulbeet.app.data.JamSummaryUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.SheetNoticeBanner

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun JamSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onRefreshActiveJams: () -> Unit,
    onCreateJam: (isPublic: Boolean, guestsCanControl: Boolean) -> Unit,
    onJoinJam: (code: String) -> Unit,
    onLeaveJam: () -> Unit,
    onEndJam: () -> Unit,
    onToggleListenLocally: (Boolean) -> Unit,
    onToggleGuestsCanControl: (Boolean) -> Unit,
    onQueueCurrentTrack: () -> Unit,
    onRemoveQueueItem: (itemId: String) -> Unit,
    onPlaybackAction: (JamPlaybackAction) -> Unit,
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val room = state.jamRoom

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 32.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Groups,
                            contentDescription = null,
                            tint = colors.leafText,
                            modifier = Modifier.size(24.dp),
                        )
                        Column {
                            Text(
                                text = if (room == null) "Soulbeet Jams" else "Live Jam",
                                style = type.titleLg,
                                color = colors.textPrimary,
                            )
                            Text(
                                text = if (room == null) {
                                    "Listen together with your household"
                                } else {
                                    "${room.members.size} member${if (room.members.size == 1) "" else "s"} connected"
                                },
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    if (room == null) {
                        IconButton(
                            onClick = onRefreshActiveJams,
                            enabled = !state.jamLoading,
                            modifier = Modifier.size(44.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Refresh,
                                contentDescription = "Refresh active Jams",
                                tint = colors.textSecondary,
                            )
                        }
                    }
                }

                state.jamError?.takeIf { it.isNotBlank() }?.let { errMsg ->
                    Surface(
                        color = colors.crimsonSurface,
                        shape = SoulbeetShapes.sm,
                        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = errMsg,
                            style = type.bodySm,
                            color = colors.crimsonText,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        )
                    }
                }

                if (room == null) {
                    JamLobbyContent(
                        state = state,
                        onCreateJam = onCreateJam,
                        onJoinJam = onJoinJam,
                    )
                } else {
                    JamActiveRoomContent(
                        state = state,
                        room = room,
                        onLeaveJam = onLeaveJam,
                        onEndJam = onEndJam,
                        onToggleListenLocally = onToggleListenLocally,
                        onToggleGuestsCanControl = onToggleGuestsCanControl,
                        onQueueCurrentTrack = onQueueCurrentTrack,
                        onRemoveQueueItem = onRemoveQueueItem,
                        onPlaybackAction = onPlaybackAction,
                    )
                }
            }

            SheetNoticeBanner(
                notice = notice,
                onDismiss = onDismissNotice,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
    }
}

@Composable
private fun JamLobbyContent(
    state: AppUiState,
    onCreateJam: (isPublic: Boolean, guestsCanControl: Boolean) -> Unit,
    onJoinJam: (code: String) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var joinCode by remember { mutableStateOf("") }
    var isPublic by remember { mutableStateOf(true) }
    var guestsCanControl by remember { mutableStateOf(true) }
    val isOnline = state.config.isConfigured && !state.config.offlineOnly

    // 1. Start a Jam card
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = "Start a Jam",
                style = type.titleMd,
                color = colors.textPrimary,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Visible to household",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
                Switch(
                    checked = isPublic,
                    onCheckedChange = { isPublic = it },
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = colors.leafInk,
                        checkedTrackColor = colors.leafSolid,
                        uncheckedThumbColor = colors.textMuted,
                        uncheckedTrackColor = colors.surfaceHigh,
                    ),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Guests can control playback",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
                Switch(
                    checked = guestsCanControl,
                    onCheckedChange = { guestsCanControl = it },
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = colors.leafInk,
                        checkedTrackColor = colors.leafSolid,
                        uncheckedThumbColor = colors.textMuted,
                        uncheckedTrackColor = colors.surfaceHigh,
                    ),
                )
            }
            Button(
                onClick = { onCreateJam(isPublic, guestsCanControl) },
                enabled = isOnline && !state.jamLoading,
                shape = SoulbeetShapes.full,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                    disabledContainerColor = colors.leafSurface,
                    disabledContentColor = colors.leafText,
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp),
            ) {
                if (state.jamLoading) {
                    CircularProgressIndicator(
                        color = colors.leafInk,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(18.dp),
                    )
                } else {
                    Text(
                        text = if (isOnline) "Start Jam" else "Go Online to Start Jam",
                        style = type.body,
                    )
                }
            }
        }
    }

    // 2. Join by 6-char Code
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = "Join by Code",
                style = type.titleMd,
                color = colors.textPrimary,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    value = joinCode,
                    onValueChange = { raw ->
                        joinCode = raw.uppercase().filter { it.isLetterOrDigit() }.take(6)
                    },
                    placeholder = {
                        Text("6-CHAR CODE", style = type.monoSm, color = colors.textMuted)
                    },
                    singleLine = true,
                    textStyle = type.monoSm.copy(color = colors.textPrimary),
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.Characters,
                        imeAction = ImeAction.Go,
                    ),
                    keyboardActions = KeyboardActions(
                        onGo = {
                            if (joinCode.length >= 4 && isOnline && !state.jamLoading) {
                                onJoinJam(joinCode)
                            }
                        },
                    ),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = colors.leafSolid,
                        unfocusedBorderColor = colors.borderDefault,
                        focusedTextColor = colors.textPrimary,
                        unfocusedTextColor = colors.textPrimary,
                        cursorColor = colors.leafSolid,
                    ),
                    modifier = Modifier.weight(1f),
                )
                Button(
                    onClick = { onJoinJam(joinCode) },
                    enabled = isOnline && !state.jamLoading && joinCode.isNotBlank(),
                    shape = SoulbeetShapes.full,
                    contentPadding = PaddingValues(horizontal = 18.dp, vertical = 12.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.accentSolid,
                        contentColor = colors.textPrimary,
                    ),
                    modifier = Modifier.heightIn(min = 52.dp),
                ) {
                    Text("Join", style = type.body)
                }
            }
        }
    }

    // 3. Active Household Jams
    Text(
        text = "ACTIVE HOUSEHOLD JAMS",
        style = type.monoXs,
        color = colors.textMuted,
    )
    if (state.activeJams.isEmpty()) {
        Surface(
            color = colors.surface,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = if (isOnline) {
                    "No active household Jams right now. Start one above!"
                } else {
                    "Offline mode is active."
                },
                style = type.bodySm,
                color = colors.textSecondary,
                modifier = Modifier.padding(16.dp),
            )
        }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            state.activeJams.forEach { summary ->
                ActiveJamSummaryCard(
                    summary = summary,
                    enabled = isOnline && !state.jamLoading,
                    onJoin = { onJoinJam(summary.code) },
                )
            }
        }
    }
}

@Composable
private fun ActiveJamSummaryCard(
    summary: JamSummaryUi,
    enabled: Boolean,
    onJoin: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "${summary.hostUsername}'s Jam",
                        style = type.body,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Surface(
                        color = colors.leafSurface,
                        shape = SoulbeetShapes.full,
                    ) {
                        Text(
                            text = summary.code,
                            style = type.monoXs,
                            color = colors.leafText,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                        )
                    }
                }
                val subtitle = buildString {
                    append("${summary.memberCount} listening")
                    val title = summary.currentTrackTitle?.takeIf { it.isNotBlank() }
                    if (title != null) {
                        append(" · ")
                        append(title)
                        summary.currentTrackArtist?.takeIf { it.isNotBlank() }?.let {
                            append(" — ")
                            append(it)
                        }
                    }
                }
                Text(
                    text = subtitle,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Button(
                onClick = onJoin,
                enabled = enabled,
                shape = SoulbeetShapes.full,
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                ),
                modifier = Modifier.heightIn(min = 40.dp),
            ) {
                Text("Join", style = type.bodySm)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun JamActiveRoomContent(
    state: AppUiState,
    room: JamRoomUi,
    onLeaveJam: () -> Unit,
    onEndJam: () -> Unit,
    onToggleListenLocally: (Boolean) -> Unit,
    onToggleGuestsCanControl: (Boolean) -> Unit,
    onQueueCurrentTrack: () -> Unit,
    onRemoveQueueItem: (itemId: String) -> Unit,
    onPlaybackAction: (JamPlaybackAction) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val myUsername = state.config.username
    val isHost = room.isHost(myUsername)
    val myUserId = room.memberForUsername(myUsername)?.userId
    val canControl = room.canControlPlayback(myUsername)
    val currentItem = room.currentQueueItem

    // Room Code & Role Card
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.leafSolid.copy(alpha = 0.4f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "JOIN CODE",
                    style = type.monoXs,
                    color = colors.textMuted,
                )
                Text(
                    text = room.code,
                    style = type.titleLg,
                    color = colors.leafText,
                )
            }
            Surface(
                color = if (isHost) colors.leafSurface else colors.accentSurface,
                shape = SoulbeetShapes.full,
                border = BorderStroke(
                    1.dp,
                    if (isHost) colors.leafSolid.copy(alpha = 0.45f) else colors.accentText.copy(alpha = 0.45f),
                ),
            ) {
                Text(
                    text = if (isHost) "HOST" else "GUEST",
                    style = type.monoXs,
                    color = if (isHost) colors.leafText else colors.accentText,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
        }
    }

    // Members
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = "MEMBERS (${room.members.size})",
            style = type.monoXs,
            color = colors.textMuted,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            room.members.forEach { member ->
                val memberIsHost = member.role == JamRole.HOST
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(
                        1.dp,
                        if (memberIsHost) colors.leafSolid.copy(alpha = 0.4f) else colors.borderSubtle,
                    ),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(7.dp)
                                .clip(CircleShape)
                                .background(
                                    if (memberIsHost || member.listeningLocally) colors.leafGlow else colors.textMuted,
                                ),
                        )
                        Text(
                            text = if (memberIsHost) "${member.username} · Host" else member.username,
                            style = type.bodySm,
                            color = colors.textPrimary,
                        )
                    }
                }
            }
        }
    }

    HorizontalDivider(color = colors.borderSubtle)

    // Mode Toggles (Listen Together for guests, Guests Can Control for host)
    if (!isHost) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 52.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                modifier = Modifier.weight(1f),
            ) {
                Icon(
                    imageVector = Icons.Filled.Headphones,
                    contentDescription = null,
                    tint = if (state.jamListeningLocally) colors.leafText else colors.textSecondary,
                )
                Column {
                    Text(
                        text = "Listen on my device",
                        style = type.body,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = if (state.jamListeningLocally) {
                            "Synced audio playing on this phone"
                        } else {
                            "Party mode: audio plays on host speaker"
                        },
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            }
            Switch(
                checked = state.jamListeningLocally,
                onCheckedChange = onToggleListenLocally,
                colors = SwitchDefaults.colors(
                    checkedThumbColor = colors.leafInk,
                    checkedTrackColor = colors.leafSolid,
                    uncheckedThumbColor = colors.textMuted,
                    uncheckedTrackColor = colors.surface,
                ),
            )
        }
    } else {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 52.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "Guests can control playback",
                    style = type.body,
                    color = colors.textPrimary,
                )
                Text(
                    text = "Allow guests to play, pause, skip, and seek",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
            Switch(
                checked = room.guestsCanControl,
                onCheckedChange = onToggleGuestsCanControl,
                colors = SwitchDefaults.colors(
                    checkedThumbColor = colors.leafInk,
                    checkedTrackColor = colors.leafSolid,
                    uncheckedThumbColor = colors.textMuted,
                    uncheckedTrackColor = colors.surface,
                ),
            )
        }
    }

    // Now Playing & Transport Controls
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = "NOW IN JAM",
                style = type.monoXs,
                color = colors.textMuted,
            )
            if (currentItem != null) {
                Text(
                    text = currentItem.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "${currentItem.artist} · Added by ${currentItem.addedByUsername}",
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            } else {
                Text(
                    text = "Queue is empty — add a track below",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }

            if (canControl && room.queue.isNotEmpty()) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(
                        onClick = { onPlaybackAction(JamPlaybackAction.Previous) },
                        modifier = Modifier.size(48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.SkipPrevious,
                            contentDescription = "Previous track",
                            tint = colors.textPrimary,
                        )
                    }
                    Surface(
                        onClick = { onPlaybackAction(JamPlaybackAction.TogglePlay) },
                        color = colors.leafSolid,
                        shape = CircleShape,
                        modifier = Modifier.size(48.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = if (room.playback.isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                                contentDescription = if (room.playback.isPlaying) "Pause" else "Play",
                                tint = colors.leafInk,
                            )
                        }
                    }
                    IconButton(
                        onClick = { onPlaybackAction(JamPlaybackAction.Next) },
                        modifier = Modifier.size(48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.SkipNext,
                            contentDescription = "Next track",
                            tint = colors.textPrimary,
                        )
                    }
                }
            }
        }
    }

    // Queue Current Track Button
    OutlinedButton(
        onClick = onQueueCurrentTrack,
        enabled = state.playback.currentTrackId != null,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp),
    ) {
        Icon(
            imageVector = Icons.Filled.Add,
            contentDescription = null,
            tint = colors.leafText,
            modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(8.dp))
        Text(
            text = if (state.playback.currentTrackId != null) {
                "Queue current track (${state.playback.title})"
            } else {
                "Queue current track"
            },
            style = type.bodySm,
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }

    // Shared Queue
    Text(
        text = "SHARED QUEUE (${room.queue.size})",
        style = type.monoXs,
        color = colors.textMuted,
    )
    if (room.queue.isEmpty()) {
        Text(
            text = "No tracks queued yet. Tap \"Add to Jam\" on any track or \"Queue current track\".",
            style = type.bodySm,
            color = colors.textSecondary,
        )
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            room.queue.forEachIndexed { idx, item ->
                val isCurrent = idx == room.playback.currentIndex
                val canRemove = isHost || (myUserId != null && item.addedByUserId == myUserId)
                JamQueueRow(
                    item = item,
                    isCurrent = isCurrent,
                    canJump = canControl,
                    canRemove = canRemove,
                    onJump = { onPlaybackAction(JamPlaybackAction.JumpTo(idx)) },
                    onRemove = { onRemoveQueueItem(item.id) },
                )
            }
        }
    }

    HorizontalDivider(color = colors.borderSubtle)

    // Leave / End Jam Actions
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        OutlinedButton(
            onClick = onLeaveJam,
            enabled = !state.jamLoading,
            shape = SoulbeetShapes.full,
            border = BorderStroke(1.dp, colors.borderDefault),
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 48.dp),
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.ExitToApp,
                contentDescription = null,
                tint = colors.textSecondary,
                modifier = Modifier.size(18.dp),
            )
            Spacer(Modifier.width(6.dp))
            Text("Leave Jam", style = type.bodySm, color = colors.textPrimary)
        }
        if (isHost) {
            Button(
                onClick = onEndJam,
                enabled = !state.jamLoading,
                shape = SoulbeetShapes.full,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.crimsonSurface,
                    contentColor = colors.crimsonText,
                ),
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Close,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(Modifier.width(6.dp))
                Text("End Jam", style = type.bodySm)
            }
        }
    }
}

@Composable
private fun JamQueueRow(
    item: JamQueueItemUi,
    isCurrent: Boolean,
    canJump: Boolean,
    canRemove: Boolean,
    onJump: () -> Unit,
    onRemove: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = if (isCurrent) colors.surface else colors.surfaceLow,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(
            1.dp,
            if (isCurrent) colors.leafSolid.copy(alpha = 0.45f) else colors.borderSubtle,
        ),
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .clickable(enabled = canJump, onClick = onJump),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    text = item.title,
                    style = type.body,
                    color = if (isCurrent) colors.leafText else colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = item.artist,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Surface(
                        color = colors.accentSurface,
                        shape = SoulbeetShapes.full,
                    ) {
                        Text(
                            text = "Added by ${item.addedByUsername.ifBlank { "member" }}",
                            style = type.monoXs,
                            color = colors.accentText,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                        )
                    }
                }
            }

            item.durationSecs?.takeIf { it > 0L }?.let { secs ->
                Text(
                    text = FormattingUtils.formatDurationSecs(secs),
                    style = type.monoSm,
                    color = colors.textMuted,
                )
            }

            if (canRemove) {
                IconButton(
                    onClick = onRemove,
                    modifier = Modifier.size(40.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.DeleteOutline,
                        contentDescription = "Remove from Jam queue",
                        tint = colors.crimsonText,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
        }
    }
}
