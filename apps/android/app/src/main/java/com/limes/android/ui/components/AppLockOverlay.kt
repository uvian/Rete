package com.limes.android.ui.components

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.ContextWrapper
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.biometric.BiometricManager.Authenticators
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.limes.android.core.AppLockPrefs
import com.limes.android.core.BiometricAvailability
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ui.theme.StatusBusy
import kotlinx.coroutines.launch

@Composable
fun AppLockOverlay(
    biometricEnabled: Boolean,
    onRecoveryCodeRotated: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    // Block back navigation while locked so users cannot dismiss the lock shield.
    BackHandler(enabled = true) {}

    val context = LocalContext.current
    val activity = remember(context) { context.findFragmentActivity() }
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()

    var biometricAvailability by remember(context) {
        mutableStateOf(AppLockPrefs.checkBiometricAvailability(context))
    }
    var biometricLockedOut by rememberSaveable { mutableStateOf(false) }
    var isResumed by remember(lifecycleOwner) {
        mutableStateOf(lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED))
    }

    val canUseBiometric = biometricEnabled &&
        !biometricLockedOut &&
        biometricAvailability == BiometricAvailability.Available &&
        activity != null

    var pin by remember { mutableStateOf("") }
    var showPin by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var autoPrompted by rememberSaveable { mutableStateOf(false) }

    // Recovery mode state
    var showRecovery by rememberSaveable { mutableStateOf(false) }
    var recoveryCode by remember { mutableStateOf("") }
    var newPin by remember { mutableStateOf("") }
    var confirmNewPin by remember { mutableStateOf("") }

    // Keep a single BiometricPrompt bound to the current FragmentActivity so callbacks survive
    // configuration changes without leaking orphaned prompts or crashing after stop/destroy.
    val biometricPrompt = remember(activity) {
        activity?.let { host ->
            BiometricPrompt(
                host,
                ContextCompat.getMainExecutor(host),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        ReteEngineHolder.unlockLocallyWithBiometric()
                    }

                    override fun onAuthenticationFailed() {
                        errorMsg = "未能识别指纹或人脸，请重试或改用 PIN 码"
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        when (errorCode) {
                            BiometricPrompt.ERROR_USER_CANCELED,
                            BiometricPrompt.ERROR_NEGATIVE_BUTTON,
                            BiometricPrompt.ERROR_CANCELED,
                            -> Unit

                            BiometricPrompt.ERROR_LOCKOUT,
                            BiometricPrompt.ERROR_LOCKOUT_PERMANENT,
                            -> {
                                biometricLockedOut = true
                                errorMsg = "生物识别尝试次数过多，请改用 PIN 码解锁"
                            }

                            BiometricPrompt.ERROR_NO_BIOMETRICS -> {
                                biometricAvailability = BiometricAvailability.NoneEnrolled
                                errorMsg = "系统尚未录入指纹或人脸，请使用 PIN 码解锁"
                            }

                            BiometricPrompt.ERROR_HW_NOT_PRESENT,
                            BiometricPrompt.ERROR_HW_UNAVAILABLE,
                            -> {
                                biometricAvailability = BiometricAvailability.Unavailable
                                errorMsg = "当前生物识别硬件不可用，请使用 PIN 码解锁"
                            }

                            else -> {
                                errorMsg = errString.toString().ifBlank { "生物识别不可用，请使用 PIN 解锁" }
                            }
                        }
                    }
                },
            )
        }
    }

    DisposableEffect(lifecycleOwner, biometricPrompt, activity) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> {
                    isResumed = true
                    biometricAvailability = AppLockPrefs.checkBiometricAvailability(context)
                }

                Lifecycle.Event.ON_PAUSE -> {
                    isResumed = false
                }

                Lifecycle.Event.ON_STOP -> {
                    isResumed = false
                    if (activity?.isChangingConfigurations != true) {
                        runCatching { biometricPrompt?.cancelAuthentication() }
                    }
                }

                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            if (activity?.isChangingConfigurations != true) {
                runCatching { biometricPrompt?.cancelAuthentication() }
            }
            pin = ""
            recoveryCode = ""
            newPin = ""
            confirmNewPin = ""
        }
    }

    fun launchBiometricPrompt() {
        val host = activity ?: return
        val prompt = biometricPrompt ?: return
        if (host.isFinishing || host.isDestroyed ||
            !lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
        ) {
            return
        }
        errorMsg = null
        val info = BiometricPrompt.PromptInfo.Builder()
            .setTitle("解锁 Rete")
            .setSubtitle("验证指纹或人脸以继续访问聊天与文件")
            .setNegativeButtonText("使用 PIN 码")
            .setAllowedAuthenticators(Authenticators.BIOMETRIC_STRONG or Authenticators.BIOMETRIC_WEAK)
            .build()
        runCatching { prompt.authenticate(info) }
            .onFailure {
                errorMsg = "无法唤起生物识别，请使用 PIN 码解锁"
            }
    }

    LaunchedEffect(canUseBiometric, showRecovery, isResumed) {
        if (showRecovery) {
            runCatching { biometricPrompt?.cancelAuthentication() }
            return@LaunchedEffect
        }
        if (canUseBiometric && isResumed && !autoPrompted) {
            autoPrompted = true
            launchBiometricPrompt()
        }
    }

    fun submitPin() {
        if (busy || pin.isEmpty()) return
        busy = true
        errorMsg = null
        scope.launch {
            ReteEngineHolder.verifyAppLockPin(pin)
                .onSuccess { ok ->
                    busy = false
                    if (ok) {
                        pin = ""
                    } else {
                        errorMsg = "PIN 或密码不正确，请重试"
                    }
                }
                .onFailure { err ->
                    busy = false
                    errorMsg = err.message ?: "验证失败，请重试"
                }
        }
    }

    fun submitRecoveryReset() {
        if (busy) return
        val code = recoveryCode.trim().uppercase()
        if (code.replace("-", "").length != 24) {
            errorMsg = "请输入完整的 24 位恢复码"
            return
        }
        val np = newPin.trim()
        if (np.isNotEmpty()) {
            if (np.length < 4) {
                errorMsg = "新 PIN 密码至少需要 4 位（留空则关闭应用锁）"
                return
            }
            if (np != confirmNewPin.trim()) {
                errorMsg = "两次输入的新 PIN 不一致"
                return
            }
        }
        busy = true
        errorMsg = null
        scope.launch {
            ReteEngineHolder.resetAppLockWithRecovery(code, np.ifEmpty { null })
                .onSuccess { res ->
                    busy = false
                    if (!res.valid) {
                        errorMsg = "恢复码不正确，请核对后重试"
                        return@onSuccess
                    }
                    val rotated = res.newRecoveryCode
                    if (rotated != null) {
                        onRecoveryCodeRotated(rotated)
                    } else {
                        Toast.makeText(context, "已通过恢复码关闭应用锁", Toast.LENGTH_SHORT).show()
                    }
                }
                .onFailure { err ->
                    busy = false
                    errorMsg = err.message ?: "重置失败，请重试"
                }
        }
    }

    Surface(
        modifier = modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            // Consume all pointer events so taps never leak through to underlying content.
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        awaitPointerEvent().changes.forEach { it.consume() }
                    }
                }
            },
        color = MaterialTheme.colorScheme.background,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 28.dp, vertical = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.size(64.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Rounded.Lock,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(28.dp),
                    )
                }
            }
            Spacer(modifier = Modifier.height(16.dp))
            Text(
                text = "Rete 已锁定",
                style = MaterialTheme.typography.titleLarge,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "后台消息接收与文件传输仍在正常运行",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
            Spacer(modifier = Modifier.height(28.dp))

            if (showRecovery) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = "使用 24 位恢复码离线重置",
                        style = MaterialTheme.typography.titleMedium,
                    )
                    Text(
                        text = "不会影响任何聊天记录或本地文件。设置新 PIN 后将生成一组新的恢复码。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = recoveryCode,
                        onValueChange = {
                            recoveryCode = it.uppercase()
                            errorMsg = null
                        },
                        label = { Text("24 位恢复码") },
                        placeholder = { Text("XXXX-XXXX-XXXX-XXXX-XXXX-XXXX") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = newPin,
                        onValueChange = {
                            newPin = it
                            errorMsg = null
                        },
                        label = { Text("新 PIN 密码（留空则关闭应用锁）") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (newPin.isNotEmpty()) {
                        OutlinedTextField(
                            value = confirmNewPin,
                            onValueChange = {
                                confirmNewPin = it
                                errorMsg = null
                            },
                            label = { Text("确认新 PIN 密码") },
                            visualTransformation = PasswordVisualTransformation(),
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    if (errorMsg != null) {
                        Text(
                            text = errorMsg.orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = StatusBusy,
                        )
                    }
                    Button(
                        onClick = ::submitRecoveryReset,
                        enabled = !busy,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(44.dp),
                    ) {
                        if (busy) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                        } else {
                            Text("验证并重置")
                        }
                    }
                    TextButton(
                        onClick = {
                            showRecovery = false
                            errorMsg = null
                        },
                        modifier = Modifier.align(Alignment.CenterHorizontally),
                    ) {
                        Text("返回 PIN 解锁")
                    }
                }
            } else {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    OutlinedTextField(
                        value = pin,
                        onValueChange = {
                            pin = it
                            errorMsg = null
                        },
                        label = { Text("输入 PIN 或访问密码") },
                        singleLine = true,
                        visualTransformation = if (showPin) VisualTransformation.None else PasswordVisualTransformation(),
                        trailingIcon = {
                            IconButton(onClick = { showPin = !showPin }) {
                                Icon(
                                    imageVector = if (showPin) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                                    contentDescription = if (showPin) "隐藏密码" else "显示密码",
                                )
                            }
                        },
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Password,
                            imeAction = ImeAction.Done,
                        ),
                        keyboardActions = KeyboardActions(onDone = { submitPin() }),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(
                            text = errorMsg.orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = StatusBusy,
                        )
                    }
                    Button(
                        onClick = ::submitPin,
                        enabled = !busy && pin.isNotEmpty(),
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(44.dp),
                    ) {
                        if (busy) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                        } else {
                            Text("解锁")
                        }
                    }
                    if (canUseBiometric) {
                        OutlinedButton(
                            onClick = ::launchBiometricPrompt,
                            enabled = !busy,
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(44.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Fingerprint,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Text("指纹 / 人脸解锁")
                        }
                    } else if (biometricEnabled && biometricAvailability == BiometricAvailability.NoneEnrolled) {
                        Text(
                            text = "系统尚未录入指纹或人脸，请使用 PIN 码解锁",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    TextButton(
                        onClick = {
                            showRecovery = true
                            errorMsg = null
                        },
                        modifier = Modifier.align(Alignment.CenterHorizontally),
                    ) {
                        Text("忘记密码？使用 24 位恢复码重置")
                    }
                }
            }
        }
    }
}

