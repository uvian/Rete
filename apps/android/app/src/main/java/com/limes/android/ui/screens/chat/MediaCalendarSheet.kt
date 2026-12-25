package com.limes.android.ui.screens.chat

import android.graphics.Bitmap
import android.widget.Toast
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.CalendarMonth
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiMediaItem
import com.limes.android.ffi.FfiMediaKindFilter
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.GalleryImageItem
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.screens.buildCalendarMonthGrid
import com.limes.android.ui.screens.localTzOffsetMinutes
import com.limes.android.ui.screens.shiftYearMonth
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.time.LocalDate

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ConversationMediaCalendarSheet(
    convId: String,
    onDismiss: () -> Unit,
    onOpenImage: (images: List<GalleryImageItem>, initialIndex: Int) -> Unit,
    onJumpToDate: (year: Int, month: Int, day: Int) -> Unit,
) {
    var selectedTab by remember { mutableIntStateOf(0) } // 0 = media, 1 = calendar

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(bottom = 16.dp),
        ) {
            Text(
                text = "文件与聊天记录",
                style = MaterialTheme.typography.titleLarge,
                modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
            )
            SecondaryTabRow(
                selectedTabIndex = selectedTab,
                containerColor = MaterialTheme.colorScheme.surface,
            ) {
                Tab(
                    selected = selectedTab == 0,
                    onClick = { selectedTab = 0 },
                    text = { Text("图片 / 文件", maxLines = 1) },
                )
                Tab(
                    selected = selectedTab == 1,
                    onClick = { selectedTab = 1 },
                    text = { Text("按日期查找", maxLines = 1) },
                )
            }
            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

            if (selectedTab == 0) {
                MediaWallTabContent(
                    convId = convId,
                    onOpenImage = onOpenImage,
                )
            } else {
                CalendarJumpTabContent(
                    convId = convId,
                    onSelectDay = { year, month, day ->
                        onJumpToDate(year, month, day)
                    },
                )
            }
        }
    }
}

