package com.limes.android.ui.components

import android.graphics.Bitmap
import android.widget.Toast
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.limes.android.core.FileUriHelper
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

data class GalleryImageItem(
    val filePath: String,
    val title: String,
)

private sealed interface ViewerLoadState {
    data object Loading : ViewerLoadState
    data class Loaded(val bitmap: Bitmap) : ViewerLoadState
    data object Error : ViewerLoadState
}

@Composable
fun ImageViewerDialog(
    filePath: String,
    title: String,
    onDismiss: () -> Unit,
) {
    ImageViewerDialog(
        images = listOf(GalleryImageItem(filePath = filePath, title = title)),
        initialIndex = 0,
        onDismiss = onDismiss,
    )
}

@Composable
fun ImageViewerDialog(
    images: List<GalleryImageItem>,
    initialIndex: Int = 0,
    onDismiss: () -> Unit,
) {
    if (images.isEmpty()) {
        LaunchedEffect(Unit) { onDismiss() }
        return
    }

    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val safeInitial = initialIndex.coerceIn(0, images.lastIndex)
    val pagerState = rememberPagerState(initialPage = safeInitial, pageCount = { images.size })
    var currentPageScale by remember { mutableFloatStateOf(1f) }
    var currentPageLoaded by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }

    LaunchedEffect(pagerState.currentPage) {
        currentPageScale = 1f
        currentPageLoaded = false
    }

    val currentIndex = pagerState.currentPage.coerceIn(0, images.lastIndex)
    val currentItem = images[currentIndex]

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(Color.Black),
        ) {
            HorizontalPager(
                state = pagerState,
                userScrollEnabled = images.size > 1 && currentPageScale <= 1.02f,
                key = { index -> "${index}_${images[index].filePath}" },
                modifier = Modifier.fillMaxSize(),
            ) { pageIndex ->
                val item = images[pageIndex]
                val isActivePage = pagerState.currentPage == pageIndex
                GalleryImagePage(
                    item = item,
                    isActivePage = isActivePage,
                    onScaleChanged = { newScale ->
                        if (isActivePage) currentPageScale = newScale
                    },
                    onLoadedChanged = { loaded ->
                        if (isActivePage) currentPageLoaded = loaded
                    },
                    onDismiss = onDismiss,
                )
            }

            // Top overlay bar with balanced spacing and ellipsis-safe title / counter pill
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(horizontal = 12.dp, vertical = 10.dp)
                    .align(Alignment.TopCenter),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.48f),
                ) {
                    IconButton(onClick = onDismiss) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "关闭",
                            tint = Color.White,
                        )
                    }
                }
                Box(
                    modifier = Modifier.weight(1f),
                    contentAlignment = Alignment.Center,
                ) {
                    Surface(
                        shape = CircleShape,
                        color = Color.Black.copy(alpha = 0.48f),
                    ) {
                        if (images.size > 1) {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                            ) {
                                Text(
                                    text = "${currentIndex + 1} / ${images.size}",
                                    color = Color.White,
                                    style = MaterialTheme.typography.labelLarge,
                                    maxLines = 1,
                                )
                                if (currentItem.title.isNotBlank()) {
                                    Text(
                                        text = currentItem.title,
                                        color = Color.White.copy(alpha = 0.72f),
                                        style = MaterialTheme.typography.labelSmall,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        } else {
                            Text(
                                text = currentItem.title.ifBlank { "图片预览" },
                                color = Color.White,
                                style = MaterialTheme.typography.labelLarge,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                            )
                        }
                    }
                }
                Surface(
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.48f),
                ) {
                    IconButton(
                        enabled = !saving,
                        onClick = {
                            if (saving) return@IconButton
                            val targetPath = currentItem.filePath
                            saving = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    FileUriHelper.saveImageToGallery(context, targetPath)
                                }
                                saving = false
                                res.onSuccess { msg ->
                                    Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
                                }.onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "保存失败，请检查存储空间"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                            }
                        },
                    ) {
                        if (saving) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = Color.White,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Rounded.Download,
                                contentDescription = "保存到相册",
                                tint = Color.White,
                            )
                        }
                    }
                }
                Surface(
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.48f),
                ) {
                    IconButton(onClick = {
                        FileUriHelper.shareFileWithSystemSheet(context, currentItem.filePath)
                            .onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "分享失败，请重试"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                    }) {
                        Icon(
                            imageVector = Icons.Rounded.Share,
                            contentDescription = "分享图片",
                            tint = Color.White,
                        )
                    }
                }
            }

            if (currentPageLoaded) {
                val hintText = when {
                    currentPageScale > 1.05f -> "${(currentPageScale * 100f).roundToInt()}% · 双击还原"
                    images.size > 1 -> "左右滑动切换 · 双指缩放 · 轻触退出"
                    else -> "双指缩放 · 双击放大 · 轻触退出"
                }
                Surface(
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.45f),
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .navigationBarsPadding()
                        .padding(bottom = 16.dp),
                ) {
                    Text(
                        text = hintText,
                        color = Color.White.copy(alpha = 0.8f),
                        style = MaterialTheme.typography.labelSmall,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun GalleryImagePage(
    item: GalleryImageItem,
    isActivePage: Boolean,
    onScaleChanged: (Float) -> Unit,
    onLoadedChanged: (Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    var loadState by remember(item.filePath) { mutableStateOf<ViewerLoadState>(ViewerLoadState.Loading) }
    var scale by remember(item.filePath) { mutableFloatStateOf(1f) }
    var offset by remember(item.filePath) { mutableStateOf(Offset.Zero) }
    var viewportSize by remember { mutableStateOf(IntSize.Zero) }

    LaunchedEffect(item.filePath) {
        loadState = ViewerLoadState.Loading
        scale = 1f
        offset = Offset.Zero
        val decoded = withContext(Dispatchers.IO) {
            SafeBitmapLoader.loadViewerBitmap(item.filePath, SafeBitmapLoader.VIEWER_MAX_DIM_PX)
        }
        loadState = if (decoded != null) ViewerLoadState.Loaded(decoded) else ViewerLoadState.Error
        onLoadedChanged(decoded != null)
    }

    LaunchedEffect(isActivePage) {
        if (!isActivePage) {
            scale = 1f
            offset = Offset.Zero
        } else {
            onScaleChanged(scale)
            onLoadedChanged(loadState is ViewerLoadState.Loaded)
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .onSizeChanged { viewportSize = it },
    ) {
        when (val state = loadState) {
            ViewerLoadState.Loading -> {
                Column(
                    modifier = Modifier.align(Alignment.Center),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    CircularProgressIndicator(
                        color = Color.White.copy(alpha = 0.85f),
                        strokeWidth = 2.5.dp,
                        modifier = Modifier.size(32.dp),
                    )
                    Text(
                        text = "正在加载图片…",
                        color = Color.White.copy(alpha = 0.72f),
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }

            ViewerLoadState.Error -> {
                Column(
                    modifier = Modifier
                        .align(Alignment.Center)
                        .padding(horizontal = 32.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.BrokenImage,
                        contentDescription = null,
                        tint = Color.White.copy(alpha = 0.65f),
                        modifier = Modifier.size(44.dp),
                    )
                    Text(
                        text = "无法预览该图片",
                        color = Color.White.copy(alpha = 0.9f),
                        style = MaterialTheme.typography.titleSmall,
                    )
                    Text(
                        text = "文件可能已损坏、被移动或格式不受支持",
                        color = Color.White.copy(alpha = 0.65f),
                        style = MaterialTheme.typography.bodySmall,
                        textAlign = TextAlign.Center,
                    )
                }
            }

            is ViewerLoadState.Loaded -> {
                val rawBmp = state.bitmap
                val imageBitmap = remember(rawBmp) { rawBmp.asImageBitmap() }

                fun clampedOffset(targetX: Float, targetY: Float, targetScale: Float): Offset {
                    val bounds = SafeBitmapLoader.computePanBounds(
                        imageWidth = rawBmp.width,
                        imageHeight = rawBmp.height,
                        viewportWidth = viewportSize.width.toFloat(),
                        viewportHeight = viewportSize.height.toFloat(),
                        scale = targetScale,
                    )
                    val (cx, cy) = SafeBitmapLoader.clampPanOffset(targetX, targetY, bounds)
                    return Offset(cx, cy)
                }

                Image(
                    bitmap = imageBitmap,
                    contentDescription = item.title,
                    contentScale = ContentScale.Fit,
                    modifier = Modifier
                        .fillMaxSize()
                        .pointerInput(rawBmp, viewportSize) {
                            detectTapGestures(
                                onDoubleTap = { tapOffset ->
                                    if (scale > 1.2f) {
                                        scale = 1f
                                        offset = Offset.Zero
                                        onScaleChanged(1f)
                                    } else {
                                        val targetScale = 2.5f
                                        val centerX = viewportSize.width / 2f
                                        val centerY = viewportSize.height / 2f
                                        val dx = (centerX - tapOffset.x) * (targetScale - 1f)
                                        val dy = (centerY - tapOffset.y) * (targetScale - 1f)
                                        scale = targetScale
                                        offset = clampedOffset(dx, dy, targetScale)
                                        onScaleChanged(targetScale)
                                    }
                                },
                                onTap = {
                                    if (scale <= 1.05f) onDismiss()
                                },
                            )
                        }
                        .pointerInput(rawBmp, viewportSize) {
                            awaitEachGesture {
                                awaitFirstDown(requireUnconsumed = false)
                                do {
                                    val event = awaitPointerEvent()
                                    val pressedCount = event.changes.count { it.pressed }
                                    if (pressedCount >= 2) {
                                        val zoomChange = event.calculateZoom()
                                        val panChange = event.calculatePan()
                                        if (zoomChange != 1f || panChange != Offset.Zero) {
                                            val nextScale = (scale * zoomChange).coerceIn(1f, 5f)
                                            val nextOffset = if (nextScale > 1.01f) {
                                                clampedOffset(offset.x + panChange.x, offset.y + panChange.y, nextScale)
                                            } else {
                                                Offset.Zero
                                            }
                                            scale = nextScale
                                            offset = nextOffset
                                            onScaleChanged(nextScale)
                                            event.changes.forEach { change ->
                                                if (change.positionChanged()) change.consume()
                                            }
                                        }
                                    } else if (scale > 1.02f) {
                                        val panChange = event.calculatePan()
                                        if (panChange != Offset.Zero) {
                                            offset = clampedOffset(offset.x + panChange.x, offset.y + panChange.y, scale)
                                            event.changes.forEach { change ->
                                                if (change.positionChanged()) change.consume()
                                            }
                                        }
                                    }
                                } while (event.changes.any { it.pressed })
                            }
                        }
                        .graphicsLayer {
                            scaleX = scale
                            scaleY = scale
                            translationX = offset.x
                            translationY = offset.y
                        },
                )
            }
        }
    }
}
