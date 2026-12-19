package com.limes.android.ui.screens

import android.os.SystemClock
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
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
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

private enum class TransferFilter(val label: String) {
    All("全部"),
    Active("进行中"),
    Done("已完成"),
}

/**
 * Lightweight EMA speed estimator for active transfers. Pure JVM helper (clock injectable)
 * so rate calculations never spike on resumed jumps or divide by zero.
 */
internal class TransferSpeedEstimator(
    private val minSampleWindowMs: Long = 250L,
    private val staleAfterMs: Long = 4_000L,
) {
    private data class Sample(
        val bytes: Long,
        val timeMs: Long,
        val emaBps: Double?,
    )

    private val samples = HashMap<String, Sample>()

    fun record(transferId: String, transferredBytes: Long, isActive: Boolean, nowMs: Long): Double? {
        if (!isActive) {
            samples.remove(transferId)
            return null
        }
        val prev = samples[transferId]
        if (prev == null) {
            samples[transferId] = Sample(transferredBytes, nowMs, null)
            return null
        }
        val dt = nowMs - prev.timeMs
        val db = transferredBytes - prev.bytes
        if (db < 0L) {
            samples[transferId] = Sample(transferredBytes, nowMs, null)
            return null
        }
        if (dt < minSampleWindowMs) {
            return prev.emaBps
        }
        if (db == 0L) {
            return if (dt > staleAfterMs) {
                samples[transferId] = Sample(transferredBytes, nowMs, null)
                null
            } else {
                prev.emaBps
            }
        }
        val instantBps = (db.toDouble() * 1000.0) / dt.toDouble()
        val smoothed = if (prev.emaBps == null) instantBps else (prev.emaBps * 0.65 + instantBps * 0.35)
        samples[transferId] = Sample(transferredBytes, nowMs, smoothed)
        return smoothed
    }

    fun retainOnly(activeIds: Set<String>) {
        samples.keys.retainAll(activeIds)
    }
}