@Composable
fun RecoveryCodeSavedCard(
    code: String,
    acknowledged: Boolean,
    onAckChange: (Boolean) -> Unit,
    onDone: () -> Unit,
) {
    val context = LocalContext.current
    SectionCard {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "请妥善保存一次性恢复码",
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                text = "此 24 位恢复码仅展示一次。若忘记 PIN 密码，它是离线重置应用锁、不丢失聊天记录的唯一凭证。",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = MaterialTheme.colorScheme.surfaceVariant,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = code,
                        style = MaterialTheme.typography.bodyMedium,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        cm?.setPrimaryClip(ClipData.newPlainText("Rete Recovery Code", code))
                        Toast.makeText(context, "恢复码已复制", Toast.LENGTH_SHORT).show()
                    }) {
                        Icon(
                            imageVector = Icons.Rounded.ContentCopy,
                            contentDescription = "复制恢复码",
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Checkbox(checked = acknowledged, onCheckedChange = onAckChange)
                Text(
                    text = "我已抄录或妥善保存此恢复码",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            Button(
                onClick = onDone,
                enabled = acknowledged,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("完成")
            }
        }
    }
}

private tailrec fun Context.findFragmentActivity(): FragmentActivity? = when (this) {
    is FragmentActivity -> this
    is ContextWrapper -> baseContext.findFragmentActivity()
    else -> null
}
