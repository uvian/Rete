package com.limes.android.ui.screens

import android.graphics.ImageFormat
import android.util.Log
import android.util.Size
import android.view.HapticFeedbackConstants
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.TorchState
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.FlashOff
import androidx.compose.material.icons.rounded.FlashOn
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size as ComposeSize
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.NotFoundException
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiPairingQrInfo
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.shortHexId
import com.limes.android.ui.theme.ReteVermilion
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.EnumMap
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

private const val SCAN_TAG = "QrScannerScreen"

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun QrScannerScreen(
    onBack: () -> Unit,
    onFallbackToPaste: () -> Unit,
    onPairedSuccess: (message: String) -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()

    val previewView = remember {
        PreviewView(context).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FILL_CENTER
        }
    }

    var camera by remember { mutableStateOf<Camera?>(null) }
    var hasFlash by remember { mutableStateOf(false) }
    var torchOn by remember { mutableStateOf(false) }
    var cameraError by remember { mutableStateOf<String?>(null) }

    var pendingPayload by remember { mutableStateOf<String?>(null) }
    var parsedInfo by remember { mutableStateOf<FfiPairingQrInfo?>(null) }
    var isParsing by remember { mutableStateOf(false) }
    var isConfirming by remember { mutableStateOf(false) }
    var confirmJob by remember { mutableStateOf<Job?>(null) }
    var scanError by remember { mutableStateOf<String?>(null) }

    val analysisPaused = remember { AtomicBoolean(false) }
    val scanDebouncer = remember { ScanDebouncer(cooldownMs = 1_500L) }

    LaunchedEffect(scanError) {
        if (scanError != null) {
            delay(2200)
            scanError = null
        }
    }

    fun cancelConfirmAndResume() {
        val job = confirmJob
        confirmJob = null
        job?.cancel()
        pendingPayload = null
        parsedInfo = null
        isParsing = false
        isConfirming = false
        scanDebouncer.reset()
        analysisPaused.set(false)
    }

    fun cancelAndExit(action: () -> Unit) {
        val job = confirmJob
        confirmJob = null
        job?.cancel()
        isParsing = false
        isConfirming = false
        action()
    }

    DisposableEffect(Unit) {
        onDispose {
            val job = confirmJob
            confirmJob = null
            job?.cancel()
        }
    }

    BackHandler {
        if (parsedInfo != null || isParsing || isConfirming) {
            cancelConfirmAndResume()
        } else {
            cancelAndExit(onBack)
        }
    }

    fun onRawQrDecoded(rawText: String) {
        val trimmed = rawText.trim()
        if (trimmed.isEmpty()) return
        if (!scanDebouncer.shouldAccept(trimmed)) return
        if (analysisPaused.getAndSet(true)) return
        view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
        pendingPayload = trimmed
        isParsing = true
        scanError = null

        scope.launch {
            ReteEngineHolder.parsePairingQr(trimmed)
                .onSuccess { info ->
                    isParsing = false
                    parsedInfo = info
                }
                .onFailure { err ->
                    isParsing = false
                    pendingPayload = null
                    parsedInfo = null
                    scanError = ErrorHumanizer.humanize(err, "无法识别该二维码，请扫描 Rete 桌面端配对码")
                    delay(1400)
                    analysisPaused.set(false)
                }
        }
    }

    DisposableEffect(lifecycleOwner) {
        var disposed = false
        var boundProvider: ProcessCameraProvider? = null
        var boundAnalyzer: ImageAnalysis? = null
        var boundCamera: Camera? = null
        val analyzerExecutor = Executors.newSingleThreadExecutor()
        val providerFuture = ProcessCameraProvider.getInstance(context)
        val mainExecutor = ContextCompat.getMainExecutor(context)

        providerFuture.addListener({
            if (disposed || !lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.INITIALIZED)) {
                return@addListener
            }
            runCatching {
                val provider = providerFuture.get()
                boundProvider = provider
                val preview = Preview.Builder().build().also {
                    it.surfaceProvider = previewView.surfaceProvider
                }
                val resolutionSelector = ResolutionSelector.Builder()
                    .setResolutionStrategy(
                        ResolutionStrategy(
                            Size(1280, 720),
                            ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
                        ),
                    )
                    .build()
                val analyzer = ImageAnalysis.Builder()
                    .setResolutionSelector(resolutionSelector)
                    .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                    .build()
                    .also { analysis ->
                        analysis.setAnalyzer(
                            analyzerExecutor,
                            ZxingQrAnalyzer(
                                isPaused = { disposed || analysisPaused.get() },
                                onDecoded = { decoded ->
                                    mainExecutor.execute {
                                        if (!disposed) {
                                            onRawQrDecoded(decoded)
                                        }
                                    }
                                },
                            ),
                        )
                    }
                boundAnalyzer = analyzer

                provider.unbindAll()
                val activeCamera = provider.bindToLifecycle(
                    lifecycleOwner,
                    CameraSelector.DEFAULT_BACK_CAMERA,
                    preview,
                    analyzer,
                )
                boundCamera = activeCamera
                camera = activeCamera
                hasFlash = activeCamera.cameraInfo.hasFlashUnit()
            }.onFailure { err ->
                Log.e(SCAN_TAG, "Failed to bind CameraX preview", err)
                cameraError = "无法启动相机：${err.localizedMessage ?: "请检查相机权限或改用粘贴配对码"}"
            }
        }, mainExecutor)

        onDispose {
            disposed = true
            runCatching { boundAnalyzer?.clearAnalyzer() }
            runCatching {
                if (boundCamera?.cameraInfo?.torchState?.value == TorchState.ON) {
                    boundCamera?.cameraControl?.enableTorch(false)
                }
            }
            runCatching { boundProvider?.unbindAll() }
            camera = null
            torchOn = false
            analyzerExecutor.shutdown()
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black),
    ) {
        if (cameraError == null) {
            AndroidView(
                factory = { previewView },
                modifier = Modifier
                    .fillMaxSize()
                    .pointerInput(camera) {
                        detectTapGestures { offset ->
                            val activeCamera = camera ?: return@detectTapGestures
                            runCatching {
                                val point = previewView.meteringPointFactory.createPoint(offset.x, offset.y)
                                val action = FocusMeteringAction.Builder(
                                    point,
                                    FocusMeteringAction.FLAG_AF or FocusMeteringAction.FLAG_AE,
                                )
                                    .setAutoCancelDuration(3, TimeUnit.SECONDS)
                                    .build()
                                activeCamera.cameraControl.startFocusAndMetering(action)
                            }
                        }
                    },
            )
            ScannerViewfinderOverlay(
                isActive = parsedInfo == null && !isParsing,
            )
        } else {
            Column(
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(horizontal = 32.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.ErrorOutline,
                    contentDescription = null,
                    tint = Color.White.copy(alpha = 0.85f),
                    modifier = Modifier.size(44.dp),
                )
                Text(
                    text = cameraError.orEmpty(),
                    style = MaterialTheme.typography.bodyMedium,
                    color = Color.White,
                )
                OutlinedButton(onClick = { cancelAndExit(onFallbackToPaste) }) {
                    Text("改用粘贴配对码", color = Color.White)
                }
            }
        }

        // Top overlay bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .padding(horizontal = 8.dp, vertical = 8.dp)
                .align(Alignment.TopCenter),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(
                onClick = { cancelAndExit(onBack) },
                modifier = Modifier
                    .size(40.dp)
                    .background(Color.Black.copy(alpha = 0.35f), CircleShape),
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                    contentDescription = "返回",
                    tint = Color.White,
                )
            }
            Spacer(modifier = Modifier.width(12.dp))
            Text(
                text = "扫码绑定电脑",
                style = MaterialTheme.typography.titleMedium,
                color = Color.White,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.weight(1f),
            )
            if (hasFlash) {
                IconButton(
                    onClick = {
                        val next = !torchOn
                        torchOn = next
                        camera?.cameraControl?.enableTorch(next)
                    },
                    modifier = Modifier
                        .size(40.dp)
                        .background(
                            if (torchOn) ReteVermilion.copy(alpha = 0.85f)
                            else Color.Black.copy(alpha = 0.35f),
                            CircleShape,
                        ),
                ) {
                    Icon(
                        imageVector = if (torchOn) Icons.Rounded.FlashOn else Icons.Rounded.FlashOff,
                        contentDescription = if (torchOn) "关闭闪光灯" else "打开闪光灯",
                        tint = Color.White,
                    )
                }
            }
        }

        // Transient parse status or error pill
        if (isParsing || scanError != null) {
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = if (scanError != null) StatusBusy.copy(alpha = 0.92f) else Color.Black.copy(alpha = 0.72f),
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding()
                    .padding(bottom = 148.dp, start = 24.dp, end = 24.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (isParsing) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            strokeWidth = 2.dp,
                            color = Color.White,
                        )
                        Text(
                            text = "正在离线解析二维码…",
                            style = MaterialTheme.typography.bodySmall,
                            color = Color.White,
                        )
                    } else {
                        Icon(
                            imageVector = Icons.Rounded.ErrorOutline,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(16.dp),
                        )
                        Text(
                            text = scanError.orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = Color.White,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }

        // Bottom guidance & paste fallback
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(horizontal = 24.dp, vertical = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = "对准电脑端 Rete「我的设备 → 扫码绑定」二维码",
                style = MaterialTheme.typography.bodyMedium,
                color = Color.White.copy(alpha = 0.92f),
            )
            Text(
                text = "纯本地离线解码 · 无需联网或 Google 服务",
                style = MaterialTheme.typography.labelSmall,
                color = Color.White.copy(alpha = 0.65f),
            )
            Spacer(modifier = Modifier.height(2.dp))
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = Color.White.copy(alpha = 0.16f),
            ) {
                TextButton(
                    onClick = { cancelAndExit(onFallbackToPaste) },
                    modifier = Modifier.padding(horizontal = 8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ContentPaste,
                        contentDescription = null,
                        tint = Color.White,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = "仍可粘贴配对码",
                        color = Color.White,
                        style = MaterialTheme.typography.labelLarge,
                    )
                }
            }
        }
    }

    // Pairing target confirmation bottom sheet
    val info = parsedInfo
    val rawPayload = pendingPayload
    if (info != null && rawPayload != null) {
        ModalBottomSheet(
            onDismissRequest = { cancelConfirmAndResume() },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            PairingConfirmSheetContent(
                info = info,
                isConfirming = isConfirming,
                onRescan = { cancelConfirmAndResume() },
                onConfirm = {
                    if (isConfirming) return@PairingConfirmSheetContent
                    isConfirming = true
                    val payloadToConfirm = rawPayload
                    confirmJob = scope.launch {
                        val activeJob = currentCoroutineContext()[Job]
                        try {
                            val result = withTimeoutOrNull(18_000L) {
                                ReteEngineHolder.confirmPairingPayload(payloadToConfirm)
                            }
                            if (confirmJob !== activeJob) return@launch
                            if (result == null) {
                                isConfirming = false
                                Toast.makeText(
                                    context,
                                    "连接超时，请确认两台设备在同一局域网",
                                    Toast.LENGTH_LONG,
                                ).show()
                                return@launch
                            }
                            result
                                .onSuccess { msg ->
                                    isConfirming = false
                                    onPairedSuccess(msg)
                                }
                                .onFailure { err ->
                                    if (err is CancellationException) throw err
                                    isConfirming = false
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "绑定失败，请确认两台设备在同一局域网"),
                                        Toast.LENGTH_LONG,
                                    ).show()
                                }
                        } catch (ce: CancellationException) {
                            isConfirming = false
                            throw ce
                        } finally {
                            if (confirmJob === activeJob) {
                                confirmJob = null
                            }
                        }
                    }
                },
            )
        }
    }
}

