package com.limes.android.ui.screens.profile

import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.AppLockPrefs
import com.limes.android.core.BiometricAvailability
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.RecoveryCodeSavedCard
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.reteSwitchColors
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

private enum class AppLockSheetMode {
    SetupNew,
    Manage,
    ChangePin,
    DisablePin,
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun AppLockSettingsSheet(
    uiState: ReteUiState,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val busyTextColor = MaterialTheme.reteColors.statusBusyText
    val biometricAvailability = remember(context) {
        AppLockPrefs.checkBiometricAvailability(context)
    }

    var mode by remember {
        mutableStateOf(if (uiState.appLockEnabled) AppLockSheetMode.Manage else AppLockSheetMode.SetupNew)
    }
    var currentPin by remember { mutableStateOf("") }
    var newPin by remember { mutableStateOf("") }
    var confirmPin by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    var generatedRecoveryCode by remember { mutableStateOf<String?>(null) }
    var recoveryAck by remember { mutableStateOf(false) }

    fun resetFields() {
        currentPin = ""
        newPin = ""
        confirmPin = ""
        errorMsg = null
    }

    ModalBottomSheet(
        onDismissRequest = {
            if (generatedRecoveryCode == null && !busy) {
                onDismiss()
            }
        },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            val recovery = generatedRecoveryCode
            if (recovery != null) {
                RecoveryCodeSavedCard(
                    code = recovery,
                    acknowledged = recoveryAck,
                    onAckChange = { recoveryAck = it },
                    onDone = {
                        generatedRecoveryCode = null
                        recoveryAck = false
                        mode = AppLockSheetMode.Manage
                        resetFields()
                    },
                )
            } else when (mode) {
                AppLockSheetMode.SetupNew -> {
                    Text("启用应用锁", style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "锁定后仅遮蔽界面并隐藏通知预览，后台消息接收与文件传输不受影响。启用时将生成一次性 24 位恢复码。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = newPin,
                        onValueChange = { newPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("设置 PIN 或密码（至少 4 位）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = confirmPin,
                        onValueChange = { confirmPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("再次确认 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = busyTextColor)
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = onDismiss,
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        ) { Text("取消") }
                        Button(
                            enabled = !busy,
                            onClick = {
                                if (newPin.length < 4) {
                                    errorMsg = "PIN 或密码至少需要 4 位"
                                    return@Button
                                }
                                if (newPin != confirmPin) {
                                    errorMsg = "两次输入的密码不一致"
                                    return@Button
                                }
                                busy = true
                                scope.launch {
                                    ReteEngineHolder.setAppLockPin(newPin)
                                        .onSuccess { code ->
                                            busy = false
                                            recoveryAck = false
                                            generatedRecoveryCode = code
                                        }
                                        .onFailure { err ->
                                            busy = false
                                            errorMsg = ErrorHumanizer.humanize(err, "启用失败，请重试")
                                        }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            if (busy) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(16.dp),
                                    strokeWidth = 2.dp,
                                    color = MaterialTheme.colorScheme.onPrimary,
                                )
                            } else {
                                Text("启用应用锁")
                            }
                        }
                    }
                }

                AppLockSheetMode.Manage -> {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "应用锁设置",
                            style = MaterialTheme.typography.titleLarge,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedButton(
                            onClick = {
                                scope.launch {
                                    ReteEngineHolder.lockApp()
                                        .onSuccess { onDismiss() }
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "锁屏失败，请重试"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                        ) {
                            Icon(Icons.Rounded.Lock, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("立即锁屏", maxLines = 1)
                        }
                    }

                    // Biometric quick unlock switch (local preference, backed by PIN lock)
                    SectionCard {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text("指纹 / 人脸快捷解锁", style = MaterialTheme.typography.titleSmall)
                                Text(
                                    text = when (biometricAvailability) {
                                        BiometricAvailability.Available -> "快捷解锁仅对本机生效，仍受 PIN 密码保护"
                                        BiometricAvailability.NoneEnrolled -> "设备未录入指纹或人脸，当前仅支持 PIN"
                                        BiometricAvailability.Unavailable -> "此设备暂不支持生物识别，自动使用 PIN"
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            Spacer(modifier = Modifier.width(12.dp))
                            Switch(
                                checked = uiState.appLockBiometricEnabled && biometricAvailability == BiometricAvailability.Available,
                                enabled = biometricAvailability == BiometricAvailability.Available,
                                colors = reteSwitchColors(),
                                onCheckedChange = { enabled ->
                                    ReteEngineHolder.setBiometricEnabled(context, enabled)
                                    Toast.makeText(
                                        context,
                                        if (enabled) "已开启生物识别快捷解锁" else "已关闭生物识别快捷解锁",
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                },
                            )
                        }
                    }

                    // Auto-lock background timeout chips
                    Text(
                        text = "退到后台自动锁定时间",
                        style = MaterialTheme.typography.titleSmall,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        AppLockPrefs.TIMEOUT_OPTIONS.forEach { (secs, label) ->
                            FilterChip(
                                selected = uiState.appLockTimeoutSeconds == secs,
                                onClick = { ReteEngineHolder.setLockTimeoutSeconds(context, secs) },
                                label = { Text(label) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                                    selectedLabelColor = MaterialTheme.colorScheme.primary,
                                ),
                            )
                        }
                    }

                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.ChangePin },
                            modifier = Modifier.weight(1f),
                        ) { Text("修改 PIN 密码", maxLines = 1, overflow = TextOverflow.Ellipsis) }
                        TextButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.DisablePin },
                            modifier = Modifier.weight(1f),
                        ) { Text("关闭应用锁", color = busyTextColor, maxLines = 1) }
                    }
                }

                AppLockSheetMode.ChangePin -> {
                    Text("修改 PIN 密码", style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "验证当前密码后可设置新密码，并自动轮换生成新的 24 位一次性恢复码。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = currentPin,
                        onValueChange = { currentPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("当前 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = newPin,
                        onValueChange = { newPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("新 PIN 或密码（至少 4 位）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = confirmPin,
                        onValueChange = { confirmPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("确认新 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = busyTextColor)
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.Manage },
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        ) { Text("返回") }
                        Button(
                            enabled = !busy,
                            onClick = {
                                if (currentPin.isEmpty()) {
                                    errorMsg = "请输入当前密码"
                                    return@Button
                                }
                                if (newPin.length < 4) {
                                    errorMsg = "新 PIN 或密码至少需要 4 位"
                                    return@Button
                                }
                                if (newPin != confirmPin) {
                                    errorMsg = "两次输入的新密码不一致"
                                    return@Button
                                }
                                busy = true
                                scope.launch {
                                    val verify = ReteEngineHolder.verifyAppLockPin(currentPin)
                                    val validOld = verify.getOrNull()
                                    if (validOld != true) {
                                        busy = false
                                        errorMsg = verify.exceptionOrNull()?.let {
                                            ErrorHumanizer.humanize(it, "当前密码不正确")
                                        } ?: "当前密码不正确"
                                        return@launch
                                    }
                                    ReteEngineHolder.setAppLockPin(newPin)
                                        .onSuccess { code ->
                                            busy = false
                                            recoveryAck = false
                                            generatedRecoveryCode = code
                                        }
                                        .onFailure { err ->
                                            busy = false
                                            errorMsg = ErrorHumanizer.humanize(err, "修改失败，请重试")
                                        }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) { Text(if (busy) "保存中…" else "确认修改") }
                    }
                }

                AppLockSheetMode.DisablePin -> {
                    Text("关闭应用锁", style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "请输入当前 PIN 或密码以关闭应用锁保护。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = currentPin,
                        onValueChange = { currentPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("当前 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = busyTextColor)
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.Manage },
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        ) { Text("返回") }
                        Button(
                            enabled = !busy && currentPin.isNotEmpty(),
                            onClick = {
                                busy = true
                                scope.launch {
                                    ReteEngineHolder.disableAppLockPin(currentPin)
                                        .onSuccess { ok ->
                                            busy = false
                                            if (ok) {
                                                Toast.makeText(context, "应用锁已关闭", Toast.LENGTH_SHORT).show()
                                                onDismiss()
                                            } else {
                                                errorMsg = "当前密码不正确"
                                            }
                                        }
                                        .onFailure { err ->
                                            busy = false
                                            errorMsg = ErrorHumanizer.humanize(err, "关闭失败，请重试")
                                        }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) { Text(if (busy) "验证中…" else "确认关闭") }
                    }
                }
            }
        }
    }
}
