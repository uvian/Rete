package com.limes.android.ui.screens.chat

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.ManageSearch
import androidx.compose.material.icons.rounded.AlternateEmail
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.screens.UnreadMentionTarget
import com.limes.android.ui.theme.reteColors

/**
 * Pure presentation top chrome for [com.limes.android.ui.screens.ChatScreen]: app bar,
 * pinned group announcement banner, peer offline notice banner, history jump banner, and
 * file-picking progress bar.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatTopBar(
    convId: String,
    headerTitle: String,
    isSelfChat: Boolean,
    isGroup: Boolean,
    groupAvatarHash: String? = null,
    groupDescription: String = "",
    groupMemberCount: Int?,
    groupDetailLoaded: Boolean,
    activePeer: FfiPeerInfo?,
    announcement: String,
    announcementExpanded: Boolean,
    historyBrowseLabel: String?,
    isSearchHistoryWindow: Boolean,
    pickingFile: Boolean,
    onBack: () -> Unit,
    onToggleAnnouncementExpanded: () -> Unit,
    onOpenNudgeDialog: () -> Unit,
    onOpenMediaCalendar: () -> Unit,
    onOpenGroupInfo: () -> Unit,
    onReturnToLatest: () -> Unit,
) {
    Column(modifier = Modifier.background(MaterialTheme.colorScheme.surface)) {
        TopAppBar(
            navigationIcon = {
                IconButton(onClick = onBack) {
                    Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回")
                }
            },
            title = {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    if (isGroup) {
                        AvatarBadge(
                            name = headerTitle,
                            seed = convId,
                            size = 34.dp,
                            isGroup = true,
                            avatarHash = groupAvatarHash,
                        )
                        Spacer(modifier = Modifier.width(10.dp))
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
                                text = headerTitle,
                                style = MaterialTheme.typography.titleMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            if (activePeer != null && activePeer.routeKind != FfiRouteKind.OFFLINE) {
                                RouteChip(routeKind = activePeer.routeKind)
                            }
                        }
                        val subtitle = when {
                            isSelfChat -> "同账号设备间离线直传"
                            isGroup -> {
                                val countLabel = groupMemberCount?.let { "$it 位成员" } ?: "群聊"
                                val cleanDesc = groupDescription.trim()
                                if (cleanDesc.isNotEmpty()) "$countLabel · $cleanDesc" else countLabel
                            }
                            activePeer != null -> {
                                val st = presenceLabel(activePeer.isOnline, activePeer.presence)
                                val sig = activePeer.statusText.takeIf { it.isNotBlank() }
                                if (sig != null) "$st · $sig" else st
                            }
                            else -> "局域网会话"
                        }
                        Text(
                            text = subtitle,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            },
            actions = {
                if (activePeer != null && activePeer.isOnline && !activePeer.isBlocked) {
                    IconButton(onClick = onOpenNudgeDialog) {
                        Icon(
                            imageVector = Icons.Rounded.NotificationsActive,
                            contentDescription = "震动呼唤",
                            tint = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
                IconButton(onClick = onOpenMediaCalendar) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.ManageSearch,
                        contentDescription = "文件与记录",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (isGroup) {
                    IconButton(
                        enabled = groupDetailLoaded,
                        onClick = onOpenGroupInfo,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Groups,
                            contentDescription = "群信息",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            },
            colors = TopAppBarDefaults.topAppBarColors(
                containerColor = MaterialTheme.colorScheme.surface,
            ),
        )
        HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

        if (isGroup && announcement.isNotBlank()) {
            ChatAnnouncementBanner(
                announcement = announcement,
                expanded = announcementExpanded,
                onClick = onToggleAnnouncementExpanded,
            )
        }

        if (activePeer != null && !activePeer.isOnline && activePeer.offlineNotice.isNotBlank()) {
            ChatOfflineNoticeBanner(notice = activePeer.offlineNotice)
        }

        if (historyBrowseLabel != null) {
            ChatHistoryJumpBanner(
                label = historyBrowseLabel,
                isSearchWindow = isSearchHistoryWindow,
                onReturnToLatest = onReturnToLatest,
            )
        }

        if (pickingFile) {
            LinearProgressIndicator(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(2.dp),
                color = MaterialTheme.colorScheme.primary,
                trackColor = MaterialTheme.colorScheme.surfaceVariant,
            )
        }
    }
}

@Composable
private fun ChatAnnouncementBanner(
    announcement: String,
    expanded: Boolean,
    onClick: () -> Unit,
) {
    Surface(
        color = MaterialTheme.reteColors.bannerBg,
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Campaign,
                contentDescription = "群公告",
                tint = MaterialTheme.reteColors.bannerFg,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = announcement,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.reteColors.bannerFg,
                maxLines = if (expanded) 10 else 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
}

@Composable
private fun ChatOfflineNoticeBanner(notice: String) {
    Surface(
        color = MaterialTheme.reteColors.bannerBg,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(
            text = "对方当前离线：$notice",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.reteColors.bannerFg,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
}

@Composable
private fun ChatHistoryJumpBanner(
    label: String,
    isSearchWindow: Boolean,
    onReturnToLatest: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.primaryContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = if (isSearchWindow) {
                    "定位到搜索消息"
                } else {
                    "正在查看 $label 的历史消息"
                },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.reteColors.brandText,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            TextButton(
                onClick = onReturnToLatest,
                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                modifier = Modifier.height(28.dp),
            ) {
                Text(
                    text = if (isSearchWindow) "返回最新" else "返回最新消息",
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.reteColors.brandText,
                )
            }
        }
    }
    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
}

/**
 * Bottom-end stacked floating pills for unread `@` mention jump and return-to-bottom navigation.
 */
