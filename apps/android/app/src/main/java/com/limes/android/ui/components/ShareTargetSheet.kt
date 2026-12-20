package com.limes.android.ui.components

import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material.icons.automirrored.rounded.Notes
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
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
import com.limes.android.core.EnginePhase
import com.limes.android.core.FileUriHelper
import com.limes.android.core.IncomingSharePayload
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareTargetSheet(
    payload: IncomingSharePayload,
    uiState: ReteUiState,
    onDismiss: () -> Unit,
    onSentOpenChat: (convId: String, title: String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var searchQuery by remember { mutableStateOf("") }
    var sendingStatus by remember { mutableStateOf<String?>(null) }
    var firstFileName by remember(payload.id) { mutableStateOf<String?>(null) }

    LaunchedEffect(payload.id) {
        val firstUri = payload.streamUris.firstOrNull() ?: return@LaunchedEffect
        val resolved = withContext(Dispatchers.IO) {
            FileUriHelper.peekDisplayName(context, firstUri)
        }
        firstFileName = resolved
    }

    fun sendToTarget(target: ConversationPickerItem) {
        if (sendingStatus != null || !target.enabled) return
        sendingStatus = "正在准备发送…"
        scope.launch {
            val readyState = withTimeoutOrNull(8_000L) {
                ReteEngineHolder.uiState.first {
                    it.phase == EnginePhase.Running || it.phase == EnginePhase.Error
                }
            }
            if (readyState == null || readyState.phase != EnginePhase.Running) {
                sendingStatus = null
                Toast.makeText(context, "核心引擎尚未就绪，请稍后再试", Toast.LENGTH_LONG).show()
                return@launch
            }

            val totalCount = payload.streamUris.size + if (payload.hasText) 1 else 0
            var doneCount = 0
            var failedCount = 0
            var firstError: String? = null

            for ((index, uri) in payload.streamUris.withIndex()) {
                currentCoroutineContext().ensureActive()
                sendingStatus = "正在处理并发送文件（${index + 1}/$totalCount）…"
                val copyRes = withContext(Dispatchers.IO) {
                    FileUriHelper.copyUriToCache(context, uri)
                }
                val copyErr = copyRes.exceptionOrNull()
                if (copyErr is CancellationException) throw copyErr
                val copiedFile: File? = copyRes.getOrNull()
                if (copiedFile == null) {
                    failedCount++
                    if (firstError == null) {
                        firstError = copyErr?.message ?: "无法读取共享文件"
                    }
                    continue
                }
                ReteEngineHolder.sendFile(target.convId, copiedFile.absolutePath)
                    .onSuccess { doneCount++ }
                    .onFailure { err ->
                        failedCount++
                        if (firstError == null) firstError = err.message ?: "文件发送失败"
                        withContext(Dispatchers.IO) {
                            runCatching { copiedFile.delete() }
                        }
                    }
            }

            val shareText = payload.text
            if (!shareText.isNullOrBlank()) {
                sendingStatus = "正在发送文本消息…"
                ReteEngineHolder.sendText(target.convId, shareText, null)
                    .onSuccess { doneCount++ }
                    .onFailure { err ->
                        failedCount++
                        if (firstError == null) firstError = err.message ?: "文本发送失败"
                    }
            }

            sendingStatus = null
            val tip = when {
                failedCount == 0 -> "已发送 $doneCount 项至 ${target.title}"
                doneCount > 0 -> "已发送 $doneCount 项，$failedCount 项失败（${firstError.orEmpty()}）"
                else -> firstError ?: "发送失败"
            }
            Toast.makeText(context, tip, if (failedCount == 0) Toast.LENGTH_SHORT else Toast.LENGTH_LONG).show()
            if (doneCount > 0) {
                onSentOpenChat(target.convId, target.title)
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = { if (sendingStatus == null) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "选择发送目标",
                style = MaterialTheme.typography.titleLarge,
            )

            SectionCard {
                Row(
                    modifier = Modifier.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = MaterialTheme.colorScheme.primaryContainer,
                        modifier = Modifier.size(38.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = if (payload.hasFiles) {
                                    Icons.AutoMirrored.Rounded.InsertDriveFile
                                } else {
                                    Icons.AutoMirrored.Rounded.Notes
                                },
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        val headline = when {
                            payload.streamUris.size > 1 -> "待发送 ${payload.streamUris.size} 个文件"
                            payload.streamUris.size == 1 -> firstFileName ?: "待发送 1 个文件"
                            else -> "待发送文本内容"
                        }
                        Text(
                            text = headline,
                            style = MaterialTheme.typography.titleSmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        val detail = when {
                            payload.hasText -> payload.text.orEmpty().replace('\n', ' ').trim()
                            payload.streamUris.size > 1 && firstFileName != null -> "首个文件：$firstFileName 等"
                            else -> "将安全拷贝至本地缓存后通过局域网直传"
                        }
                        Text(
                            text = detail,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }

            if (sendingStatus != null) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(18.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        Text(
                            text = sendingStatus.orEmpty(),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }

            ConversationPickerList(
                uiState = uiState,
                searchQuery = searchQuery,
                onSearchQueryChange = { searchQuery = it },
                allowGroups = !payload.hasFiles,
                groupDisabledReason = "群聊暂不支持直接分享文件",
                enabled = sendingStatus == null,
                onSelect = ::sendToTarget,
            )
        }
    }
}