@Composable
private fun MediaWallTabContent(
    convId: String,
    onOpenImage: (images: List<GalleryImageItem>, initialIndex: Int) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var kind by remember { mutableStateOf(FfiMediaKindFilter.IMAGES) }
    var items by remember { mutableStateOf<List<FfiMediaItem>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var busyTransferIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var reloadNonce by remember { mutableIntStateOf(0) }

    LaunchedEffect(convId, kind, reloadNonce) {
        loading = true
        items = ReteEngineHolder.queryConversationMedia(convId, kind, limit = 120u, offset = 0u)
            .getOrDefault(emptyList())
        loading = false
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(420.dp)
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(
                selected = kind == FfiMediaKindFilter.IMAGES,
                onClick = { kind = FfiMediaKindFilter.IMAGES },
                label = { Text("图片") },
                colors = FilterChipDefaults.filterChipColors(
                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                    selectedLabelColor = MaterialTheme.reteColors.brandText,
                ),
            )
            FilterChip(
                selected = kind == FfiMediaKindFilter.FILES,
                onClick = { kind = FfiMediaKindFilter.FILES },
                label = { Text("文件") },
                colors = FilterChipDefaults.filterChipColors(
                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                    selectedLabelColor = MaterialTheme.reteColors.brandText,
                ),
            )
        }

        when {
            loading -> {
                Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(24.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }

            items.isEmpty() -> {
                EmptyStateView(
                    icon = if (kind == FfiMediaKindFilter.IMAGES) Icons.Rounded.Image else Icons.Rounded.Description,
                    title = if (kind == FfiMediaKindFilter.IMAGES) "暂无图片记录" else "暂无文件记录",
                    subtitle = "本会话中收发过的内容会自动汇总到这里。",
                )
            }

            kind == FfiMediaKindFilter.IMAGES -> {
                LazyVerticalGrid(
                    columns = GridCells.Fixed(3),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.fillMaxSize(),
                ) {
                    items(items, key = { it.transfer.transferId }) { item ->
                        val tr = item.transfer
                        val isBusy = tr.transferId in busyTransferIds
                        MediaImageGridTile(
                            item = item,
                            busy = isBusy,
                            onOpen = { path ->
                                scope.launch {
                                    val (gallery, targetIdx) = withContext(Dispatchers.IO) {
                                        val valid = items.mapNotNull { entry ->
                                            val entryTr = entry.transfer
                                            if (entryTr.state == FfiTransferState.DONE &&
                                                entryTr.localPath.isNotBlank() &&
                                                File(entryTr.localPath).isFile
                                            ) {
                                                GalleryImageItem(
                                                    filePath = entryTr.localPath,
                                                    title = entryTr.fileName,
                                                )
                                            } else {
                                                null
                                            }
                                        }.distinctBy { it.filePath }
                                        val idx = valid.indexOfFirst { it.filePath == path }
                                        if (idx >= 0) {
                                            valid to idx
                                        } else {
                                            listOf(GalleryImageItem(filePath = path, title = tr.fileName)) to 0
                                        }
                                    }
                                    onOpenImage(gallery, targetIdx)
                                }
                            },
                            onPull = {
                                if (isBusy) return@MediaImageGridTile
                                busyTransferIds = busyTransferIds + tr.transferId
                                scope.launch {
                                    ReteEngineHolder.acceptIncomingFile(tr.transferId)
                                        .onSuccess {
                                            Toast.makeText(context, "已开始下载图片", Toast.LENGTH_SHORT).show()
                                            reloadNonce++
                                        }
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "下载失败"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                    busyTransferIds = busyTransferIds - tr.transferId
                                }
                            },
                        )
                    }
                }
            }

            else -> {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(items, key = { it.transfer.transferId }) { item ->
                        val tr = item.transfer
                        val isDone = tr.state == FfiTransferState.DONE && tr.localPath.isNotBlank()
                        val isPending = tr.state == FfiTransferState.PENDING_MANUAL
                        val isBusy = tr.transferId in busyTransferIds
                        SectionCard {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable(enabled = isDone) {
                                        FileUriHelper.openFileWithSystemApp(context, tr.localPath)
                                            .onFailure { err ->
                                                Toast.makeText(
                                                    context,
                                                    ErrorHumanizer.humanize(err, "无法打开文件"),
                                                    Toast.LENGTH_SHORT,
                                                ).show()
                                            }
                                    }
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Surface(
                                    shape = RoundedCornerShape(8.dp),
                                    color = MaterialTheme.colorScheme.primaryContainer,
                                    modifier = Modifier.size(36.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Description,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.padding(8.dp),
                                    )
                                }
                                Spacer(modifier = Modifier.width(10.dp))
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text(
                                        text = tr.fileName,
                                        style = MaterialTheme.typography.titleSmall,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = "${formatBytes(tr.totalSize.toLong().coerceAtLeast(0L))} · ${formatShortTime(item.createdAtMs)}",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                when {
                                    isDone -> Icon(
                                        imageVector = Icons.Rounded.FolderOpen,
                                        contentDescription = "打开文件",
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    isPending -> TextButton(
                                        enabled = !isBusy,
                                        onClick = {
                                            busyTransferIds = busyTransferIds + tr.transferId
                                            scope.launch {
                                                ReteEngineHolder.acceptIncomingFile(tr.transferId)
                                                    .onSuccess {
                                                        Toast.makeText(context, "已开始下载", Toast.LENGTH_SHORT).show()
                                                        reloadNonce++
                                                    }
                                                    .onFailure { err ->
                                                        Toast.makeText(
                                                            context,
                                                            ErrorHumanizer.humanize(err, "下载失败"),
                                                            Toast.LENGTH_SHORT,
                                                        ).show()
                                                    }
                                                busyTransferIds = busyTransferIds - tr.transferId
                                            }
                                        },
                                    ) { Text("下载") }
                                    else -> Text(
                                        text = when (tr.state) {
                                            FfiTransferState.TRANSFERRING -> "传输中"
                                            FfiTransferState.PAUSED -> "已暂停"
                                            FfiTransferState.FAILED -> "已中断"
                                            FfiTransferState.CANCELED -> "已取消"
                                            else -> "未就绪"
                                        },
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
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
private fun MediaImageGridTile(
    item: FfiMediaItem,
    busy: Boolean,
    onOpen: (String) -> Unit,
    onPull: () -> Unit,
) {
    val tr = item.transfer
    val path = tr.localPath.takeIf { tr.state == FfiTransferState.DONE && it.isNotBlank() }
    var bmp by remember(path) { mutableStateOf<Bitmap?>(null) }
    var loaded by remember(path) { mutableStateOf(path == null) }

    LaunchedEffect(path) {
        if (path == null) {
            bmp = null
            loaded = true
            return@LaunchedEffect
        }
        loaded = false
        bmp = withContext(Dispatchers.IO) {
            if (File(path).isFile) SafeBitmapLoader.loadThumbnail(path, maxDimPx = 384) else null
        }
        loaded = true
    }

    Box(
        modifier = Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(8.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f))
            .clickable(enabled = !busy && (bmp != null || tr.state == FfiTransferState.PENDING_MANUAL)) {
                if (bmp != null && path != null) {
                    onOpen(path)
                } else if (tr.state == FfiTransferState.PENDING_MANUAL) {
                    onPull()
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        val bitmap = bmp
        when {
            bitmap != null -> {
                val img = remember(bitmap) { bitmap.asImageBitmap() }
                Image(
                    bitmap = img,
                    contentDescription = tr.fileName,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            }
            !loaded -> CircularProgressIndicator(
                modifier = Modifier.size(18.dp),
                strokeWidth = 2.dp,
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
            )
            tr.state == FfiTransferState.PENDING_MANUAL -> Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Download,
                    contentDescription = "下载图片",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
                Text("下载", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
            }
            else -> Icon(
                imageVector = Icons.Rounded.BrokenImage,
                contentDescription = "图片不可用",
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

private val WEEKDAY_HEADERS = listOf("一", "二", "三", "四", "五", "六", "日")

@Composable
private fun CalendarJumpTabContent(
    convId: String,
    onSelectDay: (year: Int, month: Int, day: Int) -> Unit,
) {
    val today = remember { LocalDate.now() }
    var displayYear by remember { mutableIntStateOf(today.year) }
    var displayMonth by remember { mutableIntStateOf(today.monthValue) }
    var activeDays by remember { mutableStateOf<Set<Int>>(emptySet()) }
    var loading by remember { mutableStateOf(true) }

    val grid = remember(displayYear, displayMonth) {
        buildCalendarMonthGrid(displayYear, displayMonth)
    }
    val tzOffsetMinutes = remember { localTzOffsetMinutes() }

    LaunchedEffect(convId, displayYear, displayMonth) {
        loading = true
        activeDays = ReteEngineHolder.listActiveDatesInMonth(
            convId = convId,
            year = displayYear,
            month = displayMonth,
            tzOffsetMinutes = tzOffsetMinutes,
        ).getOrDefault(emptyList()).map { it.toInt() }.toSet()
        loading = false
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 340.dp)
            .padding(horizontal = 20.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            IconButton(
                onClick = {
                    val (y, m) = shiftYearMonth(displayYear, displayMonth, -1)
                    displayYear = y
                    displayMonth = m
                },
            ) {
                Icon(Icons.AutoMirrored.Rounded.KeyboardArrowLeft, contentDescription = "上个月")
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.CalendarMonth,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = "${displayYear}年${displayMonth}月",
                    style = MaterialTheme.typography.titleMedium,
                )
            }
            val canGoNext = displayYear < today.year || (displayYear == today.year && displayMonth < today.monthValue)
            IconButton(
                enabled = canGoNext,
                onClick = {
                    val (y, m) = shiftYearMonth(displayYear, displayMonth, 1)
                    displayYear = y
                    displayMonth = m
                },
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                    contentDescription = "下个月",
                )
            }
        }

        // Weekday header
        Row(modifier = Modifier.fillMaxWidth()) {
            WEEKDAY_HEADERS.forEach { label ->
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f),
                )
            }
        }

        if (loading) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(220.dp),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(22.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        } else {
            val rowCount = grid.totalCells / 7
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for (row in 0 until rowCount) {
                    Row(modifier = Modifier.fillMaxWidth()) {
                        for (col in 0 until 7) {
                            val cellIndex = row * 7 + col
                            val dayNum = cellIndex - grid.leadingBlanks + 1
                            val isValidDay = dayNum in 1..grid.daysInMonth
                            val hasMessages = isValidDay && dayNum in activeDays
                            val isToday = isValidDay &&
                                displayYear == today.year &&
                                displayMonth == today.monthValue &&
                                dayNum == today.dayOfMonth

                            Box(
                                modifier = Modifier
                                    .weight(1f)
                                    .aspectRatio(1.1f)
                                    .padding(2.dp)
                                    .clip(CircleShape)
                                    .background(
                                        if (hasMessages) {
                                            MaterialTheme.colorScheme.primaryContainer
                                        } else {
                                            MaterialTheme.colorScheme.surface
                                        },
                                    )
                                    .then(
                                        if (isToday) {
                                            Modifier.border(
                                                BorderStroke(1.dp, MaterialTheme.colorScheme.primary),
                                                CircleShape,
                                            )
                                        } else {
                                            Modifier
                                        },
                                    )
                                    .clickable(enabled = hasMessages) {
                                        onSelectDay(displayYear, displayMonth, dayNum)
                                    },
                                contentAlignment = Alignment.Center,
                            ) {
                                if (isValidDay) {
                                    Column(
                                        horizontalAlignment = Alignment.CenterHorizontally,
                                        verticalArrangement = Arrangement.Center,
                                    ) {
                                        Text(
                                            text = dayNum.toString(),
                                            style = MaterialTheme.typography.bodySmall,
                                            fontWeight = if (hasMessages) FontWeight.SemiBold else FontWeight.Normal,
                                            color = when {
                                                hasMessages -> MaterialTheme.reteColors.brandText
                                                isToday -> MaterialTheme.colorScheme.primary
                                                else -> MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)
                                            },
                                        )
                                        if (hasMessages) {
                                            Box(
                                                modifier = Modifier
                                                    .size(4.dp)
                                                    .clip(CircleShape)
                                                    .background(MaterialTheme.colorScheme.primary),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Text(
                text = if (activeDays.isEmpty()) {
                    "本月暂无聊天记录，可切换上个月查看。"
                } else {
                    "本月共有 ${activeDays.size} 天有消息记录，点击高亮日期即可定位当天首条消息。"
                },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 4.dp),
            )
        }
    }
}
