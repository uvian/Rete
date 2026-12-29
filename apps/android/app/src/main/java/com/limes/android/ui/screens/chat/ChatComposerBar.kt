package com.limes.android.ui.screens.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.AddCircleOutline
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.BurnMeta
import com.limes.android.core.MentionCandidate
import com.limes.android.core.formatReplyPreview
import com.limes.android.ffi.FfiMessage
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.theme.reteColors

internal data class MentionUiCandidate(
    val candidate: MentionCandidate,
    val subtitle: String? = null,
    val avatarHash: String? = null,
    val isOnline: Boolean = false,
)

@Composable
internal fun ChatComposerBar(
    textValue: TextFieldValue,
    sending: Boolean,
    onTextValueChange: (TextFieldValue) -> Unit,
    replyTarget: FfiMessage?,
    replySenderName: String?,
    onClearReply: () -> Unit,
    onOpenAttachments: () -> Unit,
    onSend: () -> Unit,
    burnSupported: Boolean = false,
    burnModeEnabled: Boolean = false,
    burnTtlSecs: Int = BurnMeta.DEFAULT_TTL_SECONDS,
    onToggleBurnMode: () -> Unit = {},
    onSelectBurnTtl: (Int) -> Unit = {},
    showMentionPicker: Boolean = false,
    mentionCandidates: List<MentionUiCandidate> = emptyList(),
    onSelectMention: (MentionCandidate) -> Unit = {},
) {
    val activeBurn = burnSupported && burnModeEnabled
    var showCustomBurnDialog by remember { mutableStateOf(false) }
    var customBurnInput by remember { mutableStateOf("") }
    val isCustomBurnTtl = burnTtlSecs !in BurnMeta.TTL_OPTIONS_SECONDS

    Surface(
        color = MaterialTheme.colorScheme.surface,
        tonalElevation = 1.dp,
        modifier = Modifier
            .fillMaxWidth()
            .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime)),
    ) {
        Column {
            if (!activeBurn && showMentionPicker && mentionCandidates.isNotEmpty()) {
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                Surface(
                    color = MaterialTheme.colorScheme.surface,
                    tonalElevation = 2.dp,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 220.dp),
                    ) {
                        itemsIndexed(
                            items = mentionCandidates,
                            key = { _, item -> if (item.candidate.isAll) "__all__" else item.candidate.userId },
                        ) { index, item ->
                            val cand = item.candidate
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { onSelectMention(cand) }
                                    .padding(horizontal = 16.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (cand.isAll) {
                                    Surface(
                                        shape = CircleShape,
                                        color = MaterialTheme.colorScheme.primaryContainer,
                                        modifier = Modifier.size(32.dp),
                                    ) {
                                        Box(contentAlignment = Alignment.Center) {
                                            Icon(
                                                imageVector = Icons.Rounded.Groups,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                    }
                                } else {
                                    AvatarBadge(
                                        name = cand.displayName,
                                        seed = cand.userId,
                                        size = 32.dp,
                                        avatarHash = item.avatarHash,
                                        isOnline = item.isOnline,
                                    )
                                }
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(
                                    modifier = Modifier.weight(1f),
                                    verticalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        Text(
                                            text = cand.displayName,
                                            style = MaterialTheme.typography.bodyMedium,
                                            fontWeight = FontWeight.Medium,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (cand.isAll) {
                                            Surface(
                                                shape = RoundedCornerShape(6.dp),
                                                color = MaterialTheme.colorScheme.primaryContainer,
                                            ) {
                                                Text(
                                                    text = "@所有人",
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.reteColors.brandText,
                                                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp),
                                                )
                                            }
                                        }
                                    }
                                    item.subtitle?.takeIf { it.isNotBlank() }?.let { sub ->
                                        Text(
                                            text = sub,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                            if (index < mentionCandidates.lastIndex) {
                                HorizontalDivider(
                                    color = MaterialTheme.reteColors.subtleDivider,
                                    thickness = 0.5.dp,
                                    modifier = Modifier.padding(start = 60.dp),
                                )
                            }
                        }
                    }
                }
            }

            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

            if (activeBurn) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f))
                        .padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.LocalFireDepartment,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = "阅后即焚",
                        style = MaterialTheme.typography.labelMedium,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.reteColors.brandText,
                        maxLines = 1,
                    )
                    Row(
                        modifier = Modifier
                            .weight(1f)
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BurnMeta.TTL_OPTIONS_SECONDS.forEach { ttl ->
                            val selected = burnTtlSecs == ttl
                            Surface(
                                shape = RoundedCornerShape(999.dp),
                                color = if (selected) {
                                    MaterialTheme.colorScheme.primary
                                } else {
                                    MaterialTheme.colorScheme.surface
                                },
                                border = if (selected) {
                                    null
                                } else {
                                    BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant)
                                },
                                modifier = Modifier.clickable { onSelectBurnTtl(ttl) },
                            ) {
                                Text(
                                    text = BurnMeta.formatTtlLabel(ttl),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (selected) {
                                        MaterialTheme.colorScheme.onPrimary
                                    } else {
                                        MaterialTheme.colorScheme.onSurfaceVariant
                                    },
                                    maxLines = 1,
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                                )
                            }
                        }
                        Surface(
                            shape = RoundedCornerShape(999.dp),
                            color = if (isCustomBurnTtl) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.surface
                            },
                            border = if (isCustomBurnTtl) {
                                null
                            } else {
                                BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant)
                            },
                            modifier = Modifier.clickable {
                                customBurnInput = burnTtlSecs.toString()
                                showCustomBurnDialog = true
                            },
                        ) {
                            Text(
                                text = if (isCustomBurnTtl) {
                                    "自定义 · ${BurnMeta.formatTtlLabel(burnTtlSecs)}"
                                } else {
                                    "自定义"
                                },
                                style = MaterialTheme.typography.labelSmall,
                                color = if (isCustomBurnTtl) {
                                    MaterialTheme.colorScheme.onPrimary
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                                maxLines = 1,
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                            )
                        }
                    }
                    IconButton(
                        onClick = onToggleBurnMode,
                        modifier = Modifier.size(28.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "退出阅后即焚",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
            } else if (replyTarget != null) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f))
                        .padding(horizontal = 14.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val senderPrefix = replySenderName?.takeIf { it.isNotBlank() }?.let { "$it：" }.orEmpty()
                    Text(
                        text = "引用 $senderPrefix${formatReplyPreview(replyTarget)}",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = onClearReply, modifier = Modifier.size(28.dp)) {
                        Icon(Icons.Rounded.Close, contentDescription = "取消引用", modifier = Modifier.size(16.dp))
                    }
                }
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                IconButton(
                    onClick = onOpenAttachments,
                    modifier = Modifier.size(40.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.AddCircleOutline,
                        contentDescription = if (activeBurn) "发送阅后即焚图片" else "发送图片或文件",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (burnSupported) {
                    IconButton(
                        onClick = onToggleBurnMode,
                        modifier = Modifier.size(40.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.LocalFireDepartment,
                            contentDescription = if (activeBurn) "关闭阅后即焚模式" else "开启阅后即焚模式",
                            tint = if (activeBurn) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                }
                OutlinedTextField(
                    value = textValue,
                    onValueChange = onTextValueChange,
                    placeholder = {
                        Text(
                            text = if (activeBurn) "输入阅后即焚消息…" else "输入消息…",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    maxLines = 4,
                    shape = RoundedCornerShape(12.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = MaterialTheme.colorScheme.primary,
                        unfocusedBorderColor = if (activeBurn) {
                            MaterialTheme.colorScheme.primary.copy(alpha = 0.45f)
                        } else {
                            MaterialTheme.colorScheme.outlineVariant
                        },
                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
                    ),
                    modifier = Modifier.weight(1f),
                )
                val canSend = textValue.text.isNotBlank() && !sending
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = if (canSend) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier
                        .size(44.dp)
                        .clickable(enabled = canSend, onClick = onSend),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        if (sending) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.Send,
                                contentDescription = if (activeBurn) "发送阅后即焚消息" else "发送",
                                tint = if (canSend) {
                                    MaterialTheme.colorScheme.onPrimary
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                }
            }
        }
    }

    if (showCustomBurnDialog) {
        val trimmed = customBurnInput.trim()
        val parsed = trimmed.toIntOrNull()
        val isValid = parsed != null && parsed in BurnMeta.TTL_MIN_SECS..BurnMeta.TTL_MAX_SECS
        val isError = trimmed.isNotEmpty() && !isValid
        AlertDialog(
            onDismissRequest = { showCustomBurnDialog = false },
            title = {
                Text(
                    text = "自定义阅后即焚时长",
                    style = MaterialTheme.typography.titleMedium,
                )
            },
            text = {
                OutlinedTextField(
                    value = customBurnInput,
                    onValueChange = { next ->
                        if (next.length <= 4 && next.all { it.isDigit() }) {
                            customBurnInput = next
                        }
                    },
                    singleLine = true,
                    isError = isError,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    label = { Text("销毁倒计时") },
                    suffix = { Text("秒") },
                    supportingText = {
                        Text(
                            text = if (isError) {
                                "请输入 ${BurnMeta.TTL_MIN_SECS}–${BurnMeta.TTL_MAX_SECS} 秒之间的整数"
                            } else {
                                "范围：${BurnMeta.TTL_MIN_SECS}–${BurnMeta.TTL_MAX_SECS} 秒"
                            },
                        )
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            dismissButton = {
                TextButton(onClick = { showCustomBurnDialog = false }) {
                    Text("取消")
                }
            },
            confirmButton = {
                TextButton(
                    enabled = isValid,
                    onClick = {
                        if (parsed != null && isValid) {
                            onSelectBurnTtl(parsed)
                            showCustomBurnDialog = false
                        }
                    },
                ) {
                    Text("确定")
                }
            },
        )
    }
}

