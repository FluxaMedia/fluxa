package com.fluxa.app.ui.rust

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.drawable.Icon
import android.media.session.MediaSession
import android.os.Build
import android.os.IBinder
import com.fluxa.app.R
import org.json.JSONObject

class PlaybackService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val card = card
        if (card == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(ID, card, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        } else {
            startForeground(ID, card)
        }
        running = true
        intent?.action?.let { onCommand?.invoke(it) }
        if (!active) stopSelf()
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) = stopSelf()

    override fun onDestroy() {
        running = false
        super.onDestroy()
    }

    companion object {
        private const val ID = 7
        private const val CHANNEL = "playback"

        private var card: Notification? = null
        private var active = false
        private var running = false
        private var onCommand: ((String) -> Unit)? = null

        fun show(context: Context, token: MediaSession.Token, plan: JSONObject, art: Bitmap?, send: (String) -> Unit) {
            val manager = context.getSystemService(NotificationManager::class.java)
            val labels = plan.optJSONObject("labels") ?: JSONObject()
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, labels.optString("channel", "Fluxa"), NotificationManager.IMPORTANCE_LOW)
            )
            val playing = plan.optString("state") != "paused"
            val built = Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.fluxa_logo_mono)
                .setLargeIcon(art)
                .setContentTitle(plan.optString("title"))
                .setContentText(if (plan.isNull("subtitle")) null else plan.optString("subtitle"))
                .setContentIntent(open(context))
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setOngoing(playing)
                .addAction(action(context, android.R.drawable.ic_media_rew, labels.optString("back"), "rewind"))
                .addAction(
                    if (playing) action(context, android.R.drawable.ic_media_pause, labels.optString("pause"), "pause")
                    else action(context, android.R.drawable.ic_media_play, labels.optString("play"), "play")
                )
                .addAction(action(context, android.R.drawable.ic_media_ff, labels.optString("forward"), "fastForward"))
                .setStyle(Notification.MediaStyle().setMediaSession(token).setShowActionsInCompactView(0, 1, 2))
                .build()
            card = built
            active = true
            onCommand = send
            if (running) manager.notify(ID, built)
            else if (playing) runCatching { context.startForegroundService(Intent(context, PlaybackService::class.java)) }
        }

        fun hide(context: Context) {
            active = false
            onCommand = null
            if (running) context.stopService(Intent(context, PlaybackService::class.java))
        }

        private fun open(context: Context): PendingIntent? =
            context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
                PendingIntent.getActivity(context, ID, it, PendingIntent.FLAG_IMMUTABLE)
            }

        private fun action(context: Context, icon: Int, label: String, command: String): Notification.Action {
            val intent = Intent(context, PlaybackService::class.java).setAction(command)
            val tap = PendingIntent.getService(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
            return Notification.Action.Builder(Icon.createWithResource(context, icon), label, tap).build()
        }
    }
}
