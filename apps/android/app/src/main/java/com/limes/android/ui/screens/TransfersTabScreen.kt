package com.limes.android.ui.screens

import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusOnline
import kotlinx.coroutines.launch

private enum class TransferFilter(val label: String) {
    All("全部"),
    Active("进行中"),
    Done("已完成"),
}

@Composable
fun TransfersTabScreen(uiState: ReteUiState) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var filter by remember { mutableStateOf(TransferFilter.All) }

    val sorted = remember(uiState.transfers, filter) {
        uiState.transfers
            .filter { tr ->
                when (filter) {
                    TransferFilter.All -> true
                    TransferFilter.Active -> tr.state == FfiTransferState.PENDING_MANUAL ||
                        tr.state == FfiTransferState.QUEUED ||
                        tr.state == FfiTransferState.TRANSFERRING ||
                        tr.state == FfiTransferState.PAUSED ||
                        tr.state == FfiTransferState.FAILED
                    TransferFilter.Done -> tr.state == FfiTransferState.DONE
                }
            }
            .sortedByDescending { it.updatedAtMs }
    }

    val autoLimitMb = uiState.networkStatus?.androidAutoAcceptMaxMb ?: 20uL

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        // Filter chips + auto-accept note
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(MaterialTheme.colorScheme.surface)
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            TransferFilter.entries.forEach { tab ->
                FilterChip(
                    selected = filter == tab,
                    onClick = { filter = tab },
                    label = { Text(tab.label, style = MaterialTheme.typography.labelLarge) },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.colorScheme.primary,
                    ),
                )
            }
            Spacer(modifier = Modifier.weight(1f))
            Text(
                text = "自动收 ≤${autoLimitMb}MB",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        if (sorted.isEmpty()) {
            EmptyStateView(
                icon = Icons.Rounded.SwapVert,
                title = when (filter) {
                    TransferFilter.All -> "暂无传输记录"
                    TransferFilter.Active -> "当前没有进行中的传输"
                    TransferFilter.Done -> "暂无已完成的文件"
                },
                subtitle = "超过 ${autoLimitMb} MB 的大文件会先显示下载卡片，由你按需拉取并支持断点续传。",
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(sorted, key = { it.transferId }) { transfer ->
                    TransferRecordCard(
                        transfer = transfer,
                        onAcceptPull = {
                            scope.launch {
                                ReteEngineHolder.acceptIncomingFile(transfer.transferId)
                                    .onSuccess {
                                        Toast.makeText(context, "已发起按需下载", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "下载失败", Toast.LENGTH_LONG).show()
                                    }
                            }
                        },
                        onPause = {
                            scope.launch {
                                ReteEngineHolder.pauseTransfer(transfer.transferId)
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "暂停失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onResume = {
                            scope.launch {
                                ReteEngineHolder.resumeTransfer(transfer.transferId)
                                    .onSuccess { ok ->
                                        if (ok) Toast.makeText(context, "正在从断点恢复", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "恢复失败", Toast.LENGTH_LONG).show()
                                    }
                            }
                        },
                        onCancel = {
                            scope.launch {
                                ReteEngineHolder.cancelTransfer(transfer.transferId)
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "取消失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onOpen = {
                            FileUriHelper.openFileWithSystemApp(context, transfer.localPath)
                                .onFailure { err ->
                                    Toast.makeText(context, err.message ?: "无法打开文件", Toast.LENGTH_SHORT).show()
                                }
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun TransferRecordCard(
    transfer: FfiTransfer,
    onAcceptPull: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onCancel: () -> Unit,
    onOpen: () -> Unit,
) {
    val isSend = transfer.direction == FfiTransferDirection.SEND
    val total = transfer.totalSize.toLong().coerceAtLeast(0L)
    val done = transfer.transferred.toLong().coerceIn(0L, if (total > 0L) total else Long.MAX_VALUE)
    val progress = if (total > 0L) (done.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f

    val (stateText, stateColor) = when (transfer.state) {
        FfiTransferState.PENDING_MANUAL -> "待下载" to MaterialTheme.colorScheme.primary
        FfiTransferState.QUEUED -> "等待中" to StatusAway
        FfiTransferState.TRANSFERRING -> (if (isSend) "发送中" else "接收中") to MaterialTheme.colorScheme.primary
        FfiTransferState.PAUSED -> "已暂停" to StatusAway
        FfiTransferState.DONE -> "已完成" to StatusOnline
        FfiTransferState.FAILED -> "已中断" to StatusBusy
        FfiTransferState.CANCELED -> "已取消" to MaterialTheme.colorScheme.onSurfaceVariant
    }

    SectionCard {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    modifier = Modifier.size(40.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Description,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(9.dp),
                    )
                }
                Spacer(modifier = Modifier.width(12.dp))
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(
                        text = transfer.fileName,
                        style = MaterialTheme.typography.titleSmall,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Icon(
                            imageVector = if (isSend) Icons.Rounded.ArrowUpward else Icons.Rounded.ArrowDownward,
                            contentDescription = if (isSend) "发送" else "接收",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(13.dp),
                        )
                        Text(
                            text = if (total > 0L) "${formatBytes(done)} / ${formatBytes(total)}" else "待获取大小",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Text(
                            text = "· $stateText",
                            style = MaterialTheme.typography.bodySmall,
                            color = stateColor,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
                Text(
                    text = formatShortTime(transfer.updatedAtMs),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            if (transfer.state == FfiTransferState.TRANSFERRING ||
                transfer.state == FfiTransferState.PAUSED ||
                transfer.state == FfiTransferState.QUEUED
            ) {
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(5.dp)
                        .clip(RoundedCornerShape(3.dp)),
                    color = if (transfer.state == FfiTransferState.PAUSED) StatusAway else MaterialTheme.colorScheme.primary,
                    trackColor = MaterialTheme.colorScheme.surfaceVariant,
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                when (transfer.state) {
                    FfiTransferState.PENDING_MANUAL -> {
                        TextButton(onClick = onCancel) {
                            Text("忽略", color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        Spacer(modifier = Modifier.width(4.dp))
                        TextButton(onClick = onAcceptPull) {
                            Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(17.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("下载文件")
                        }
                    }

                    FfiTransferState.QUEUED,
                    FfiTransferState.TRANSFERRING,
                    -> {
                        IconButton(onClick = onPause) {
                            Icon(Icons.Rounded.Pause, contentDescription = "暂停", tint = MaterialTheme.colorScheme.primary)
                        }
                        IconButton(onClick = onCancel) {
                            Icon(Icons.Rounded.Close, contentDescription = "取消", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }

                    FfiTransferState.PAUSED,
                    FfiTransferState.FAILED,
                    -> {
                        TextButton(onClick = onCancel) {
                            Text("取消", color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        TextButton(onClick = onResume) {
                            Icon(
                                imageVector = if (transfer.state == FfiTransferState.PAUSED) Icons.Rounded.PlayArrow else Icons.Rounded.Refresh,
                                contentDescription = null,
                                modifier = Modifier.size(17.dp),
                            )
                            Spacer(modifier = Modifier.width(4.dp))
                            Text(if (transfer.state == FfiTransferState.PAUSED) "继续" else "重试")
                        }
                    }

                    FfiTransferState.DONE -> {
                        if (transfer.localPath.isNotBlank()) {
                            TextButton(onClick = onOpen) {
                                Icon(Icons.Rounded.FolderOpen, contentDescription = null, modifier = Modifier.size(17.dp))
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("打开文件")
                            }
                        }
                    }

                    FfiTransferState.CANCELED -> {
                        Text(
                            text = "已取消",
                            style = MaterialTheme.typography.labelSmall,
                            color = Color.Transparent,
                        )
                    }
                }
            }
        }
    }
}