@Composable
fun PairingConfirmSheetContent(
    info: FfiPairingQrInfo,
    isConfirming: Boolean,
    onRescan: () -> Unit,
    onConfirm: () -> Unit,
    rescanLabel: String = "重新扫码",
) {
    val expiryText = remember(info.expiresAtMs) {
        SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date(info.expiresAtMs.toLong()))
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp)
            .padding(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.size(44.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Rounded.Computer,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(22.dp),
                    )
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "确认绑定目标电脑",
                    style = MaterialTheme.typography.titleLarge,
                )
                Text(
                    text = if (info.isExpired) {
                        "手机时间显示该码可能已过期（以电脑端校验为准，若时间不一致仍可尝试绑定）"
                    } else {
                        "确认后将与此电脑共享同一账号身份并自动同步"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = if (info.isExpired) StatusBusy else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        SectionCard {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                PairingKvRow("目标账号", shortHexId(info.userId), monospace = true)
                PairingKvRow("目标设备", shortHexId(info.deviceId), monospace = true)
                PairingKvRow("协议版本", "v${info.protoVersion}")
                PairingKvRow(
                    "直连地址",
                    info.directAddrs.take(2).joinToString("，").ifBlank { "无" },
                    monospace = true,
                )
                if (info.bridgeAddrs.isNotEmpty()) {
                    PairingKvRow(
                        "中继候选",
                        info.bridgeAddrs.take(2).joinToString("，"),
                        monospace = true,
                    )
                }
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                PairingKvRow(
                    "有效期至",
                    if (info.isExpired) "$expiryText（按本机时间已过）" else expiryText,
                    highlightError = info.isExpired,
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            OutlinedButton(
                onClick = onRescan,
                enabled = true,
                modifier = Modifier.weight(1f),
            ) {
                Text(if (isConfirming) "取消绑定" else rescanLabel)
            }
            Button(
                onClick = onConfirm,
                enabled = !isConfirming,
                modifier = Modifier.weight(1f),
            ) {
                if (isConfirming) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                    Spacer(modifier = Modifier.width(8.dp))
                    Text("绑定中…")
                } else {
                    Text("确认绑定")
                }
            }
        }
    }
}

