package com.limes.android.ui.screens

import android.os.SystemClock
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.DeleteSweep
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SaveAlt
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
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
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.limes.android.core.AndroidTransferCardKind
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.core.applyLiveTransferProgress
import com.limes.android.core.classifyAndroidTransferCard
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferCleanupScope
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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
    var searchQuery by remember { mutableStateOf("") }
    var showCleanupMenu by remember { mutableStateOf(false) }
    var confirmClearScope by remember { mutableStateOf<FfiTransferCleanupScope?>(null) }
    var confirmDeleteTransfer by remember { mutableStateOf<FfiTransfer?>(null) }
    var clearingBusy by remember { mutableStateOf(false) }
    var busyIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var savingPaths by remember { mutableStateOf<Set<String>>(emptySet()) }
    var pendingSaveAsTarget by remember { mutableStateOf<Pair<String, String>?>(null) }
    val speedEstimator = remember { TransferSpeedEstimator() }
    var speedById by remember { mutableStateOf<Map<String, Double>>(emptyMap()) }
    val progressById by ReteEngineHolder.transferProgressById.collectAsStateWithLifecycle()
    val effectiveTransfers = remember(uiState.transfers, progressById) {
        applyLiveTransferProgress(uiState.transfers, progressById)
    }

    val saveAsLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.CreateDocument("*/*"),
    ) { destUri ->
        val target = pendingSaveAsTarget
        pendingSaveAsTarget = null
        if (destUri == null || target == null) return@rememberLauncherForActivityResult
        val (sourcePath, _) = target
        if (sourcePath in savingPaths) return@rememberLauncherForActivityResult
        savingPaths = savingPaths + sourcePath
        scope.launch {
            try {
                val res = withContext(Dispatchers.IO) {
                    FileUriHelper.copyFileToUri(context, sourcePath, destUri)
                }
                res.onSuccess {
                    Toast.makeText(context, "已另存为所选位置", Toast.LENGTH_SHORT).show()
                }.onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "另存为失败，请重试"),
                        Toast.LENGTH_LONG,
                    ).show()
                }
            } finally {
                savingPaths = savingPaths - sourcePath
            }
        }
    }

    LaunchedEffect(effectiveTransfers) {
        val now = SystemClock.elapsedRealtime()
        val activeIds = HashSet<String>()
        val nextSpeeds = HashMap<String, Double>()
        effectiveTransfers.forEach { tr ->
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

    val endedCount = remember(effectiveTransfers) {
        effectiveTransfers.count {
            it.state == FfiTransferState.DONE ||
                it.state == FfiTransferState.FAILED ||
                it.state == FfiTransferState.CANCELED
        }
    }

    val sorted = remember(effectiveTransfers, filter, searchQuery) {
        effectiveTransfers
            .filter { tr ->
                val matchesTab = when (filter) {
                    TransferFilter.All -> true
                    TransferFilter.Active -> tr.state == FfiTransferState.PENDING_MANUAL ||
                        tr.state == FfiTransferState.QUEUED ||
                        tr.state == FfiTransferState.TRANSFERRING ||
                        tr.state == FfiTransferState.PAUSED ||
                        tr.state == FfiTransferState.FAILED
                    TransferFilter.Done -> tr.state == FfiTransferState.DONE
                }
                matchesTab && matchesTransferSearch(tr.fileName, tr.relPath, searchQuery)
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
        // Search bar + filter chips + cleanup menu
        Surface(color = MaterialTheme.colorScheme.surface) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    OutlinedTextField(
                        value = searchQuery,
                        onValueChange = { searchQuery = it },
                        placeholder = {
                            Text(
                                text = "按文件名搜索传输记录",
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        },
                        leadingIcon = {
                            Icon(
                                imageVector = Icons.Rounded.Search,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(18.dp),
                            )
                        },
                        trailingIcon = {
                            if (searchQuery.isNotEmpty()) {
                                IconButton(onClick = { searchQuery = "" }) {
                                    Icon(
                                        imageVector = Icons.Rounded.Close,
                                        contentDescription = "清除搜索",
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        },
                        singleLine = true,
                        shape = RoundedCornerShape(12.dp),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = MaterialTheme.colorScheme.primary,
                            unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                            focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f),
                            unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                        ),
                        modifier = Modifier.weight(1f),
                    )
                    Box {
                        IconButton(
                            enabled = endedCount > 0 && !clearingBusy,
                            onClick = { showCleanupMenu = true },
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteSweep,
                                contentDescription = "清理记录",
                                tint = if (endedCount > 0) {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f)
                                },
                            )
                        }
                        DropdownMenu(
                            expanded = showCleanupMenu,
                            onDismissRequest = { showCleanupMenu = false },
                        ) {
                            DropdownMenuItem(
                                text = { Text("清理已完成记录") },
                                onClick = {
                                    showCleanupMenu = false
                                    confirmClearScope = FfiTransferCleanupScope.DONE
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("清理失败与已取消") },
                                onClick = {
                                    showCleanupMenu = false
                                    confirmClearScope = FfiTransferCleanupScope.FAILED_AND_CANCELED
                                },
                            )
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = "清空全部历史记录",
                                        color = MaterialTheme.reteColors.statusBusyText,
                                    )
                                },
                                onClick = {
                                    showCleanupMenu = false
                                    confirmClearScope = FfiTransferCleanupScope.ALL_ENDED
                                },
                            )
                        }
                    }
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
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
        }
        HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

        if (sorted.isEmpty()) {
            EmptyStateView(
                icon = if (searchQuery.isNotBlank()) Icons.Rounded.Search else Icons.Rounded.SwapVert,
                title = when {
                    searchQuery.isNotBlank() -> "未找到匹配的传输记录"
                    filter == TransferFilter.All -> "暂无传输记录"
                    filter == TransferFilter.Active -> "当前没有进行中的传输"
                    else -> "暂无已完成的文件"
                },
                subtitle = if (searchQuery.isNotBlank()) {
                    "请尝试其他文件名关键词。"
                } else {
                    "超过 ${autoLimitMb} MB 的大文件会先显示下载卡片，点击后再下载，并支持断点续传。"
                },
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
                        localExists = uiState.transferLocalExists[transfer.transferId] == true,
                        isPrompted = transfer.transferId in uiState.promptedTransferIds,
                        isDismissed = transfer.transferId in uiState.dismissedTransferIds,
                        speedBps = speedById[transfer.transferId],
                        isBusy = busy,
                        isSaving = transfer.localPath in savingPaths,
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
                        onReject = {
                            runGuarded(transfer.transferId) {
                                ReteEngineHolder.rejectIncomingFile(transfer.transferId)
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "忽略失败，请重试"),
                                            Toast.LENGTH_SHORT,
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
                                    ReteEngineHolder.refreshTransfersAsync()
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "无法打开文件"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                        },
                        onSaveToDownloads = {
                            val path = transfer.localPath
                            if (path !in savingPaths) {
                                savingPaths = savingPaths + path
                                scope.launch {
                                    try {
                                        val res = withContext(Dispatchers.IO) {
                                            FileUriHelper.saveFileToDownloads(context, path, transfer.fileName)
                                        }
                                        res.onSuccess { msg ->
                                            Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
                                        }.onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "保存到本地失败"),
                                                Toast.LENGTH_LONG,
                                            ).show()
                                        }
                                    } finally {
                                        savingPaths = savingPaths - path
                                    }
                                }
                            }
                        },
                        onSaveAs = {
                            val path = transfer.localPath
                            if (path !in savingPaths) {
                                val fallbackName = java.io.File(path).name
                                val guessedMime = FileUriHelper.guessMimeType(transfer.fileName).let { mime ->
                                    if (mime == "*/*") FileUriHelper.guessMimeType(fallbackName) else mime
                                }
                                val (displayName, _) = com.limes.android.core.resolveExportFileNameAndMime(
                                    preferredFileName = transfer.fileName,
                                    fallbackFileName = fallbackName,
                                    guessedMime = guessedMime,
                                )
                                pendingSaveAsTarget = path to displayName
                                saveAsLauncher.launch(displayName)
                            }
                        },
                        onShare = {
                            FileUriHelper.shareFileWithSystemSheet(context, transfer.localPath)
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "无法分享文件"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                        },
                        onDeleteRecord = {
                            confirmDeleteTransfer = transfer
                        },
                    )
                }
            }
        }
    }

    confirmDeleteTransfer?.let { target ->
        AlertDialog(
            onDismissRequest = { confirmDeleteTransfer = null },
            title = { Text("删除传输记录") },
            text = {
                Text("确认移除「${target.fileName}」的传输记录？仅删除记录，不会删除已保存到本地的文件。")
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmDeleteTransfer = null
                        runGuarded(target.transferId) {
                            ReteEngineHolder.deleteTransferRecord(target.transferId)
                                .onSuccess { removed ->
                                    if (removed) {
                                        Toast.makeText(context, "已删除记录", Toast.LENGTH_SHORT).show()
                                    }
                                }
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "删除失败，请重试"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                        }
                    },
                ) {
                    Text("删除记录", color = MaterialTheme.reteColors.statusBusyText)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmDeleteTransfer = null }) { Text("取消") }
            },
        )
    }

    confirmClearScope?.let { scopeKind ->
        val label = when (scopeKind) {
            FfiTransferCleanupScope.DONE -> "已完成的传输记录"
            FfiTransferCleanupScope.FAILED_AND_CANCELED -> "失败与已取消的记录"
            FfiTransferCleanupScope.ALL_ENDED -> "全部已结束的历史记录"
        }
        AlertDialog(
            onDismissRequest = { if (!clearingBusy) confirmClearScope = null },
            title = { Text("清理传输记录") },
            text = {
                Text("将清理「$label」。进行中的传输任务会被完整保留，已保存的本地文件不会被删除。")
            },
            confirmButton = {
                TextButton(
                    enabled = !clearingBusy,
                    onClick = {
                        clearingBusy = true
                        scope.launch {
                            ReteEngineHolder.clearTransferRecords(scopeKind)
                                .onSuccess { count ->
                                    Toast.makeText(context, "已清理 $count 条记录", Toast.LENGTH_SHORT).show()
                                }
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "清理失败，请重试"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                            clearingBusy = false
                            confirmClearScope = null
                        }
                    },
                ) {
                    Text("确认清理", color = MaterialTheme.reteColors.statusBusyText)
                }
            },
            dismissButton = {
                TextButton(enabled = !clearingBusy, onClick = { confirmClearScope = null }) {
                    Text("取消")
                }
            },
        )
    }
}