@Composable
internal fun ChatFloatingJumpPills(
    activeUnreadMention: UnreadMentionTarget?,
    showScrollToBottom: Boolean,
    isViewingHistory: Boolean,
    unreadWhileScrolledUp: Int,
    onJumpToMention: (String) -> Unit,
    onScrollToBottom: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.padding(end = 14.dp, bottom = 14.dp),
        horizontalAlignment = Alignment.End,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        AnimatedVisibility(
            visible = activeUnreadMention != null,
            enter = fadeIn() + slideInVertically { it / 2 },
            exit = fadeOut() + slideOutVertically { it / 2 },
        ) {
            activeUnreadMention?.let { target ->
                val isDirectMe = target.kind == "me"
                val pillBg = if (isDirectMe) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.primary
                }
                val pillFg = if (isDirectMe) {
                    MaterialTheme.colorScheme.onError
                } else {
                    MaterialTheme.colorScheme.onPrimary
                }
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = pillBg,
                    shadowElevation = 3.dp,
                    modifier = Modifier.clickable { onJumpToMention(target.msgId) },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.AlternateEmail,
                            contentDescription = null,
                            tint = pillFg,
                            modifier = Modifier.size(15.dp),
                        )
                        Text(
                            text = if (isDirectMe) "有人@我" else "@所有人",
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = pillFg,
                            maxLines = 1,
                        )
                    }
                }
            }
        }

        AnimatedVisibility(
            visible = showScrollToBottom,
            enter = fadeIn() + slideInVertically { it / 2 },
            exit = fadeOut() + slideOutVertically { it / 2 },
        ) {
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = if (unreadWhileScrolledUp > 0) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.surface
                },
                shadowElevation = 3.dp,
                border = if (unreadWhileScrolledUp > 0) {
                    null
                } else {
                    BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant)
                },
                modifier = Modifier.clickable(onClick = onScrollToBottom),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val fg = if (unreadWhileScrolledUp > 0) {
                        MaterialTheme.colorScheme.onPrimary
                    } else {
                        MaterialTheme.colorScheme.primary
                    }
                    Icon(
                        imageVector = Icons.Rounded.KeyboardArrowDown,
                        contentDescription = "回到底部",
                        tint = fg,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = when {
                            unreadWhileScrolledUp > 0 -> "$unreadWhileScrolledUp 条新消息"
                            isViewingHistory -> "返回最新"
                            else -> "回到底部"
                        },
                        style = MaterialTheme.typography.labelMedium,
                        color = fg,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
