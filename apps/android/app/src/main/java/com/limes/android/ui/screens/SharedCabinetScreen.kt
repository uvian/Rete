package com.limes.android.ui.screens

import android.widget.Toast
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.FolderShared
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiRemoteShareCabinet
import com.limes.android.ffi.FfiShareEntry
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SharedCabinetScreen(
    uiState: ReteUiState,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var loading by remember { mutableStateOf(false) }
    var activeCabinet by remember { mutableStateOf<FfiRemoteShareCabinet?>(null) }
    var currentPath by remember { mutableStateOf("") }
    var passcode by remember { mutableStateOf<String?>(null) }
    var entries by remember { mutableStateOf<List<FfiShareEntry>>(emptyList()) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var showPasscodeDialogFor by remember { mutableStateOf<FfiRemoteShareCabinet?>(null) }

    fun loadDirectory(cab: FfiRemoteShareCabinet, relPath: String, code: String?) {
        loading = true
        errorMsg = null
        scope.launch {
            ReteEngineHolder.browseRemoteShare(cab.peerDeviceId, cab.shareId, relPath, code)
                .onSuccess { resp ->
                    if (resp.error != null) {
                        errorMsg = resp.error
                        if (resp.error?.contains("口令") == true || resp.error?.contains("密码") == true) {
                            showPasscodeDialogFor = cab
                        }
                    } else {
                        activeCabinet = cab
                        currentPath = resp.relPath
                        passcode = code
                        entries = resp.entries
                    }
                }
                .onFailure { err ->
                    errorMsg = err.message ?: "无法浏览共享目录"
                }
            loading = false
        }
    }

    LaunchedEffect(Unit) {
        loading = true
        ReteEngineHolder.discoverRemoteCabinets()
        loading = false
    }

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = {
                    IconButton(onClick = {
                        val cab = activeCabinet
                        when {
                            cab != null && currentPath.isNotEmpty() -> {
                                val parent = currentPath.substringBeforeLast('/', "")
                                loadDirectory(cab, parent, passcode)
                            }
                            cab != null -> {
                                activeCabinet = null
                                entries = emptyList()
                                currentPath = ""
                                passcode = null
                                errorMsg = null
                            }
                            else -> onBack()
                        }
                    }) {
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
                    IconButton(onClick = {
                        val cab = activeCabinet
                        if (cab != null) {
                            loadDirectory(cab, currentPath, passcode)
                        } else {
                            scope.launch {
                                loading = true
                                ReteEngineHolder.discoverRemoteCabinets()
                                loading = false
                            }
                        }
                    }) {
                        Icon(Icons.Rounded.Refresh, contentDescription = "刷新")
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = MaterialTheme.colorScheme.surface,
                ),
            )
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
                    ) {
                        items(uiState.remoteCabinets, key = { "${it.peerDeviceId}_${it.shareId}" }) { cab ->
                            SectionCard(
                                modifier = Modifier.clickable {
                                    if (cab.requiresPasscode) {
                                        showPasscodeDialogFor = cab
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
                                .padding(12.dp),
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
                    if (entries.isEmpty() && !loading) {
                        EmptyStateView(
                            icon = Icons.Rounded.Folder,
                            title = "此目录为空",
                            subtitle = "没有可下载的文件或子目录。",
                        )
                    } else {
                        LazyColumn(modifier = Modifier.fillMaxSize()) {
                            items(entries, key = { it.relPath }) { entry ->
                                Surface(
                                    color = MaterialTheme.colorScheme.surface,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            if (entry.isDir) {
                                                loadDirectory(cab, entry.relPath, passcode)
                                            }
                                        },
                                ) {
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
                                        Column(modifier = Modifier.weight(1f)) {
                                            Text(
                                                text = entry.name,
                                                style = MaterialTheme.typography.bodyLarge,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            if (!entry.isDir) {
                                                Text(
                                                    text = formatBytes(entry.size.toLong()),
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        }
                                        if (!entry.isDir) {
                                            IconButton(onClick = {
                                                scope.launch {
                                                    ReteEngineHolder.pullRemoteShare(
                                                        peerDeviceId = cab.peerDeviceId,
                                                        shareId = cab.shareId,
                                                        relPath = entry.relPath,
                                                        passcode = passcode,
                                                    ).onSuccess {
                                                        Toast.makeText(context, "已加入传输队列：${entry.name}", Toast.LENGTH_SHORT).show()
                                                    }.onFailure { err ->
                                                        Toast.makeText(context, err.message ?: "下载失败", Toast.LENGTH_LONG).show()
                                                    }
                                                }
                                            }) {
                                                Icon(
                                                    imageVector = Icons.Rounded.Download,
                                                    contentDescription = "下载",
                                                    tint = MaterialTheme.colorScheme.primary,
                                                )
                                            }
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

    showPasscodeDialogFor?.let { cab ->
        var input by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { showPasscodeDialogFor = null },
            title = { Text("输入访问口令 · ${cab.name}") },
            text = {
                OutlinedTextField(
                    value = input,
                    onValueChange = { input = it },
                    label = { Text("共享柜口令") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    val code = input.trim()
                    showPasscodeDialogFor = null
                    loadDirectory(cab, "", code)
                }) { Text("进入") }
            },
            dismissButton = {
                TextButton(onClick = { showPasscodeDialogFor = null }) { Text("取消") }
            },
        )
    }
}
