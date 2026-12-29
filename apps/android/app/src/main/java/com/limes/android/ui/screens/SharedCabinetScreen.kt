package com.limes.android.ui.screens

import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.FolderShared
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SaveAlt
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiRemoteShareCabinet
import com.limes.android.ffi.FfiShareEntry
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SharedCabinetScreen(
    uiState: ReteUiState,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var loading by remember { mutableStateOf(false) }
    var loadSeq by remember { mutableIntStateOf(0) }
    var activeCabinet by remember { mutableStateOf<FfiRemoteShareCabinet?>(null) }
    var currentPath by remember { mutableStateOf("") }
    var isTruncated by remember { mutableStateOf(false) }
    var passcode by remember { mutableStateOf<String?>(null) }
    var entries by remember { mutableStateOf<List<FfiShareEntry>>(emptyList()) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    var passcodeDialogCabinet by remember { mutableStateOf<FfiRemoteShareCabinet?>(null) }
    var passcodeDialogError by remember { mutableStateOf<String?>(null) }
    var passcodeVerifying by remember { mutableStateOf(false) }

    var enqueueingPaths by remember { mutableStateOf<Set<String>>(emptySet()) }
    var savingPaths by remember { mutableStateOf<Set<String>>(emptySet()) }
    var transferIdByCabinetPath by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    val transfersById = remember(uiState.transfers) { uiState.transfers.associateBy { it.transferId } }

    fun loadDirectory(
        cab: FfiRemoteShareCabinet,
        relPath: String,
        code: String?,
        fromPasscodeDialog: Boolean = false,
    ) {
        val seq = ++loadSeq
        if (fromPasscodeDialog) {
            passcodeVerifying = true
            passcodeDialogError = null
        } else {
            loading = true
            errorMsg = null
        }
        scope.launch {
            ReteEngineHolder.browseRemoteShare(cab.peerDeviceId, cab.shareId, relPath, code)
                .onSuccess { resp ->
                    if (seq != loadSeq) return@onSuccess
                    val respErr = resp.error
                    if (respErr != null) {
                        val humanized = ErrorHumanizer.humanizeMessage(respErr, "无法打开共享目录，请重试")
                        val looksLikePasscode = respErr.contains("口令") ||
                            respErr.contains("密码") ||
                            respErr.contains("passcode", ignoreCase = true) ||
                            respErr.contains("password", ignoreCase = true) ||
                            respErr.contains("unauthorized", ignoreCase = true)
                        if (looksLikePasscode) {
                            passcodeDialogCabinet = cab
                            passcodeDialogError = humanized
                        } else if (fromPasscodeDialog) {
                            passcodeDialogError = humanized
                        } else {
                            errorMsg = humanized
                        }
                    } else {
                        passcodeDialogCabinet = null
                        passcodeDialogError = null
                        activeCabinet = cab
                        currentPath = resp.relPath
                        isTruncated = resp.truncated
                        passcode = code
                        entries = resp.entries
                        errorMsg = null
                    }
                }
                .onFailure { err ->
                    if (seq != loadSeq) return@onFailure
                    val humanized = ErrorHumanizer.humanize(err, "无法浏览共享目录，请检查网络")
                    if (fromPasscodeDialog) {
                        passcodeDialogError = humanized
                    } else {
                        errorMsg = humanized
                    }
                }
            if (seq == loadSeq) {
                loading = false
                passcodeVerifying = false
            }
        }
    }

    fun navigateUp() {
        val cab = activeCabinet
        when {
            cab != null && currentPath.isNotEmpty() -> {
                val parent = currentPath.substringBeforeLast('/', "")
                loadDirectory(cab, parent, passcode)
            }
            cab != null -> {
                loadSeq++
                loading = false
                activeCabinet = null
                entries = emptyList()
                currentPath = ""
                isTruncated = false
                passcode = null
                errorMsg = null
            }
            else -> onBack()
        }
    }

    BackHandler(enabled = activeCabinet != null) {
        navigateUp()
    }

    LaunchedEffect(Unit) {
        loading = true
        ReteEngineHolder.discoverRemoteCabinets()
        loading = false
    }

    Scaffold(
        topBar = {
            Column(modifier = Modifier.background(MaterialTheme.colorScheme.surface)) {
                TopAppBar(
                    navigationIcon = {
                        IconButton(onClick = ::navigateUp) {
                            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回")
                        }
                    },
                    title = {
                        Column {
                            Text(
                                text = activeCabinet?.name ?: "局域网共享柜",
                                style = MaterialTheme.typography.titleMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (activeCabinet != null) {
                                Text(
                                    text = currentPath.ifEmpty { "根目录（只读）" },
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    },
                    actions = {
                        IconButton(
                            enabled = !loading,
                            onClick = {
                                val cab = activeCabinet
                                if (cab != null) {
                                    loadDirectory(cab, currentPath, passcode)
                                } else {
                                    scope.launch {
                                        loading = true
                                        ReteEngineHolder.discoverRemoteCabinets()
                                            .onFailure { err ->
                                                Toast.makeText(
                                                    context,
                                                    ErrorHumanizer.humanize(err, "刷新失败，请重试"),
                                                    Toast.LENGTH_SHORT,
                                                ).show()
                                            }
                                        loading = false
                                    }
                                }
                            },
                        ) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "刷新")
                        }
                    },
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = MaterialTheme.colorScheme.surface,
                    ),
                )
                if (loading && (activeCabinet != null || uiState.remoteCabinets.isNotEmpty())) {
                    LinearProgressIndicator(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(2.dp),
                        color = MaterialTheme.colorScheme.primary,
                        trackColor = MaterialTheme.colorScheme.surfaceVariant,
                    )
                } else {
                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                }
            }
        },
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .padding(innerPadding),
        ) {
            if (loading && activeCabinet == null && uiState.remoteCabinets.isEmpty()) {
                CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))
            } else if (activeCabinet == null) {
                if (uiState.remoteCabinets.isEmpty()) {
                    EmptyStateView(
                        icon = Icons.Rounded.FolderShared,
                        title = "暂未发现共享柜",
                        subtitle = "同事在电脑端开启只读共享柜后，点击右上角刷新即可按需浏览并下载文件。",
                    )
                } else {
                    LazyColumn(
                        contentPadding = PaddingValues(16.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.navigationBarsPadding(),
                    ) {
                        items(
                            items = uiState.remoteCabinets,
                            key = { "${it.peerDeviceId}_${it.shareId}" },
                            contentType = { "cabinet_card" },
                        ) { cab ->
                            SectionCard(
                                modifier = Modifier.clickable {
                                    if (cab.requiresPasscode) {
                                        passcodeDialogError = null
                                        passcodeDialogCabinet = cab
                                    } else {
                                        loadDirectory(cab, "", null)
                                    }
                                },
                            ) {
                                Row(
                                    modifier = Modifier.padding(14.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Surface(
                                        shape = RoundedCornerShape(10.dp),
                                        color = MaterialTheme.colorScheme.primaryContainer,
                                        modifier = Modifier.size(42.dp),
                                    ) {
                                        Icon(
                                            imageVector = if (cab.requiresPasscode) Icons.Rounded.Lock else Icons.Rounded.FolderShared,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.padding(10.dp),
                                        )
                                    }
                                    Spacer(modifier = Modifier.width(12.dp))
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(3.dp),
                                    ) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Text(
                                                text = cab.name,
                                                style = MaterialTheme.typography.titleSmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                                modifier = Modifier.weight(1f, fill = false),
                                            )
                                            RouteChip(routeKind = cab.routeKind)
                                        }
                                        Text(
                                            text = "${cab.peerDisplayName} · ${cab.fileCount} 项 · ${formatBytes(cab.totalBytes.toLong())}",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                val cab = activeCabinet ?: return@Box
                Column(modifier = Modifier.fillMaxSize()) {
                    errorMsg?.let { msg ->
                        Surface(
                            color = MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 8.dp),
                            shape = RoundedCornerShape(10.dp),
                        ) {
                            Text(
                                text = msg,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                style = MaterialTheme.typography.bodySmall,
                                modifier = Modifier.padding(12.dp),
                            )
                        }
                    }
                    if (isTruncated) {
                        Surface(
                            color = MaterialTheme.reteColors.bannerBg,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 6.dp),
                            shape = RoundedCornerShape(10.dp),
                        ) {
                            Text(
                                text = "目录条目较多，仅展示前 ${entries.size} 项。",
                                color = MaterialTheme.reteColors.bannerFg,
                                style = MaterialTheme.typography.bodySmall,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                            )
                        }
                    }
                    if (entries.isEmpty() && !loading) {
                        EmptyStateView(
                            icon = Icons.Rounded.Folder,
                            title = "此目录为空",
                            subtitle = "没有可下载的文件或子目录。",
                        )
                    } else {
                        LazyColumn(
                            modifier = Modifier.fillMaxSize(),
                            contentPadding = PaddingValues(bottom = 24.dp),
                        ) {
                            items(
                                items = entries,
                                key = { it.relPath },
                                contentType = { if (it.isDir) "share_dir" else "share_file" },
                            ) { entry ->
                                val itemKey = "${cab.peerDeviceId}:${cab.shareId}:${entry.relPath}"
                                val linkedTransfer = transferIdByCabinetPath[itemKey]?.let { transfersById[it] }
                                val isEnqueueing = itemKey in enqueueingPaths
                                val localExists by produceState(
                                    initialValue = linkedTransfer?.let { uiState.transferLocalExists[it.transferId] } == true,
                                    linkedTransfer?.transferId,
                                    linkedTransfer?.localPath,
                                    linkedTransfer?.state,
                                ) {
                                    value = if (linkedTransfer?.state == FfiTransferState.DONE &&
                                        linkedTransfer.localPath.isNotBlank()
                                    ) {
                                        withContext(Dispatchers.IO) {
                                            FileUriHelper.localFileExists(linkedTransfer.localPath)
                                        }
                                    } else {
                                        false
                                    }
                                }

                                fun triggerPull() {
                                    if (isEnqueueing) return
                                    enqueueingPaths = enqueueingPaths + itemKey
                                    scope.launch {
                                        ReteEngineHolder.pullRemoteShare(
                                            peerDeviceId = cab.peerDeviceId,
                                            shareId = cab.shareId,
                                            relPath = entry.relPath,
                                            passcode = passcode,
                                        ).onSuccess { started ->
                                            transferIdByCabinetPath = transferIdByCabinetPath + (itemKey to started.transferId)
                                            Toast.makeText(context, "已开始下载：${entry.name}", Toast.LENGTH_SHORT).show()
                                        }.onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "下载失败，请重试"),
                                                Toast.LENGTH_LONG,
                                            ).show()
                                        }
                                        enqueueingPaths = enqueueingPaths - itemKey
                                    }
                                }

                                Surface(
                                    color = MaterialTheme.colorScheme.surface,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            when {
                                                entry.isDir -> loadDirectory(cab, entry.relPath, passcode)
                                                linkedTransfer?.state == FfiTransferState.DONE &&
                                                    linkedTransfer.localPath.isNotBlank() -> {
                                                    FileUriHelper.openFileWithSystemApp(context, linkedTransfer.localPath)
                                                        .onFailure { err ->
                                                            Toast.makeText(
                                                                context,
                                                                ErrorHumanizer.humanize(err, "无法打开文件"),
                                                                Toast.LENGTH_SHORT,
                                                            ).show()
                                                        }
                                                }
                                                linkedTransfer == null ||
                                                    linkedTransfer.state == FfiTransferState.CANCELED ||
                                                    linkedTransfer.state == FfiTransferState.FAILED -> triggerPull()
                                            }
                                        },
                                ) {
                                    Column(modifier = Modifier.fillMaxWidth()) {
                                        Row(
                                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Icon(
                                                imageVector = if (entry.isDir) Icons.Rounded.Folder else Icons.Rounded.Description,
                                                contentDescription = null,
                                                tint = if (entry.isDir) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                                modifier = Modifier.size(24.dp),
                                            )
                                            Spacer(modifier = Modifier.width(12.dp))
                                            Column(
                                                modifier = Modifier.weight(1f),
                                                verticalArrangement = Arrangement.spacedBy(2.dp),
                                            ) {
                                                Text(
                                                    text = entry.name,
                                                    style = MaterialTheme.typography.bodyLarge,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                if (!entry.isDir) {
                                                    val meta = when (linkedTransfer?.state) {
                                                        FfiTransferState.QUEUED -> "${formatBytes(entry.size.toLong())} · 等待下载"
                                                        FfiTransferState.TRANSFERRING -> {
                                                            val total = linkedTransfer.totalSize.toLong().coerceAtLeast(1L)
                                                            val pct = ((linkedTransfer.transferred.toLong().toFloat() / total) * 100f)
                                                                .toInt().coerceIn(0, 100)
                                                            "${formatBytes(entry.size.toLong())} · 下载中 $pct%"
                                                        }
                                                        FfiTransferState.PAUSED -> "${formatBytes(entry.size.toLong())} · 已暂停"
                                                        FfiTransferState.DONE -> "${formatBytes(entry.size.toLong())} · 已下载"
                                                        FfiTransferState.FAILED -> "${formatBytes(entry.size.toLong())} · 下载中断"
                                                        else -> formatBytes(entry.size.toLong())
                                                    }
                                                    Text(
                                                        text = meta,
                                                        style = MaterialTheme.typography.bodySmall,
                                                        color = when (linkedTransfer?.state) {
                                                            FfiTransferState.DONE -> MaterialTheme.reteColors.statusOnlineText
                                                            FfiTransferState.FAILED -> MaterialTheme.reteColors.statusBusyText
                                                            else -> MaterialTheme.colorScheme.onSurfaceVariant
                                                        },
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                }
                                            }
                                            if (!entry.isDir) {
                                                when {
                                                    isEnqueueing || linkedTransfer?.state == FfiTransferState.QUEUED -> {
                                                        Box(
                                                            modifier = Modifier.size(40.dp),
                                                            contentAlignment = Alignment.Center,
                                                        ) {
                                                            CircularProgressIndicator(
                                                                modifier = Modifier.size(18.dp),
                                                                strokeWidth = 2.dp,
                                                                color = MaterialTheme.colorScheme.primary,
                                                            )
                                                        }
                                                    }

                                                    linkedTransfer?.state == FfiTransferState.DONE &&
                                                        linkedTransfer.localPath.isNotBlank() -> {
                                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                                            if (localExists) {
                                                                val isSaving = linkedTransfer.localPath in savingPaths
                                                                IconButton(
                                                                    enabled = !isSaving,
                                                                    onClick = {
                                                                        val path = linkedTransfer.localPath
                                                                        if (path !in savingPaths) {
                                                                            savingPaths = savingPaths + path
                                                                            scope.launch {
                                                                                try {
                                                                                    val res = withContext(Dispatchers.IO) {
                                                                                        FileUriHelper.saveFileToDownloads(
                                                                                            context = context,
                                                                                            filePath = path,
                                                                                            preferredFileName = entry.name.ifBlank { linkedTransfer.fileName },
                                                                                        )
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
                                                                ) {
                                                                    if (isSaving) {
                                                                        CircularProgressIndicator(
                                                                            modifier = Modifier.size(16.dp),
                                                                            strokeWidth = 2.dp,
                                                                            color = MaterialTheme.colorScheme.primary,
                                                                        )
                                                                    } else {
                                                                        Icon(
                                                                            imageVector = Icons.Rounded.SaveAlt,
                                                                            contentDescription = "保存到本地",
                                                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                                        )
                                                                    }
                                                                }
                                                            }
                                                            IconButton(onClick = {
                                                                FileUriHelper.openFileWithSystemApp(context, linkedTransfer.localPath)
                                                                    .onFailure { err ->
                                                                        Toast.makeText(
                                                                            context,
                                                                            ErrorHumanizer.humanize(err, "无法打开文件"),
                                                                            Toast.LENGTH_SHORT,
                                                                        ).show()
                                                                    }
                                                            }) {
                                                                Icon(
                                                                    imageVector = Icons.Rounded.FolderOpen,
                                                                    contentDescription = "打开文件",
                                                                    tint = MaterialTheme.reteColors.statusOnlineText,
                                                                )
                                                            }
                                                        }
                                                    }

                                                    linkedTransfer?.state == FfiTransferState.TRANSFERRING -> Unit

                                                    else -> {
                                                        IconButton(onClick = ::triggerPull) {
                                                            Icon(
                                                                imageVector = Icons.Rounded.Download,
                                                                contentDescription = "下载",
                                                                tint = MaterialTheme.colorScheme.primary,
                                                            )
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if (linkedTransfer?.state == FfiTransferState.TRANSFERRING) {
                                            val total = linkedTransfer.totalSize.toLong().coerceAtLeast(1L)
                                            val progress = (linkedTransfer.transferred.toLong().toFloat() / total).coerceIn(0f, 1f)
                                            LinearProgressIndicator(
                                                progress = { progress },
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .padding(start = 52.dp, end = 16.dp, bottom = 8.dp)
                                                    .height(4.dp)
                                                    .clip(RoundedCornerShape(2.dp)),
                                                color = MaterialTheme.colorScheme.primary,
                                                trackColor = MaterialTheme.colorScheme.surfaceVariant,
                                            )
                                        }
                                    }
                                }
                                HorizontalDivider(
                                    color = MaterialTheme.reteColors.subtleDivider,
                                    thickness = 0.5.dp,
                                    modifier = Modifier.padding(start = 52.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    passcodeDialogCabinet?.let { cab ->
        var input by remember(cab.shareId) { mutableStateOf("") }
        var showPasscode by remember(cab.shareId) { mutableStateOf(false) }

        AlertDialog(
            onDismissRequest = {
                if (!passcodeVerifying) {
                    passcodeDialogCabinet = null
                    passcodeDialogError = null
                }
            },
            title = { Text("输入访问口令 · ${cab.name}", maxLines = 1, overflow = TextOverflow.Ellipsis) },
            text = {
                OutlinedTextField(
                    value = input,
                    onValueChange = {
                        input = it
                        passcodeDialogError = null
                    },
                    enabled = !passcodeVerifying,
                    label = { Text("共享柜口令") },
                    isError = passcodeDialogError != null,
                    supportingText = passcodeDialogError?.let { msg -> { Text(msg) } },
                    visualTransformation = if (showPasscode) VisualTransformation.None else PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    trailingIcon = {
                        IconButton(onClick = { showPasscode = !showPasscode }) {
                            Icon(
                                imageVector = if (showPasscode) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                                contentDescription = if (showPasscode) "隐藏口令" else "显示口令",
                            )
                        }
                    },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                Button(
                    enabled = !passcodeVerifying && input.isNotBlank(),
                    onClick = {
                        loadDirectory(cab, "", input.trim(), fromPasscodeDialog = true)
                    },
                ) {
                    if (passcodeVerifying) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(15.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.onPrimary,
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("验证中…")
                    } else {
                        Text("进入")
                    }
                }
            },
            dismissButton = {
                TextButton(
                    enabled = !passcodeVerifying,
                    onClick = {
                        passcodeDialogCabinet = null
                        passcodeDialogError = null
                    },
                ) { Text("取消") }
            },
        )
    }
}