@Composable
private fun PairingKvRow(
    label: String,
    value: String,
    monospace: Boolean = false,
    highlightError: Boolean = false,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.width(12.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
            fontWeight = FontWeight.Medium,
            color = if (highlightError) StatusBusy else MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun ScannerViewfinderOverlay(isActive: Boolean) {
    val transition = rememberInfiniteTransition(label = "qr_scan_line")
    val progress by transition.animateFloat(
        initialValue = 0.08f,
        targetValue = 0.92f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1900, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "scan_line_y",
    )

    Canvas(modifier = Modifier.fillMaxSize()) {
        val frameSize = (size.minDimension * 0.66f).coerceIn(216.dp.toPx(), 272.dp.toPx())
        val left = (size.width - frameSize) / 2f
        val top = (size.height - frameSize) * 0.44f
        val cornerRad = 16.dp.toPx()

        val cutout = Path().apply {
            addRoundRect(
                RoundRect(
                    rect = Rect(Offset(left, top), ComposeSize(frameSize, frameSize)),
                    cornerRadius = CornerRadius(cornerRad, cornerRad),
                ),
            )
        }

        // Translucent dark scrim outside the cutout
        clipPath(cutout, clipOp = ClipOp.Difference) {
            drawRect(color = Color.Black.copy(alpha = 0.56f))
        }

        // Subtle frame border
        drawRoundRect(
            color = Color.White.copy(alpha = 0.45f),
            topLeft = Offset(left, top),
            size = ComposeSize(frameSize, frameSize),
            cornerRadius = CornerRadius(cornerRad, cornerRad),
            style = Stroke(width = 1.dp.toPx()),
        )

        // Vermilion corner brackets
        val stroke = 3.5.dp.toPx()
        val len = 24.dp.toPx()
        val right = left + frameSize
        val bottom = top + frameSize
        val bracketColor = ReteVermilion

        // Top-left
        drawLine(bracketColor, Offset(left, top + len), Offset(left, top + cornerRad / 2f), stroke, StrokeCap.Round)
        drawLine(bracketColor, Offset(left + cornerRad / 2f, top), Offset(left + len, top), stroke, StrokeCap.Round)
        // Top-right
        drawLine(bracketColor, Offset(right - len, top), Offset(right - cornerRad / 2f, top), stroke, StrokeCap.Round)
        drawLine(bracketColor, Offset(right, top + cornerRad / 2f), Offset(right, top + len), stroke, StrokeCap.Round)
        // Bottom-left
        drawLine(bracketColor, Offset(left, bottom - len), Offset(left, bottom - cornerRad / 2f), stroke, StrokeCap.Round)
        drawLine(bracketColor, Offset(left + cornerRad / 2f, bottom), Offset(left + len, bottom), stroke, StrokeCap.Round)
        // Bottom-right
        drawLine(bracketColor, Offset(right - len, bottom), Offset(right - cornerRad / 2f, bottom), stroke, StrokeCap.Round)
        drawLine(bracketColor, Offset(right, bottom - cornerRad / 2f), Offset(right, bottom - len), stroke, StrokeCap.Round)

        // Animated scan line
        if (isActive) {
            val y = top + frameSize * progress
            val pad = 16.dp.toPx()
            drawLine(
                color = ReteVermilion.copy(alpha = 0.90f),
                start = Offset(left + pad, y),
                end = Offset(right - pad, y),
                strokeWidth = 2.dp.toPx(),
                cap = StrokeCap.Round,
            )
        }
    }
}

/**
 * Thread-safe scan callback debouncer preventing duplicate QR parses within [cooldownMs].
 */
internal class ScanDebouncer(
    private val cooldownMs: Long = 1_500L,
    private val clockMs: () -> Long = { System.nanoTime() / 1_000_000L },
) {
    private var lastPayload: String? = null
    private var lastAcceptedAtMs: Long = Long.MIN_VALUE

    @Synchronized
    fun shouldAccept(payload: String): Boolean {
        val now = clockMs()
        if (payload == lastPayload && lastAcceptedAtMs != Long.MIN_VALUE && (now - lastAcceptedAtMs) < cooldownMs) {
            return false
        }
        lastPayload = payload
        lastAcceptedAtMs = now
        return true
    }

    @Synchronized
    fun reset() {
        lastPayload = null
        lastAcceptedAtMs = Long.MIN_VALUE
    }
}

internal data class ExtractedYPlane(
    val data: ByteArray,
    val width: Int,
    val height: Int,
)

/**
 * Pure-JVM Y-plane extractor supporting arbitrary `rowStride`/`pixelStride` padding (including
 * unpadded HAL final rows of length `(height - 1) * rowStride + width`) and `cropRect` bounds.
 */
internal object YuvPlaneExtractor {
    fun extract(
        source: ByteBuffer,
        width: Int,
        height: Int,
        rowStride: Int,
        pixelStride: Int,
        cropLeft: Int = 0,
        cropTop: Int = 0,
        cropRight: Int = width,
        cropBottom: Int = height,
        reusableOut: ByteArray? = null,
        reusableRow: ByteArray? = null,
    ): ExtractedYPlane? {
        if (width <= 0 || height <= 0 || rowStride <= 0 || pixelStride <= 0) return null
        val left = cropLeft.coerceIn(0, width)
        val top = cropTop.coerceIn(0, height)
        val right = cropRight.coerceIn(left, width)
        val bottom = cropBottom.coerceIn(top, height)
        val outWidth = right - left
        val outHeight = bottom - top
        if (outWidth <= 0 || outHeight <= 0) return null

        val dup = source.duplicate()
        dup.rewind()
        val limit = dup.limit()
        if (limit <= 0) return null

        val requiredSize = outWidth * outHeight
        val out = if (reusableOut != null && reusableOut.size == requiredSize) {
            reusableOut
        } else {
            ByteArray(requiredSize)
        }

        // Fast path: full uncropped tightly-packed plane.
        if (pixelStride == 1 && rowStride == width && outWidth == width && outHeight == height &&
            left == 0 && top == 0
        ) {
            val copyLen = minOf(limit, requiredSize)
            dup.get(out, 0, copyLen)
            if (copyLen < requiredSize) {
                out.fill(0, copyLen, requiredSize)
            }
            return ExtractedYPlane(out, outWidth, outHeight)
        }

        if (pixelStride == 1) {
            var dstOffset = 0
            for (row in 0 until outHeight) {
                val rowStart = (top + row) * rowStride + left
                if (rowStart >= limit) {
                    out.fill(0, dstOffset, requiredSize)
                    break
                }
                val copyLen = minOf(outWidth, limit - rowStart)
                dup.position(rowStart)
                dup.get(out, dstOffset, copyLen)
                if (copyLen < outWidth) {
                    out.fill(0, dstOffset + copyLen, dstOffset + outWidth)
                }
                dstOffset += outWidth
            }
            return ExtractedYPlane(out, outWidth, outHeight)
        }

        val rowSpan = (outWidth - 1) * pixelStride + 1
        val rowBuffer = if (reusableRow != null && reusableRow.size >= rowSpan) {
            reusableRow
        } else {
            ByteArray(rowSpan)
        }
        var dstOffset = 0
        for (row in 0 until outHeight) {
            val rowStart = (top + row) * rowStride + left * pixelStride
            if (rowStart >= limit) {
                out.fill(0, dstOffset, requiredSize)
                break
            }
            val bytesToRead = minOf(rowSpan, limit - rowStart)
            dup.position(rowStart)
            dup.get(rowBuffer, 0, bytesToRead)
            var srcOffset = 0
            for (col in 0 until outWidth) {
                out[dstOffset++] = if (srcOffset < bytesToRead) rowBuffer[srcOffset] else 0
                srcOffset += pixelStride
            }
        }
        return ExtractedYPlane(out, outWidth, outHeight)
    }
}

/**
 * Pure-Java ZXing QR analyzer for CameraX [ImageAnalysis].
 * Handles arbitrary Y-plane `rowStride`/`pixelStride` padding, `cropRect`, and inverted dark-mode QR codes.
 */
private class ZxingQrAnalyzer(
    private val isPaused: () -> Boolean,
    private val onDecoded: (String) -> Unit,
) : ImageAnalysis.Analyzer {

    private var cachedOut: ByteArray? = null
    private var cachedRow: ByteArray? = null

    private val reader = MultiFormatReader().apply {
        val hints = EnumMap<DecodeHintType, Any>(DecodeHintType::class.java).apply {
            put(DecodeHintType.POSSIBLE_FORMATS, listOf(BarcodeFormat.QR_CODE))
            put(DecodeHintType.TRY_HARDER, true)
            put(DecodeHintType.CHARACTER_SET, "UTF-8")
        }
        setHints(hints)
    }

    override fun analyze(image: ImageProxy) {
        try {
            if (isPaused()) return
            val format = image.format
            if (format != ImageFormat.YUV_420_888 &&
                format != ImageFormat.NV21 &&
                format != ImageFormat.YV12
            ) {
                return
            }
            val plane = image.planes.firstOrNull() ?: return
            val crop = image.cropRect
            val extracted = YuvPlaneExtractor.extract(
                source = plane.buffer,
                width = image.width,
                height = image.height,
                rowStride = plane.rowStride,
                pixelStride = plane.pixelStride,
                cropLeft = crop.left,
                cropTop = crop.top,
                cropRight = crop.right,
                cropBottom = crop.bottom,
                reusableOut = cachedOut,
                reusableRow = cachedRow,
            ) ?: return
            cachedOut = extracted.data
            if (plane.pixelStride > 1) {
                val needed = (extracted.width - 1) * plane.pixelStride + 1
                if (cachedRow == null || (cachedRow?.size ?: 0) < needed) {
                    cachedRow = ByteArray(needed)
                }
            }

            val source = PlanarYUVLuminanceSource(
                extracted.data,
                extracted.width,
                extracted.height,
                0,
                0,
                extracted.width,
                extracted.height,
                false,
            )
            val text = tryDecode(source) ?: tryDecode(source.invert())
            if (!text.isNullOrBlank()) {
                onDecoded(text)
            }
        } catch (t: Throwable) {
            Log.d(SCAN_TAG, "QR decode skipped frame", t)
        } finally {
            try {
                reader.reset()
            } finally {
                image.close()
            }
        }
    }

    private fun tryDecode(source: com.google.zxing.LuminanceSource): String? =
        try {
            reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
        } catch (_: NotFoundException) {
            null
        }
}
