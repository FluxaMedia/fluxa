package com.fluxa.app.ui

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

class NoticeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = Notices.releaseDue(context.applicationContext)
}
