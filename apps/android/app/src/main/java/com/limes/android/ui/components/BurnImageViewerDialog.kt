package com.limes.android.ui.components

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.view.WindowManager
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DeleteForever
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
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
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import com.limes.android.core.BurnMeta
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.max
import kotlin.math.roundToInt

private sealed interface BurnViewerLoadState {
    data object Loading : BurnViewerLoadState
    data class Loaded(val bitmap: Bitmap) : BurnViewerLoadState
    data object Error : BurnViewerLoadState
}

/**
 * Memory-only fullscreen viewer for burn-after-reading images.
 *
 * Security invariants:
 * - Decodes exclusively from in-memory [imageBytes] via [BitmapFactory.decodeByteArray] (never writes
 *   to disk or LRU cache, never exposes a `FileProvider` URI).
 * - Never provides save-to-gallery or share actions.
 * - Explicitly sets [WindowManager.LayoutParams.FLAG_SECURE] on the Compose [Dialog] window itself.
 */
@Composable
fun BurnImageViewerDialog(
    msgId: String,
    imageBytes: ByteArray,
    burnMeta: BurnMeta,
    isMine: Boolean,
    nowMs: Long,
    burning: Boolean,
    onBurnNow: () -> Unit,
    onDismiss: () -> Unit,
) {
    var loadState by remember(msgId, imageBytes) { mutableStateOf<BurnViewerLoadState>(BurnViewerLoadState.Loading) }
    var scale by remember(msgId) { mutableFloatStateOf(1f) }
    var offset by remember(msgId) { mutableStateOf(Offset.Zero) }
    var viewportSize by remember { mutableStateOf(IntSize.Zero) }

    val remainingSecs = burnMeta.remainingSecondsAt(nowMs)
    val isRevealed = burnMeta.revealedAtMs != null
    val isBurned = burnMeta.isEffectivelyBurnedAt(nowMs)

    LaunchedEffect(msgId, imageBytes) {
        loadState = BurnViewerLoadState.Loading
        scale = 1f
        offset = Offset.Zero
        val decoded = withContext(Dispatchers.IO) {
            decodeInMemorySampled(imageBytes, SafeBitmapLoader.VIEWER_MAX_DIM_PX)
        }
        loadState = if (decoded != null) BurnViewerLoadState.Loaded(decoded) else BurnViewerLoadState.Error
    }

    DisposableEffect(msgId) {
        onDispose {
            // Release bitmap reference promptly when closing/burning viewer without racing RenderThread.
            loadState = BurnViewerLoadState.Loading
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        // Compose Dialog creates an independent Android Window; apply FLAG_SECURE directly to it.
        val dialogWindow = (LocalView.current.parent as? DialogWindowProvider)?.window
        DisposableEffect(dialogWindow) {
            dialogWindow?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
            onDispose {}
        }
        SideEffect {
            dialogWindow?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }

        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(Color.Black)
                .onSizeChanged { viewportSize = it },
        ) {
            when (val state = loadState) {
                BurnViewerLoadState.Loading -> {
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
                            text = "正在安全解密预览…",
                            color = Color.White.copy(alpha = 0.72f),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }

                BurnViewerLoadState.Error -> {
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
                            text = "无法显示阅后即焚图片",
                            color = Color.White.copy(alpha = 0.9f),
                            style = MaterialTheme.typography.titleSmall,
                        )
                        Text(
                            text = "图片可能已销毁或格式不受支持",
                            color = Color.White.copy(alpha = 0.65f),
                            style = MaterialTheme.typography.bodySmall,
                            textAlign = TextAlign.Center,
                        )
                    }
                }

                is BurnViewerLoadState.Loaded -> {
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
                        contentDescription = "阅后即焚图片",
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

            // Top security bar: close + live countdown pill + immediate destroy button (no save/share).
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
                    color = Color.Black.copy(alpha = 0.56f),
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
                        color = Color.Black.copy(alpha = 0.56f),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.LocalFireDepartment,
                                contentDescription = null,
                                tint = Color(0xFFFF827D),
                                modifier = Modifier.size(15.dp),
                            )
                            Text(
                                text = when {
                                    isBurned -> "已销毁"
                                    isRevealed -> "${remainingSecs}秒后销毁"
                                    isMine -> "等待对方查看 · 阅后${BurnMeta.formatTtlLabel(burnMeta.ttlSecs)}销毁"
                                    else -> "阅后即焚"
                                },
                                color = Color.White,
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
                if (!isBurned) {
                    Surface(
                        shape = CircleShape,
                        color = Color(0xFF4F1D1B).copy(alpha = 0.88f),
                    ) {
                        TextButton(
                            enabled = !burning,
                            onClick = onBurnNow,
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 0.dp),
                            colors = ButtonDefaults.textButtonColors(contentColor = Color(0xFFFFB4B0)),
                            modifier = Modifier.height(38.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteForever,
                                contentDescription = null,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(modifier = Modifier.width(4.dp))
                            Text(
                                text = if (burning) "销毁中" else "立即销毁",
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }

            if (loadState is BurnViewerLoadState.Loaded) {
                val hintText = if (scale > 1.05f) {
                    "${(scale * 100f).roundToInt()}% · 已防截屏保护 · 双击还原"
                } else {
                    "已防截屏保护 · 禁止保存与分享 · 轻触退出"
                }
                Surface(
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.52f),
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .navigationBarsPadding()
                        .padding(bottom = 16.dp),
                ) {
                    Text(
                        text = hintText,
                        color = Color.White.copy(alpha = 0.82f),
                        style = MaterialTheme.typography.labelSmall,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                    )
                }
            }
        }
    }
}

private fun decodeInMemorySampled(bytes: ByteArray, maxDimPx: Int): Bitmap? {
    if (bytes.isEmpty()) return null
    val boundsOpts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size, boundsOpts) }.getOrNull()
    val rawW = boundsOpts.outWidth
    val rawH = boundsOpts.outHeight
    if (rawW <= 0 || rawH <= 0) return null

    var sample = SafeBitmapLoader.calculateInSampleSize(rawW, rawH, maxDimPx)
    for (attempt in 0..1) {
        val opts = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val bmp = try {
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)
        } catch (_: OutOfMemoryError) {
            sample = max(2, sample * 2).coerceAtMost(64)
            continue
        } catch (_: Throwable) {
            return null
        } ?: return null
        return bmp
    }
    return null
}
