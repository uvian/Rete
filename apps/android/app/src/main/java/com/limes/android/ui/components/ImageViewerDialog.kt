package com.limes.android.ui.components

import android.graphics.Bitmap
import android.widget.Toast
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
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
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var loadState by remember(filePath) { mutableStateOf<ViewerLoadState>(ViewerLoadState.Loading) }
    var scale by remember(filePath) { mutableFloatStateOf(1f) }
    var offset by remember(filePath) { mutableStateOf(Offset.Zero) }
    var viewportSize by remember { mutableStateOf(IntSize.Zero) }
    var saving by remember { mutableStateOf(false) }

    LaunchedEffect(filePath) {
        loadState = ViewerLoadState.Loading
        scale = 1f
        offset = Offset.Zero
        val decoded = withContext(Dispatchers.IO) {
            SafeBitmapLoader.loadViewerBitmap(filePath, SafeBitmapLoader.VIEWER_MAX_DIM_PX)
        }
        loadState = if (decoded != null) ViewerLoadState.Loaded(decoded) else ViewerLoadState.Error
    }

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
                .background(Color.Black)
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
                        contentDescription = title,
                        contentScale = ContentScale.Fit,
                        modifier = Modifier
                            .fillMaxSize()
                            .pointerInput(rawBmp, viewportSize) {
                                detectTapGestures(
                                    onDoubleTap = { tapOffset ->
                                        if (scale > 1.2f) {
                                            scale = 1f
                                            offset = Offset.Zero
                                        } else {
                                            val targetScale = 2.5f
                                            val centerX = viewportSize.width / 2f
                                            val centerY = viewportSize.height / 2f
                                            val dx = (centerX - tapOffset.x) * (targetScale - 1f)
                                            val dy = (centerY - tapOffset.y) * (targetScale - 1f)
                                            scale = targetScale
                                            offset = clampedOffset(dx, dy, targetScale)
                                        }
                                    },
                                    onTap = {
                                        if (scale <= 1.05f) onDismiss()
                                    },
                                )
                            }
                            .pointerInput(rawBmp, viewportSize) {
                                detectTransformGestures { _, pan, zoom, _ ->
                                    val nextScale = (scale * zoom).coerceIn(1f, 5f)
                                    val nextOffset = if (nextScale > 1.01f) {
                                        clampedOffset(offset.x + pan.x, offset.y + pan.y, nextScale)
                                    } else {
                                        Offset.Zero
                                    }
                                    scale = nextScale
                                    offset = nextOffset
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

            // Top overlay bar with balanced spacing and ellipsis-safe title pill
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
                        Text(
                            text = title.ifBlank { "图片预览" },
                            color = Color.White,
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                        )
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
                            saving = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    FileUriHelper.saveImageToGallery(context, filePath)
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
                        FileUriHelper.shareFileWithSystemSheet(context, filePath)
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

            if (loadState is ViewerLoadState.Loaded) {
                val hintText = if (scale > 1.05f) {
                    "${(scale * 100f).roundToInt()}% · 双击还原"
                } else {
                    "双指缩放 · 双击放大 · 轻触退出"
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
