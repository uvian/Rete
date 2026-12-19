package com.limes.android.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import com.limes.android.MainActivity
import com.limes.android.R
import com.limes.android.core.EnginePhase
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiConversationType
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ui.screens.SELF_CONV_ID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Foreground keep-alive service ensuring reliable LAN UDP multicast reception and uninterrupted
 * background QUIC transfers. Holds [WifiManager.MulticastLock] while active and exposes three
 * notification channels: low-distraction status, normal messages, and high-priority nudges.
 */
class ReteForegroundService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var multicastLock: WifiManager.MulticastLock? = null
    private var nextNotifyId = 2000

    override fun onCreate() {
        super.onCreate()
        ensureNotificationChannels(this)
        acquireMulticastLock()
        ReteEngineHolder.ensureStarted(this)
        startForegroundWithTypes(buildStatusNotification(getString(R.string.service_notification_starting)))

        serviceScope.launch {
            ReteEngineHolder.uiState.collect { state ->
                val text = when (state.phase) {
                    EnginePhase.Stopped -> "服务未启动"
                    EnginePhase.Starting -> getString(R.string.service_notification_starting)
                    EnginePhase.Running -> {
                        val onlineCount = state.networkStatus?.onlinePeerCount ?: 0u
                        val ip = state.networkStatus?.nics?.firstOrNull()?.ip ?: state.wifiHintIp ?: "等待 Wi-Fi"
                        "在线 · $onlineCount 人 · $ip"
                    }
                    EnginePhase.Error -> "引擎启动异常：${state.errorMessage ?: "未知错误"}"
                }
                val nm = getSystemService(NotificationManager::class.java)
                nm?.notify(STATUS_NOTIFICATION_ID, buildStatusNotification(text))
            }
        }

        serviceScope.launch {
            ReteEngineHolder.events.collect { ev ->
                when (ev) {
                    is FfiCoreEvent.MessageReceived -> {
                        if (!ev.isAutoReply) {
                            val state = ReteEngineHolder.uiState.value
                            val convId = ev.message.convId
                            val convTitle = resolveConversationTitle(convId)
                            val senderName = resolveSenderName(ev.message.senderUid, convId)
                            val preview = when (ev.message.msgType) {
                                FfiMessageType.IMAGE -> "[图片]"
                                FfiMessageType.FILE -> "[文件] ${ev.message.content.ifBlank { "附件" }}"
                                FfiMessageType.FOLDER -> "[文件夹] ${ev.message.content.ifBlank { "文件夹" }}"
                                else -> ev.message.content.ifBlank { "[媒体/文件消息]" }
                            }
                            if (state.isAppLocked) {
                                postMessageNotification(
                                    title = "Rete",
                                    content = "收到一条新消息",
                                    convId = convId,
                                    convTitle = "",
                                    isPrivate = true,
                                )
                            } else {
                                postMessageNotification(
                                    title = senderName,
                                    content = preview,
                                    convId = convId,
                                    convTitle = convTitle,
                                    isPrivate = false,
                                )
                            }
                        }
                    }

                    is FfiCoreEvent.NudgeReceived -> {
                        val state = ReteEngineHolder.uiState.value
                        val convTitle = resolveConversationTitle(ev.convId)
                        val senderName = resolveSenderName(ev.senderUid, ev.convId)
                        if (state.isAppLocked) {
                            postNudgeNotification(
                                title = "Rete",
                                message = "收到一条新提醒",
                                silenced = ev.silenced,
                                convId = ev.convId,
                                convTitle = "",
                                isPrivate = true,
                            )
                        } else {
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
                                isPrivate = false,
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
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        releaseMulticastLock()
        serviceScope.cancel()
        super.onDestroy()
    }

    /**
     * Android 15 (API 35) enforces a 6-hour cumulative quota on `dataSync` foreground services.
     * Release Wi-Fi multicast resources and stop gracefully to avoid `RemoteServiceException`.
     */
    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "Foreground service timeout reached (startId=$startId, fgsType=$fgsType); stopping gracefully")
        releaseMulticastLock()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf(startId)
    }

    private fun startForegroundWithTypes(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                STATUS_NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
        } else {
            startForeground(STATUS_NOTIFICATION_ID, notification)
        }
    }

    private fun buildStatusNotification(statusText: String): Notification {
        val pendingIntent = PendingIntent.getActivity(
            this,
            0,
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
            .setContentIntent(pendingIntent)
            .build()
    }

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

    private fun allocateNotifyId(): Int {
        val id = nextNotifyId++
        if (nextNotifyId > 99_999) nextNotifyId = 2_000
        return id
    }

    private fun buildChatPendingIntent(convId: String, convTitle: String, requestCode: Int): PendingIntent =
        PendingIntent.getActivity(
            this,
            requestCode,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                putExtra(EXTRA_CONV_ID, convId)
                if (convTitle.isNotBlank()) {
                    putExtra(EXTRA_CONV_TITLE, convTitle)
                }
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

    private fun postMessageNotification(
        title: String,
        content: String,
        convId: String,
        convTitle: String,
        isPrivate: Boolean,
    ) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val id = allocateNotifyId()
        val n = NotificationCompat.Builder(this, CHANNEL_MESSAGES_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title)
            .setContentText(content)
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setVisibility(
                if (isPrivate) NotificationCompat.VISIBILITY_PRIVATE else NotificationCompat.VISIBILITY_PUBLIC,
            )
            .setContentIntent(buildChatPendingIntent(convId, convTitle, id))
            .build()
        nm.notify(id, n)
    }

    private fun postNudgeNotification(
        title: String,
        message: String,
        silenced: Boolean,
        convId: String,
        convTitle: String,
        isPrivate: Boolean,
    ) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val id = allocateNotifyId()
        val n = NotificationCompat.Builder(this, CHANNEL_NUDGE_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title)
            .setContentText(message)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(if (silenced) NotificationCompat.PRIORITY_LOW else NotificationCompat.PRIORITY_HIGH)
            .setVisibility(
                if (isPrivate) NotificationCompat.VISIBILITY_PRIVATE else NotificationCompat.VISIBILITY_PUBLIC,
            )
            .setContentIntent(buildChatPendingIntent(convId, convTitle, id))
            .build()
        nm.notify(id, n)
        if (!silenced) {
            triggerVibration()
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

    private fun releaseMulticastLock() {
        runCatching {
            if (multicastLock?.isHeld == true) {
                multicastLock?.release()
                Log.i(TAG, "Released Wi-Fi MulticastLock")
            }
        }
        multicastLock = null
    }

    companion object {
        private const val TAG = "ReteForegroundService"
        private const val MULTICAST_LOCK_TAG = "ReteMulticastLock"
        private const val STATUS_NOTIFICATION_ID = 1001

        const val ACTION_STOP = "com.limes.android.action.STOP_SERVICE"
        const val EXTRA_CONV_ID = "com.limes.android.extra.CONV_ID"
        const val EXTRA_CONV_TITLE = "com.limes.android.extra.CONV_TITLE"
        const val CHANNEL_SERVICE_ID = "rete_service_status"
        const val CHANNEL_MESSAGES_ID = "rete_messages"
        const val CHANNEL_NUDGE_ID = "rete_nudge"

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
            }

            val nudgeChannel = NotificationChannel(
                CHANNEL_NUDGE_ID,
                context.getString(R.string.channel_nudge_name),
                NotificationManager.IMPORTANCE_HIGH,
            ).apply {
                description = context.getString(R.string.channel_nudge_desc)
                enableVibration(true)
                vibrationPattern = longArrayOf(0, 120, 80, 160)
            }

            nm.createNotificationChannels(listOf(serviceChannel, messagesChannel, nudgeChannel))
        }

        fun start(context: Context) {
            val intent = Intent(context, ReteForegroundService::class.java)
            runCatching {
                ContextCompat.startForegroundService(context, intent)
            }.onFailure { err ->
                Log.w(TAG, "Unable to start ReteForegroundService", err)
            }
        }
    }
}
