package com.limes.android

import android.app.Application
import com.limes.android.core.ReteEngineHolder
import com.limes.android.service.ReteForegroundService

class ReteApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        ReteForegroundService.ensureNotificationChannels(this)
        ReteEngineHolder.ensureStarted(this)
    }
}
