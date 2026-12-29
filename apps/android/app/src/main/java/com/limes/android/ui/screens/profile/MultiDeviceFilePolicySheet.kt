package com.limes.android.ui.screens.profile

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Smartphone
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.ffi.FfiDeviceAutoReceiveRule
import com.limes.android.ffi.FfiDeviceType
import com.limes.android.ffi.FfiMultiDeviceFileMode
import com.limes.android.ffi.FfiMultiDeviceFilePolicy
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.reteSwitchColors
import com.limes.android.ui.theme.reteColors

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MultiDeviceFilePolicySheet(
    ownDevices: List<FfiOwnDevice>,
    currentPolicy: FfiMultiDeviceFilePolicy?,
    loadingPolicy: Boolean,
    savingPolicy: Boolean,
    onDismiss: () -> Unit,
    onRefresh: () -> Unit,
    onManageDevices: () -> Unit,
    onUpdatePolicy: (
        mode: FfiMultiDeviceFileMode,
        primaryDeviceId: String?,
        overrides: List<FfiDeviceAutoReceiveRule>,
    ) -> Unit,
) {
    val activeDevices = remember(ownDevices) {
        ownDevices
            .filter { !it.isRevoked }
            .sortedWith(
                compareBy<FfiOwnDevice> { if (it.deviceType == FfiDeviceType.DESKTOP) 0 else 1 }
                    .thenBy { it.deviceId.lowercase() },
            )
    }
    val effectivePrimaryId = remember(activeDevices, currentPolicy) {
        val fromCore = currentPolicy?.effectivePrimaryDeviceId
        if (!fromCore.isNullOrBlank() && activeDevices.any { it.deviceId.equals(fromCore, ignoreCase = true) }) {
            fromCore
        } else {
            activeDevices.firstOrNull()?.deviceId
        }
    }

    ModalBottomSheet(
        onDismissRequest = { if (!savingPolicy) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 560.dp)
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "多设备文件接收",
                    style = MaterialTheme.typography.titleLarge,
                    modifier = Modifier.weight(1f),
                )
                if (activeDevices.size >= 3) {
                    IconButton(
                        enabled = !loadingPolicy && !savingPolicy,
                        onClick = onRefresh,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Refresh,
                            contentDescription = "刷新设备列表",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }

            when {
                loadingPolicy && activeDevices.isEmpty() -> {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 28.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        CircularProgressIndicator(modifier = Modifier.size(24.dp), strokeWidth = 2.dp)
                    }
                }

                activeDevices.size <= 2 -> {
                    SectionCard {
                        Column(
                            modifier = Modifier.padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Row(
                                verticalAlignment = Alignment.Top,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Info,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier
                                        .padding(top = 2.dp)
                                        .size(18.dp),
                                )
                                Text(
                                    text = "当前仅绑定 ${activeDevices.size} 台设备，文件默认点对点直发；绑定 3 台及以上设备后可配置默认接收主设备与接收方式",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            OutlinedButton(
                                onClick = onManageDevices,
                                modifier = Modifier.align(Alignment.End),
                            ) {
                                Text("管理设备")
                            }
                        }
                    }
                }

                else -> {
                    val currentMode = currentPolicy?.mode ?: FfiMultiDeviceFileMode.PRIMARY_DEVICE
                    val currentOverrides = currentPolicy?.perDeviceAutoReceive.orEmpty()

                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(4.dp),
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            listOf(
                                FfiMultiDeviceFileMode.PRIMARY_DEVICE to "默认接收主设备",
                                FfiMultiDeviceFileMode.ASK_ALL to "所有设备均询问接收",
                            ).forEach { (mode, label) ->
                                val selected = currentMode == mode
                                Surface(
                                    shape = RoundedCornerShape(8.dp),
                                    color = if (selected) MaterialTheme.colorScheme.surface else Color.Transparent,
                                    shadowElevation = if (selected) 1.dp else 0.dp,
                                    modifier = Modifier
                                        .weight(1f)
                                        .height(36.dp)
                                        .clickable(enabled = !savingPolicy && !selected) {
                                            onUpdatePolicy(
                                                mode,
                                                currentPolicy?.primaryDeviceId,
                                                currentOverrides,
                                            )
                                        },
                                ) {
                                    Box(contentAlignment = Alignment.Center) {
                                        Text(
                                            text = label,
                                            style = MaterialTheme.typography.labelMedium,
                                            color = if (selected) {
                                                MaterialTheme.colorScheme.onSurface
                                            } else {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            },
                                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        }
                    }

                    if (currentMode == FfiMultiDeviceFileMode.ASK_ALL) {
                        SectionCard {
                            Row(
                                modifier = Modifier.padding(14.dp),
                                verticalAlignment = Alignment.Top,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Info,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier
                                        .padding(top = 2.dp)
                                        .size(18.dp),
                                )
                                Text(
                                    text = "新文件到达时，所有在线设备都会收到确认提醒；任意一台设备点击接收或下载后，其余设备将自动关闭提醒。",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    } else {
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "默认接收主设备",
                                        style = MaterialTheme.typography.titleSmall,
                                    )
                                    Text(
                                        text = "默认首个加入的桌面端",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                Text(
                                    text = "仅决定文件默认落盘设备，任意已配对设备均可建群与聊天",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }

                            activeDevices.forEach { dev ->
                                val isPrimary = effectivePrimaryId != null &&
                                    dev.deviceId.equals(effectivePrimaryId, ignoreCase = true)
                                Surface(
                                    shape = RoundedCornerShape(10.dp),
                                    color = if (isPrimary) {
                                        MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f)
                                    } else {
                                        MaterialTheme.colorScheme.surface
                                    },
                                    border = BorderStroke(
                                        width = 1.dp,
                                        color = if (isPrimary) {
                                            MaterialTheme.colorScheme.primary.copy(alpha = 0.5f)
                                        } else {
                                            MaterialTheme.reteColors.subtleDivider
                                        },
                                    ),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable(enabled = !savingPolicy && !isPrimary) {
                                            val nextOverrides = currentOverrides.filterNot { rule ->
                                                rule.deviceId.equals(dev.deviceId, ignoreCase = true) ||
                                                    (effectivePrimaryId != null &&
                                                        rule.deviceId.equals(effectivePrimaryId, ignoreCase = true))
                                            }
                                            onUpdatePolicy(
                                                FfiMultiDeviceFileMode.PRIMARY_DEVICE,
                                                dev.deviceId,
                                                nextOverrides,
                                            )
                                        },
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        RadioButton(
                                            selected = isPrimary,
                                            enabled = !savingPolicy,
                                            onClick = {
                                                if (!isPrimary) {
                                                    val nextOverrides = currentOverrides.filterNot { rule ->
                                                        rule.deviceId.equals(dev.deviceId, ignoreCase = true) ||
                                                            (effectivePrimaryId != null &&
                                                                rule.deviceId.equals(effectivePrimaryId, ignoreCase = true))
                                                    }
                                                    onUpdatePolicy(
                                                        FfiMultiDeviceFileMode.PRIMARY_DEVICE,
                                                        dev.deviceId,
                                                        nextOverrides,
                                                    )
                                                }
                                            },
                                            modifier = Modifier.size(20.dp),
                                        )
                                        Icon(
                                            imageVector = if (dev.deviceType == FfiDeviceType.ANDROID) {
                                                Icons.Rounded.Smartphone
                                            } else {
                                                Icons.Rounded.Computer
                                            },
                                            contentDescription = null,
                                            tint = if (isPrimary) {
                                                MaterialTheme.colorScheme.primary
                                            } else {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            },
                                            modifier = Modifier.size(18.dp),
                                        )
                                        Column(
                                            modifier = Modifier.weight(1f),
                                            verticalArrangement = Arrangement.spacedBy(2.dp),
                                        ) {
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                Text(
                                                    text = dev.deviceName,
                                                    style = MaterialTheme.typography.titleSmall,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.weight(1f, fill = false),
                                                )
                                                if (dev.isCurrent) {
                                                    Surface(
                                                        shape = RoundedCornerShape(4.dp),
                                                        color = MaterialTheme.colorScheme.surfaceVariant,
                                                    ) {
                                                        Text(
                                                            text = "本机",
                                                            style = MaterialTheme.typography.labelSmall,
                                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                            modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                        )
                                                    }
                                                }
                                            }
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(5.dp),
                                            ) {
                                                Box(
                                                    modifier = Modifier
                                                        .size(6.dp)
                                                        .clip(CircleShape)
                                                        .background(
                                                            if (dev.isOnline) {
                                                                MaterialTheme.reteColors.statusOnlineText
                                                            } else {
                                                                MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)
                                                            },
                                                        ),
                                                )
                                                Text(
                                                    text = if (dev.isOnline) "在线" else "离线",
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        }
                                        if (isPrimary) {
                                            Surface(
                                                shape = RoundedCornerShape(6.dp),
                                                color = MaterialTheme.colorScheme.primaryContainer,
                                            ) {
                                                Text(
                                                    text = "默认接收主设备",
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.reteColors.brandText,
                                                    fontWeight = FontWeight.Medium,
                                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        HorizontalDivider(
                            color = MaterialTheme.reteColors.subtleDivider,
                            thickness = 0.5.dp,
                        )

                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(
                                    text = "副设备主动接收",
                                    style = MaterialTheme.typography.titleSmall,
                                )
                                Text(
                                    text = "开启后小于阈值自动下载、超过阈值询问；关闭后仅同步记录并按需点击下载",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }

                            val secondaryDevices = activeDevices.filter {
                                effectivePrimaryId == null || !it.deviceId.equals(effectivePrimaryId, ignoreCase = true)
                            }
                            SectionCard {
                                Column {
                                    secondaryDevices.forEachIndexed { idx, dev ->
                                        val enabled = currentOverrides.firstOrNull {
                                            it.deviceId.equals(dev.deviceId, ignoreCase = true)
                                        }?.enabled ?: false
                                        Row(
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .padding(horizontal = 12.dp, vertical = 10.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                                        ) {
                                            Icon(
                                                imageVector = if (dev.deviceType == FfiDeviceType.ANDROID) {
                                                    Icons.Rounded.Smartphone
                                                } else {
                                                    Icons.Rounded.Computer
                                                },
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                modifier = Modifier.size(18.dp),
                                            )
                                            Column(
                                                modifier = Modifier.weight(1f),
                                                verticalArrangement = Arrangement.spacedBy(2.dp),
                                            ) {
                                                Row(
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                ) {
                                                    Text(
                                                        text = dev.deviceName,
                                                        style = MaterialTheme.typography.titleSmall,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                        modifier = Modifier.weight(1f, fill = false),
                                                    )
                                                    if (dev.isCurrent) {
                                                        Surface(
                                                            shape = RoundedCornerShape(4.dp),
                                                            color = MaterialTheme.colorScheme.surfaceVariant,
                                                        ) {
                                                            Text(
                                                                text = "本机",
                                                                style = MaterialTheme.typography.labelSmall,
                                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                            )
                                                        }
                                                    }
                                                }
                                                Text(
                                                    text = if (enabled) {
                                                        "允许主动接收 · 小于阈值自动下载"
                                                    } else {
                                                        "仅同步记录 · 按需点击下载"
                                                    },
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                            Switch(
                                                checked = enabled,
                                                enabled = !savingPolicy,
                                                colors = reteSwitchColors(),
                                                onCheckedChange = { next ->
                                                    val nextOverrides = currentOverrides
                                                        .filterNot { it.deviceId.equals(dev.deviceId, ignoreCase = true) } +
                                                        FfiDeviceAutoReceiveRule(
                                                            deviceId = dev.deviceId,
                                                            enabled = next,
                                                        )
                                                    onUpdatePolicy(
                                                        currentMode,
                                                        currentPolicy?.primaryDeviceId,
                                                        nextOverrides,
                                                    )
                                                },
                                            )
                                        }
                                        if (idx < secondaryDevices.lastIndex) {
                                            HorizontalDivider(
                                                color = MaterialTheme.reteColors.subtleDivider,
                                                thickness = 0.5.dp,
                                                modifier = Modifier.padding(start = 40.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