@Composable
private fun TransferRecordCard(
    transfer: FfiTransfer,
    localExists: Boolean,
    isPrompted: Boolean,
    isDismissed: Boolean,
    speedBps: Double?,
    isBusy: Boolean,
    isSaving: Boolean,
    onAcceptPull: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onReject: () -> Unit,
    onCancel: () -> Unit,
    onOpen: () -> Unit,
    onSaveToDownloads: () -> Unit,
    onSaveAs: () -> Unit,
    onShare: () -> Unit,
    onDeleteRecord: () -> Unit,
) {
    var showMoreMenu by remember { mutableStateOf(false) }
    val colors = MaterialTheme.reteColors
    val isSend = transfer.direction == FfiTransferDirection.SEND
    val total = transfer.totalSize.toLong().coerceAtLeast(0L)
    val done = transfer.transferred.toLong().coerceIn(0L, if (total > 0L) total else Long.MAX_VALUE)
    val progress = if (total > 0L) (done.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f
    val pct = (progress * 100f).toInt().coerceIn(0, 100)
    val cardKind = classifyAndroidTransferCard(
        isSend = isSend,
        isDone = transfer.state == FfiTransferState.DONE,
        isPendingManual = transfer.state == FfiTransferState.PENDING_MANUAL,
        localPath = transfer.localPath,
        localExists = localExists,
        isPrompted = isPrompted,
        isDismissed = isDismissed,
    )

    val (stateText, stateColor) = when {
        cardKind == AndroidTransferCardKind.ASK_OFFER -> "待确认" to colors.statusAwayText
        cardKind == AndroidTransferCardKind.ON_DEMAND_SYNC -> "按需下载" to MaterialTheme.colorScheme.primary
        cardKind == AndroidTransferCardKind.REDOWNLOAD -> "本地已移除" to MaterialTheme.colorScheme.onSurfaceVariant
        transfer.state == FfiTransferState.PENDING_MANUAL -> "待下载" to MaterialTheme.colorScheme.primary
        transfer.state == FfiTransferState.QUEUED -> "等待中" to colors.statusAwayText
        transfer.state == FfiTransferState.TRANSFERRING -> (if (isSend) "发送中" else "接收中") to MaterialTheme.colorScheme.primary
        transfer.state == FfiTransferState.PAUSED -> "已暂停" to colors.statusAwayText
        transfer.state == FfiTransferState.DONE -> "已完成" to colors.statusOnlineText
        transfer.state == FfiTransferState.FAILED -> "已中断" to colors.statusBusyText
        else -> "已取消" to MaterialTheme.colorScheme.onSurfaceVariant
    }

    val showProgressBar = when (transfer.state) {
        FfiTransferState.QUEUED,
        FfiTransferState.TRANSFERRING,
        FfiTransferState.PAUSED,
        -> true
        FfiTransferState.FAILED -> total > 0L && done > 0L
        else -> false
    }

    val isEnded = transfer.state == FfiTransferState.DONE ||
        transfer.state == FfiTransferState.FAILED ||
        transfer.state == FfiTransferState.CANCELED

    val hasActions = when (transfer.state) {
        FfiTransferState.PENDING_MANUAL,
        FfiTransferState.QUEUED,
        FfiTransferState.TRANSFERRING,
        FfiTransferState.PAUSED,
        FfiTransferState.FAILED,
        FfiTransferState.DONE,
        FfiTransferState.CANCELED,
        -> true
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
                    when {
                        cardKind == AndroidTransferCardKind.ASK_OFFER -> {
                            TextButton(enabled = !isBusy, onClick = onReject) {
                                Text("忽略", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            Spacer(modifier = Modifier.width(4.dp))
                            TextButton(enabled = !isBusy, onClick = onAcceptPull) {
                                Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(17.dp))
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("接收")
                            }
                        }

                        cardKind == AndroidTransferCardKind.ON_DEMAND_SYNC -> {
                            Text(
                                text = "已同步记录",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(enabled = !isBusy, onClick = onAcceptPull) {
                                Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(17.dp))
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("下载")
                            }
                        }

                        cardKind == AndroidTransferCardKind.REDOWNLOAD -> {
                            IconButton(
                                enabled = !isBusy,
                                onClick = onDeleteRecord,
                                modifier = Modifier.size(36.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.DeleteOutline,
                                    contentDescription = "删除记录",
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            TextButton(enabled = !isBusy, onClick = onAcceptPull) {
                                Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(17.dp))
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("重新下载")
                            }
                        }

                        transfer.state == FfiTransferState.QUEUED ||
                            transfer.state == FfiTransferState.TRANSFERRING -> {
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

                        transfer.state == FfiTransferState.PAUSED ||
                            transfer.state == FfiTransferState.FAILED -> {
                            if (isEnded) {
                                IconButton(
                                    enabled = !isBusy,
                                    onClick = onDeleteRecord,
                                    modifier = Modifier.size(36.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.DeleteOutline,
                                        contentDescription = "删除记录",
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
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

                        transfer.state == FfiTransferState.DONE -> {
                            if (isEnded) {
                                IconButton(
                                    enabled = !isBusy,
                                    onClick = onDeleteRecord,
                                    modifier = Modifier.size(36.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.DeleteOutline,
                                        contentDescription = "删除记录",
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                            if (localExists && transfer.localPath.isNotBlank()) {
                                Box {
                                    IconButton(
                                        enabled = !isBusy && !isSaving,
                                        onClick = { showMoreMenu = true },
                                        modifier = Modifier.size(36.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Rounded.MoreVert,
                                            contentDescription = "更多操作",
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                    DropdownMenu(
                                        expanded = showMoreMenu,
                                        onDismissRequest = { showMoreMenu = false },
                                    ) {
                                        DropdownMenuItem(
                                            text = { Text("另存为…") },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.SaveAlt,
                                                    contentDescription = null,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            },
                                            onClick = {
                                                showMoreMenu = false
                                                onSaveAs()
                                            },
                                        )
                                        DropdownMenuItem(
                                            text = { Text("分享") },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.Share,
                                                    contentDescription = null,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            },
                                            onClick = {
                                                showMoreMenu = false
                                                onShare()
                                            },
                                        )
                                    }
                                }
                                TextButton(
                                    enabled = !isBusy && !isSaving,
                                    onClick = onSaveToDownloads,
                                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                                ) {
                                    if (isSaving) {
                                        CircularProgressIndicator(
                                            modifier = Modifier.size(14.dp),
                                            strokeWidth = 1.75.dp,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    } else {
                                        Icon(
                                            imageVector = Icons.Rounded.SaveAlt,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(16.dp),
                                        )
                                    }
                                    Spacer(modifier = Modifier.width(4.dp))
                                    Text(
                                        text = if (isSaving) "保存中" else "保存本地",
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                    )
                                }
                                TextButton(
                                    onClick = onOpen,
                                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                                ) {
                                    Icon(Icons.Rounded.FolderOpen, contentDescription = null, modifier = Modifier.size(17.dp))
                                    Spacer(modifier = Modifier.width(4.dp))
                                    Text("打开文件", maxLines = 1)
                                }
                            }
                        }

                        transfer.state == FfiTransferState.CANCELED -> {
                            TextButton(enabled = !isBusy, onClick = onDeleteRecord) {
                                Icon(
                                    imageVector = Icons.Rounded.DeleteOutline,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("删除记录", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
        }
    }
}
