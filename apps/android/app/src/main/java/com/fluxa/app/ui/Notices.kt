package com.fluxa.app.ui

import android.Manifest
import android.app.Activity
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import com.fluxa.app.R
import org.json.JSONArray
import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneId

object Notices {
    const val SERIES = "notice_series"

    private const val PREFS = "notices"
    private const val RELEASES = "releases"
    private const val CHANNEL_NAME = "channel"
    private const val ASKED = "asked"
    private const val DOWNLOADS = "downloads"
    private const val EPISODES = "episodes"
    private const val MORNING = 10
    private const val DAY_MS = 86_400_000L

    fun handle(context: Context, json: String): Boolean {
        val notice = JSONObject(json)
        when (notice.optString("type")) {
            "show" -> show(context, DOWNLOADS, notice.optString("channel"), notice.optString("tag"), notice, null)
            "releases" -> schedule(context, notice)
            "allowed" -> return notice.optBoolean("allowed")
        }
        return false
    }

    fun askPermission(activity: Activity) {
        if (Build.VERSION.SDK_INT < 33) return
        val permission = Manifest.permission.POST_NOTIFICATIONS
        if (activity.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return
        val prefs = prefs(activity)
        if (prefs.getBoolean(ASKED, false) && !activity.shouldShowRequestPermissionRationale(permission)) {
            activity.startActivity(
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
            )
            return
        }
        prefs.edit().putBoolean(ASKED, true).apply()
        activity.requestPermissions(arrayOf(permission), 0)
    }

    @Synchronized
    fun releaseDue(context: Context) {
        val now = System.currentTimeMillis()
        val (due, later) = saved(context).partition { it.getLong("atMs") <= now }
        val channel = prefs(context).getString(CHANNEL_NAME, null) ?: return
        due.filter { now - it.getLong("atMs") < DAY_MS }.forEach {
            val id = it.getString("id")
            show(context, EPISODES, channel, "$id|${it.optString("date")}", it, id)
        }
        save(context, later)
    }

    @Synchronized
    private fun schedule(context: Context, notice: JSONObject) {
        val items = notice.getJSONArray("items").objects()
        if (items.isEmpty()) {
            save(context, emptyList())
            return
        }
        releaseDue(context)
        prefs(context).edit().putString(CHANNEL_NAME, notice.getString("channel")).apply()
        val now = System.currentTimeMillis()
        save(context, items.onEach { it.put("atMs", releaseTime(it)) }.filter { it.getLong("atMs") > now })
    }

    private fun releaseTime(item: JSONObject): Long =
        if (!item.isNull("atMs")) item.getLong("atMs")
        else LocalDate.parse(item.getString("date")).atTime(MORNING, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()

    private fun save(context: Context, items: List<JSONObject>) {
        prefs(context).edit().putString(RELEASES, JSONArray(items).toString()).apply()
        val alarms = context.getSystemService(AlarmManager::class.java)
        val alarm = PendingIntent.getBroadcast(
            context, 0, Intent(context, NoticeReceiver::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val next = items.minOfOrNull { it.getLong("atMs") }
        if (next == null) alarms.cancel(alarm) else alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, next, alarm)
    }

    private fun show(context: Context, channel: String, channelName: String, tag: String, notice: JSONObject, series: String?) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(channel, channelName, NotificationManager.IMPORTANCE_DEFAULT))
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.putExtra(SERIES, series)
        val tap = open?.let {
            PendingIntent.getActivity(context, tag.hashCode(), it, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        }
        val notification = Notification.Builder(context, channel)
            .setSmallIcon(R.drawable.fluxa_logo_mono)
            .setContentTitle(notice.getString("title"))
            .setContentText(notice.getString("body"))
            .setContentIntent(tap)
            .setAutoCancel(true)
            .build()
        manager.notify(tag, 0, notification)
    }

    private fun saved(context: Context) = JSONArray(prefs(context).getString(RELEASES, null) ?: "[]").objects()

    private fun JSONArray.objects() = List(length()) { getJSONObject(it) }

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}
