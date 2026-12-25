package com.limes.android.service

import android.Manifest
import android.app.ForegroundServiceStartNotAllowedException
import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.limes.android.MainActivity
import com.limes.android.R
import com.limes.android.core.BurnMeta
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.EnginePhase
import com.limes.android.core.MentionsMeta
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiConversationType
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ui.screens.SELF_CONV_ID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Foreground keep-alive service ensuring reliable LAN UDP multicast reception and uninterrupted
 * background QUIC transfers. Holds [WifiManager.MulticastLock] while active and exposes three
 * notification channels: low-distraction status, normal messages, and high-priority nudges.
 */
class ReteForegroundService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val lockGuard = Any()
    private var multicastLock: WifiManager.MulticastLock? = null

    override fun onCreate() {
        super.onCreate()
        ensureNotificationChannels(this)

        // Promote to foreground immediately to satisfy Android's strict FGS startup SLA.
        val initialNotification = buildStatusNotification(getString(R.string.service_notification_starting))
        if (!tryStartForegroundWithTypes(initialNotification)) {
            isRunning = false
            releaseMulticastLock()
            stopSelf()
            return
        }

        isRunning = true
        acquireMulticastLock()
        ReteEngineHolder.ensureStarted(this)

        serviceScope.launch {
            ReteEngineHolder.uiState
                .map(::formatStatusText)
                .distinctUntilChanged()
                .collect { text ->
                    notifyStatusIfAllowed(text)
                }
        }

        serviceScope.launch {
            ReteEngineHolder.events.collect { ev ->
                when (ev) {
                    is FfiCoreEvent.MessageReceived -> {
                        if (!ev.isAutoReply) {
                            val state = ReteEngineHolder.uiState.value
                            val convId = ev.message.convId
                            val isMutedConv = state.conversations.firstOrNull { it.convId == convId }?.isMuted == true
                            val selfUid = state.profile?.userId.orEmpty()
                            val mentionKind = MentionsMeta.mentionKindFor(
                                extraJson = ev.message.extraJson,
                                selfUid = selfUid,
                                senderUid = ev.message.senderUid,
                            )
                            val isDeviceLocked = isDeviceKeyguardLocked()
                            if (shouldPostMessageNotification(
                                    isAppInForeground = ReteEngineHolder.isAppInForeground.value,
                                    activeChatConvId = ReteEngineHolder.activeChatConvId.value,
                                    targetConvId = convId,
                                    isMutedConv = isMutedConv,
                                    mentionKind = mentionKind,
                                    isAppLocked = state.isAppLocked,
                                    isDeviceLocked = isDeviceLocked,
                                )
                            ) {
                                val redact = shouldRedactNotification(
                                    isAppLocked = state.isAppLocked,
                                    appLockEnabled = state.appLockEnabled,
                                    isDeviceLocked = isDeviceLocked,
                                )
                                if (redact) {
                                    postMessageNotification(
                                        title = "Rete",
                                        content = "收到一条新消息",
                                        convId = convId,
                                        convTitle = "",
                                    )
                                } else {
                                    val convTitle = resolveConversationTitle(convId)
                                    val senderName = resolveSenderName(ev.message.senderUid, convId)
                                    val preview = resolveNotificationPreview(
                                        msgType = ev.message.msgType,
                                        content = ev.message.content,
                                        extraJson = ev.message.extraJson,
                                        mentionKind = mentionKind,
                                    )
                                    postMessageNotification(
                                        title = senderName,
                                        content = preview,
                                        convId = convId,
                                        convTitle = convTitle,
                                    )
                                }
                            }
                        }
                    }

                    is FfiCoreEvent.NudgeReceived -> {
                        val state = ReteEngineHolder.uiState.value
                        val redact = shouldRedactNotification(
                            isAppLocked = state.isAppLocked,
                            appLockEnabled = state.appLockEnabled,
                            isDeviceLocked = isDeviceKeyguardLocked(),
                        )
                        if (redact) {
                            postNudgeNotification(
                                title = "Rete",
                                message = "收到一条新提醒",
                                silenced = ev.silenced,
                                convId = ev.convId,
                                convTitle = "",
                            )
                        } else {
                            val convTitle = resolveConversationTitle(ev.convId)
                            val senderName = resolveSenderName(ev.senderUid, ev.convId)
                            val title = if (ev.silenced) {
                                "$senderName 发来呼唤（静音）"
                            } else {
                                "$senderName 发来呼唤"
                            }
                            postNudgeNotification(
                                title = title,
                                message = ev.message.ifBlank { "呼唤了你" },
                                silenced = ev.silenced,
                                convId = ev.convId,
                                convTitle = convTitle,
                            )
                        }
                    }

                    is FfiCoreEvent.ClipboardTextReceived -> {
                        if (!ReteEngineHolder.isAppInForeground.value) {
                            val state = ReteEngineHolder.uiState.value
                            val redact = shouldRedactNotification(
                                isAppLocked = state.isAppLocked,
                                appLockEnabled = state.appLockEnabled,
                                isDeviceLocked = isDeviceKeyguardLocked(),
                            )
                            val clipId = ReteEngineHolder.latestClipboardIdFor(
                                ev.senderDid,
                                ev.text,
                                ev.sentAtMs.toLong(),
                            )
                            val deviceName = clipId?.let { ReteEngineHolder.findClipboardItem(it)?.senderDeviceName }
                                ?: "我的电脑"
                            postClipboardNotification(
                                senderDeviceName = deviceName,
                                previewText = ev.text,
                                clipId = clipId,
                                redact = redact,
                            )
                        }
                    }

                    else -> Unit
                }
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            isRunning = false
            releaseMulticastLock()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        if (isRunning) {
            acquireMulticastLock()
        }
        return START_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        isRunning = false
        releaseMulticastLock()
        serviceScope.cancel()
        super.onDestroy()
    }

    /**
     * Android 15 (API 35) enforces a 6-hour cumulative quota on `dataSync` foreground services.
     * Release Wi-Fi multicast resources and stop immediately to avoid `RemoteServiceException`.
     */
    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "Foreground service timeout reached (startId=$startId, fgsType=$fgsType); stopping gracefully")
        isRunning = false
        releaseMulticastLock()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun tryStartForegroundWithTypes(notification: Notification): Boolean {
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    STATUS_NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
                )
            } else {
                startForeground(STATUS_NOTIFICATION_ID, notification)
            }
            true
        } catch (err: Throwable) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && err is ForegroundServiceStartNotAllowedException) {
                Log.w(TAG, "Foreground promotion denied by system policy", err)
            } else {
                Log.w(TAG, "Failed to promote ReteForegroundService to foreground", err)
            }
            false
        }
    }

    private fun formatStatusText(state: ReteUiState): String = when (state.phase) {
        EnginePhase.Stopped -> "服务未启动"
        EnginePhase.Starting -> getString(R.string.service_notification_starting)
        EnginePhase.Running -> {
            val onlineCount = state.networkStatus?.onlinePeerCount ?: 0u
            val ip = state.networkStatus?.nics?.firstOrNull()?.ip ?: state.wifiHintIp ?: "等待 Wi-Fi"
            "在线 · $onlineCount 人 · $ip"
        }
        EnginePhase.Error -> "引擎启动异常：${state.errorMessage ?: "未知错误"}"
    }

    private fun notifyStatusIfAllowed(text: String) {
        if (!canPostNotifications()) return
        val nm = getSystemService(NotificationManager::class.java) ?: return
        runCatching {
            nm.notify(STATUS_NOTIFICATION_ID, buildStatusNotification(text))
        }.onFailure { err ->
            Log.w(TAG, "Unable to update status notification", err)
        }
    }

    private fun canPostNotifications(): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) return false
        }
        return runCatching {
            NotificationManagerCompat.from(this).areNotificationsEnabled()
        }.getOrDefault(false)
    }

    private fun isDeviceKeyguardLocked(): Boolean = runCatching {
        getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == true
    }.getOrDefault(false)

    private fun buildStatusNotification(statusText: String): Notification {
        val pendingIntent = PendingIntent.getActivity(
            this,
            STATUS_REQUEST_CODE,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL_SERVICE_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(getString(R.string.service_notification_title))
            .setContentText(statusText)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setContentIntent(pendingIntent)
            .build()
    }

    private fun buildPublicFallbackNotification(
        channelId: String,
        body: String,
        contentIntent: PendingIntent,
    ): Notification = NotificationCompat.Builder(this, channelId)
        .setSmallIcon(R.mipmap.ic_launcher)
        .setContentTitle("Rete")
        .setContentText(body)
        .setAutoCancel(true)
        .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
        .setContentIntent(contentIntent)
        .build()

    private fun resolveConversationTitle(convId: String): String {
        if (convId == SELF_CONV_ID) return "我的设备（文件传输助手）"
        val state = ReteEngineHolder.uiState.value
        val conv = state.conversations.firstOrNull { it.convId == convId }
        if (conv != null && conv.convType == FfiConversationType.GROUP) {
            return conv.title.ifBlank { "群聊" }
        }
        val uid = convId.removePrefix("dm:")
        val peer = state.peers.firstOrNull { it.userId == uid }
        if (peer != null) {
            return peer.remark.ifBlank { peer.displayName.ifBlank { conv?.title.orEmpty() } }
                .ifBlank { "同事" }
        }
        return conv?.title?.ifBlank { "会话" } ?: "会话"
    }

    private fun resolveSenderName(senderUid: String, convId: String): String {
        if (convId == SELF_CONV_ID) return "我的设备"
        val state = ReteEngineHolder.uiState.value
        val peer = state.peers.firstOrNull { it.userId == senderUid }
        val senderLabel = peer?.remark?.ifBlank { peer.displayName }?.ifBlank { null }
        val conv = state.conversations.firstOrNull { it.convId == convId }
        if (conv != null && conv.convType == FfiConversationType.GROUP) {
            val grp = conv.title.ifBlank { "群聊" }
            return if (senderLabel != null) "$senderLabel · $grp" else grp
        }
        return senderLabel ?: conv?.title?.ifBlank { null } ?: "同事"
    }

    private fun buildChatPendingIntent(convId: String, convTitle: String): PendingIntent {
        val intent = Intent(this, MainActivity::class.java).apply {
            action = ACTION_OPEN_CHAT
            // Unique data URI ensures Intent.filterEquals() distinguishes conversations even if
            // hash codes ever collide or the service is restarted.
            data = Uri.Builder()
                .scheme("rete")
                .authority("chat")
                .appendPath(convId)
                .build()
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(EXTRA_CONV_ID, convId)
            if (convTitle.isNotBlank()) {
                putExtra(EXTRA_CONV_TITLE, convTitle)
            }
        }
        return PendingIntent.getActivity(
            this,
            stableRequestCodeForConv(convId),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun postMessageNotification(
        title: String,
        content: String,
        convId: String,
        convTitle: String,
    ) {
        if (!canPostNotifications()) return
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val contentIntent = buildChatPendingIntent(convId, convTitle)
        val publicVersion = buildPublicFallbackNotification(
            channelId = CHANNEL_MESSAGES_ID,
            body = "收到一条新消息",
            contentIntent = contentIntent,
        )
        val n = NotificationCompat.Builder(this, CHANNEL_MESSAGES_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title)
            .setContentText(content)
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            // Always hide sensitive message previews on the system lock screen.
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)
            .setContentIntent(contentIntent)
            .build()
        runCatching {
            nm.notify(messageNotificationTag(convId), CHAT_NOTIFICATION_ID, n)
        }.onFailure { err ->
            Log.w(TAG, "Unable to post message notification", err)
        }
    }

    private fun postNudgeNotification(
        title: String,
        message: String,
        silenced: Boolean,
        convId: String,
        convTitle: String,
    ) {
        if (canPostNotifications()) {
            val nm = getSystemService(NotificationManager::class.java)
            if (nm != null) {
                val contentIntent = buildChatPendingIntent(convId, convTitle)
                val publicVersion = buildPublicFallbackNotification(
                    channelId = CHANNEL_NUDGE_ID,
                    body = "收到一条新提醒",
                    contentIntent = contentIntent,
                )
                val n = NotificationCompat.Builder(this, CHANNEL_NUDGE_ID)
                    .setSmallIcon(R.mipmap.ic_launcher)
                    .setContentTitle(title)
                    .setContentText(message)
                    .setAutoCancel(true)
                    .setCategory(NotificationCompat.CATEGORY_CALL)
                    .setPriority(if (silenced) NotificationCompat.PRIORITY_LOW else NotificationCompat.PRIORITY_HIGH)
                    .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                    .setPublicVersion(publicVersion)
                    .setContentIntent(contentIntent)
                    .build()
                runCatching {
                    nm.notify(nudgeNotificationTag(convId), CHAT_NOTIFICATION_ID, n)
                }.onFailure { err ->
                    Log.w(TAG, "Unable to post nudge notification", err)
                }
            }
        }
        if (!silenced) {
            triggerVibration()
        }
    }

    private fun postClipboardNotification(
        senderDeviceName: String,
        previewText: String,
        clipId: Long?,
        redact: Boolean,
    ) {
        if (!canPostNotifications()) return
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val openAppIntent = PendingIntent.getActivity(
            this,
            CLIPBOARD_NOTIFICATION_ID,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val publicVersion = buildPublicFallbackNotification(
            channelId = CHANNEL_MESSAGES_ID,
            body = "收到来自其他设备的剪贴板内容",
            contentIntent = openAppIntent,
        )
        val builder = NotificationCompat.Builder(this, CHANNEL_MESSAGES_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(if (redact) "Rete" else "来自 $senderDeviceName 的剪贴板")
            .setContentText(
                if (redact) {
                    "收到来自其他设备的剪贴板内容"
                } else {
                    previewText.replace('\n', ' ').trim().ifBlank { "（空白文本）" }
                },
            )
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)
            .setContentIntent(openAppIntent)

        if (!redact && clipId != null) {
            val copyIntent = PendingIntent.getActivity(
                this,
                CLIPBOARD_COPY_REQUEST_CODE,
                Intent(this, MainActivity::class.java).apply {
                    action = ACTION_COPY_CLIPBOARD
                    data = Uri.Builder()
                        .scheme("rete")
                        .authority("clipboard")
                        .appendPath(clipId.toString())
                        .build()
                    flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                    putExtra(EXTRA_CLIPBOARD_ID, clipId)
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            builder.addAction(0, "复制内容", copyIntent)
        }
        runCatching {
            nm.notify(CLIPBOARD_NOTIFICATION_TAG, CLIPBOARD_NOTIFICATION_ID, builder.build())
        }.onFailure { err ->
            Log.w(TAG, "Unable to post clipboard notification", err)
        }
    }

    private fun triggerVibration() {
        runCatching {
            val vibrator = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                getSystemService(VibratorManager::class.java)?.defaultVibrator
            } else {
                @Suppress("DEPRECATION")
                getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
            } ?: return
            vibrator.vibrate(
                VibrationEffect.createWaveform(longArrayOf(0, 120, 80, 160), -1),
            )
        }
    }

    private fun acquireMulticastLock() {
        synchronized(lockGuard) {
            if (multicastLock?.isHeld == true) return
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return
            runCatching {
                multicastLock = wifi.createMulticastLock(MULTICAST_LOCK_TAG).apply {
                    setReferenceCounted(false)
                    acquire()
                }
                Log.i(TAG, "Acquired Wi-Fi MulticastLock")
            }.onFailure { err ->
                Log.w(TAG, "Failed to acquire MulticastLock", err)
            }
        }
    }

    private fun releaseMulticastLock() {
        synchronized(lockGuard) {
            runCatching {
                if (multicastLock?.isHeld == true) {
                    multicastLock?.release()
                    Log.i(TAG, "Released Wi-Fi MulticastLock")
                }
            }
            multicastLock = null
        }
    }

    companion object {
        private const val TAG = "ReteForegroundService"
        private const val MULTICAST_LOCK_TAG = "ReteMulticastLock"
        private const val STATUS_NOTIFICATION_ID = 1001
        private const val STATUS_REQUEST_CODE = 0
        private const val CHAT_NOTIFICATION_ID = 2001
        const val CLIPBOARD_NOTIFICATION_ID = 2002
        const val CLIPBOARD_NOTIFICATION_TAG = "clipboard"
        private const val CLIPBOARD_COPY_REQUEST_CODE = 2003

        const val ACTION_STOP = "com.limes.android.action.STOP_SERVICE"
        const val ACTION_OPEN_CHAT = "com.limes.android.action.OPEN_CHAT"
        const val ACTION_COPY_CLIPBOARD = "com.limes.android.action.COPY_CLIPBOARD"
        const val EXTRA_CONV_ID = "com.limes.android.extra.CONV_ID"
        const val EXTRA_CONV_TITLE = "com.limes.android.extra.CONV_TITLE"
        const val EXTRA_CLIPBOARD_ID = "com.limes.android.extra.CLIPBOARD_ID"
        const val CHANNEL_SERVICE_ID = "rete_service_status"
        const val CHANNEL_MESSAGES_ID = "rete_messages"
        const val CHANNEL_NUDGE_ID = "rete_nudge"

        @Volatile
        var isRunning: Boolean = false
            private set

        internal fun shouldPostMessageNotification(
            isAppInForeground: Boolean,
            activeChatConvId: String?,
            targetConvId: String,
            isMutedConv: Boolean,
            mentionKind: String?,
            isAppLocked: Boolean,
            isDeviceLocked: Boolean,
        ): Boolean {
            if (isAppInForeground && activeChatConvId == targetConvId && !isAppLocked && !isDeviceLocked) {
                return false
            }
            if (isMutedConv) {
                return mentionKind == "me" || mentionKind == "all"
            }
            return true
        }

        internal fun shouldRedactNotification(
            isAppLocked: Boolean,
            appLockEnabled: Boolean,
            isDeviceLocked: Boolean,
        ): Boolean = isAppLocked || (appLockEnabled && isDeviceLocked)

        internal fun resolveNotificationPreview(
            msgType: FfiMessageType,
            content: String,
            extraJson: String?,
            nowMs: Long = System.currentTimeMillis(),
            mentionKind: String? = null,
        ): String {
            val burnMeta = BurnMeta.parse(extraJson)
            if (burnMeta != null) {
                return when {
                    burnMeta.isEffectivelyBurnedAt(nowMs) -> BurnMeta.DESTROYED_PLACEHOLDER
                    msgType == FfiMessageType.IMAGE -> BurnMeta.IMAGE_PLACEHOLDER
                    else -> BurnMeta.TEXT_PLACEHOLDER
                }
            }
            if (BurnMeta.hasBurnMarker(extraJson)) {
                return if (msgType == FfiMessageType.IMAGE) {
                    BurnMeta.IMAGE_PLACEHOLDER
                } else {
                    BurnMeta.TEXT_PLACEHOLDER
                }
            }
            val parsedCard = if (msgType == FfiMessageType.TEXT) {
                CardParser.parse(extraJson, "")
            } else {
                null
            }
            val basePreview = when (parsedCard) {
                is CollabCard.AckNotice -> "[收到通知] ${parsedCard.title}"
                is CollabCard.Poll -> {
                    val tag = if (parsedCard.mode == "jielong") "接龙" else "投票"
                    "[$tag] ${parsedCard.title}"
                }
                is CollabCard.Raffle -> "[抓阄] ${parsedCard.title}"
                is CollabCard.Sticker -> "[表情]"
                null -> when (msgType) {
                    FfiMessageType.IMAGE -> "[图片]"
                    FfiMessageType.FILE -> "[文件] ${content.ifBlank { "附件" }}"
                    FfiMessageType.FOLDER -> "[文件夹] ${content.ifBlank { "文件夹" }}"
                    else -> content.ifBlank { "[媒体/文件消息]" }
                }
            }
            val prefix = when (mentionKind) {
                "me" -> "[有人@我] "
                "all" -> "[@所有人] "
                else -> ""
            }
            return prefix + basePreview
        }

        internal fun stableRequestCodeForConv(convId: String): Int =
            ((convId.hashCode() and 0x7FFFFFFF) % 990_000_000) + 10_000

        internal fun messageNotificationTag(convId: String): String = "msg:$convId"

        internal fun nudgeNotificationTag(convId: String): String = "nudge:$convId"

        fun ensureNotificationChannels(context: Context) {
            val nm = context.getSystemService(NotificationManager::class.java) ?: return

            val serviceChannel = NotificationChannel(
                CHANNEL_SERVICE_ID,
                context.getString(R.string.channel_service_name),
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = context.getString(R.string.channel_service_desc)
                setShowBadge(false)
            }

            val messagesChannel = NotificationChannel(
                CHANNEL_MESSAGES_ID,
                context.getString(R.string.channel_messages_name),
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                description = context.getString(R.string.channel_messages_desc)
                lockscreenVisibility = Notification.VISIBILITY_PRIVATE
            }

            val nudgeChannel = NotificationChannel(
                CHANNEL_NUDGE_ID,
                context.getString(R.string.channel_nudge_name),
                NotificationManager.IMPORTANCE_HIGH,
            ).apply {
                description = context.getString(R.string.channel_nudge_desc)
                enableVibration(true)
                vibrationPattern = longArrayOf(0, 120, 80, 160)
                lockscreenVisibility = Notification.VISIBILITY_PRIVATE
            }

            nm.createNotificationChannels(listOf(serviceChannel, messagesChannel, nudgeChannel))
        }

        fun ensureRunning(context: Context) {
            if (!isRunning) {
                start(context)
            }
        }

        fun start(context: Context) {
            val intent = Intent(context, ReteForegroundService::class.java)
            try {
                ContextCompat.startForegroundService(context, intent)
            } catch (err: Throwable) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && err is ForegroundServiceStartNotAllowedException) {
                    Log.w(TAG, "Unable to start ReteForegroundService from background", err)
                } else {
                    Log.w(TAG, "Unable to start ReteForegroundService", err)
                }
            }
        }
    }
}