internal fun formatTransferSpeed(bytesPerSec: Double?): String? {
    if (bytesPerSec == null || bytesPerSec <= 1.0) return null
    return "${formatBytes(bytesPerSec.toLong())}/s"
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TransfersTabScreen(uiState: ReteUiState) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var filter by remember { mutableStateOf(TransferFilter.All) }
    var busyIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    val speedEstimator = remember { TransferSpeedEstimator() }
    var speedById by remember { mutableStateOf<Map<String, Double>>(emptyMap()) }

    LaunchedEffect(uiState.transfers) {
        val now = SystemClock.elapsedRealtime()
        val activeIds = HashSet<String>()
        val nextSpeeds = HashMap<String, Double>()
        uiState.transfers.forEach { tr ->
            val isActive = tr.state == FfiTransferState.TRANSFERRING
            if (isActive) activeIds.add(tr.transferId)
            val rate = speedEstimator.record(
                transferId = tr.transferId,
                transferredBytes = tr.transferred.toLong().coerceAtLeast(0L),
                isActive = isActive,
                nowMs = now,
            )
            if (rate != null && rate > 1.0) {
                nextSpeeds[tr.transferId] = rate
            }
        }
        speedEstimator.retainOnly(activeIds)
        speedById = nextSpeeds
    }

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

    fun runGuarded(transferId: String, block: suspend () -> Unit) {
        if (transferId in busyIds) return
        busyIds = busyIds + transferId
        scope.launch {
            try {
                block()
            } finally {
                busyIds = busyIds - transferId
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        // Filter chips + auto-accept note (FlowRow prevents clipping on narrow screens & large fonts)
        Surface(color = MaterialTheme.colorScheme.surface) {
            FlowRow(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                TransferFilter.entries.forEach { tab ->
                    FilterChip(
                        selected = filter == tab,
                        onClick = { filter = tab },
                        label = { Text(tab.label, style = MaterialTheme.typography.labelLarge, maxLines = 1) },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.colorScheme.primary,
                        ),
                        modifier = Modifier.align(Alignment.CenterVertically),
                    )
                }
                Text(
                    text = "自动接收 ≤${autoLimitMb}MB",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .padding(start = 4.dp),
                )
            }
        }

        if (sorted.isEmpty()) {
            EmptyStateView(
                icon = Icons.Rounded.SwapVert,
                title = when (filter) {
                    TransferFilter.All -> "暂无传输记录"
                    TransferFilter.Active -> "当前没有进行中的传输"
                    TransferFilter.Done -> "暂无已完成的文件"
                },
                subtitle = "超过 ${autoLimitMb} MB 的大文件会先显示下载卡片，点击后再下载，并支持断点续传。",
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(
                    items = sorted,
                    key = { it.transferId },
                    contentType = { "transfer_card" },
                ) { transfer ->
                    val busy = transfer.transferId in busyIds
                    TransferRecordCard(
                        transfer = transfer,
                        speedBps = speedById[transfer.transferId],
                        isBusy = busy,
                        onAcceptPull = {
                            runGuarded(transfer.transferId) {
                                ReteEngineHolder.acceptIncomingFile(transfer.transferId)
                                    .onSuccess {
                                        Toast.makeText(context, "已开始下载", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "下载失败，请重试"),
                                            Toast.LENGTH_LONG,
                                        ).show()
                                    }
                            }
                        },
                        onPause = {
                            runGuarded(transfer.transferId) {
                                ReteEngineHolder.pauseTransfer(transfer.transferId)
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "暂停失败，请重试"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                            }
                        },
                        onResume = {
                            runGuarded(transfer.transferId) {
                                ReteEngineHolder.resumeTransfer(transfer.transferId)
                                    .onSuccess { ok ->
                                        if (ok) Toast.makeText(context, "正在从断点恢复", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "恢复失败，请重试"),
                                            Toast.LENGTH_LONG,
                                        ).show()
                                    }
                            }
                        },
                        onCancel = {
                            runGuarded(transfer.transferId) {
                                ReteEngineHolder.cancelTransfer(transfer.transferId)
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "取消失败，请重试"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                            }
                        },
                        onOpen = {
                            FileUriHelper.openFileWithSystemApp(context, transfer.localPath)
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "无法打开文件"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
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
    speedBps: Double?,
    isBusy: Boolean,
    onAcceptPull: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onCancel: () -> Unit,
    onOpen: () -> Unit,
) {
    val colors = MaterialTheme.reteColors
    val isSend = transfer.direction == FfiTransferDirection.SEND
    val total = transfer.totalSize.toLong().coerceAtLeast(0L)
    val done = transfer.transferred.toLong().coerceIn(0L, if (total > 0L) total else Long.MAX_VALUE)
    val progress = if (total > 0L) (done.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f
    val pct = (progress * 100f).toInt().coerceIn(0, 100)

    val (stateText, stateColor) = when (transfer.state) {
        FfiTransferState.PENDING_MANUAL -> "待下载" to MaterialTheme.colorScheme.primary
        FfiTransferState.QUEUED -> "等待中" to colors.statusAwayText
        FfiTransferState.TRANSFERRING -> (if (isSend) "发送中" else "接收中") to MaterialTheme.colorScheme.primary
        FfiTransferState.PAUSED -> "已暂停" to colors.statusAwayText
        FfiTransferState.DONE -> "已完成" to colors.statusOnlineText
        FfiTransferState.FAILED -> "已中断" to colors.statusBusyText
        FfiTransferState.CANCELED -> "已取消" to MaterialTheme.colorScheme.onSurfaceVariant
    }

    val showProgressBar = when (transfer.state) {
        FfiTransferState.QUEUED,
        FfiTransferState.TRANSFERRING,
        FfiTransferState.PAUSED,
        -> true
        FfiTransferState.FAILED -> total > 0L && done > 0L
        else -> false
    }

    val hasActions = when (transfer.state) {
        FfiTransferState.PENDING_MANUAL,
        FfiTransferState.QUEUED,
        FfiTransferState.TRANSFERRING,
        FfiTransferState.PAUSED,
        FfiTransferState.FAILED,
        -> true
        FfiTransferState.DONE -> transfer.localPath.isNotBlank()
        FfiTransferState.CANCELED -> false
    }

    val speedLabel = if (transfer.state == FfiTransferState.TRANSFERRING) {
        formatTransferSpeed(speedBps)
    } else {
        null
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
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = if (isSend) Icons.Rounded.ArrowUpward else Icons.Rounded.ArrowDownward,
                            contentDescription = if (isSend) "发送" else "接收",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(13.dp),
                        )
                        val sizePart = when {
                            transfer.state == FfiTransferState.DONE && total > 0L -> formatBytes(total)
                            total > 0L -> "${formatBytes(done)} / ${formatBytes(total)}"
                            else -> "待获取大小"
                        }
                        Text(
                            text = "$sizePart · ",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Text(
                            text = stateText,
                            style = MaterialTheme.typography.bodySmall,
                            color = stateColor,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                        )
                    }
                }
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = formatShortTime(transfer.updatedAtMs),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                )
            }

            if (showProgressBar) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    LinearProgressIndicator(
                        progress = { progress },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(5.dp)
                            .clip(RoundedCornerShape(3.dp)),
                        color = when (transfer.state) {
                            FfiTransferState.PAUSED -> colors.statusAwayText
                            FfiTransferState.FAILED -> colors.statusBusyText
                            else -> MaterialTheme.colorScheme.primary
                        },
                        trackColor = MaterialTheme.colorScheme.surfaceVariant,
                    )
                    if (transfer.state == FfiTransferState.TRANSFERRING && total > 0L) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = "$pct%",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            if (speedLabel != null) {
                                Text(
                                    text = speedLabel,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.primary,
                                    fontWeight = FontWeight.Medium,
                                )
                            }
                        }
                    }
                }
            }

            if (hasActions) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    when (transfer.state) {
                        FfiTransferState.PENDING_MANUAL -> {
                            TextButton(enabled = !isBusy, onClick = onCancel) {
                                Text("忽略", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            Spacer(modifier = Modifier.width(4.dp))
                            TextButton(enabled = !isBusy, onClick = onAcceptPull) {
                                Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(17.dp))
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("下载文件")
                            }
                        }

                        FfiTransferState.QUEUED,
                        FfiTransferState.TRANSFERRING,
                        -> {
                            IconButton(
                                enabled = !isBusy,
                                onClick = onPause,
                                modifier = Modifier.size(40.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Pause,
                                    contentDescription = "暂停",
                                    tint = MaterialTheme.colorScheme.primary,
                                )
                            }
                            Spacer(modifier = Modifier.width(4.dp))
                            IconButton(
                                enabled = !isBusy,
                                onClick = onCancel,
                                modifier = Modifier.size(40.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Close,
                                    contentDescription = "取消",
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }

                        FfiTransferState.PAUSED,
                        FfiTransferState.FAILED,
                        -> {
                            TextButton(enabled = !isBusy, onClick = onCancel) {
                                Text("取消", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            TextButton(enabled = !isBusy, onClick = onResume) {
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

                        FfiTransferState.CANCELED -> Unit
                    }
                }
            }
        }
    }
}
