package com.fluxa.app.ui

import android.app.Activity
import android.content.Intent
import android.net.Uri
import org.json.JSONObject

object ExternalPlayer {
    const val REQUEST = 4201

    data class Position(val positionMs: Long, val durationMs: Long)

    private val packages = mapOf(
        "vlc" to listOf("org.videolan.vlc"),
        "mxplayer" to listOf("com.mxtech.videoplayer.pro", "com.mxtech.videoplayer.ad"),
        "justplayer" to listOf("com.brouken.player"),
        "mpv" to listOf("is.xyz.mpv"),
    )

    fun open(activity: Activity, request: String): Boolean {
        val launch = JSONObject(request)
        val view = Intent(Intent.ACTION_VIEW)
            .setDataAndType(Uri.parse(launch.getString("url")), "video/*")
            .putExtra("title", launch.getString("title"))
            .putExtra("return_result", true)
        val position = launch.getLong("positionMs").toInt()
        if (position > 0) view.putExtra("position", position)
        val headers = launch.getJSONObject("headers")
        if (headers.length() > 0) {
            val pairs = headers.keys().asSequence().flatMap { sequenceOf(it, headers.getString(it)) }
            view.putExtra("headers", pairs.toList().toTypedArray())
        }
        val subtitles = launch.getJSONArray("subtitles")
        if (subtitles.length() > 0) {
            val uris = Array(subtitles.length()) { Uri.parse(subtitles.getString(it)) }
            view.putExtra("subs", uris)
            view.putExtra("subtitles_location", subtitles.getString(0))
        }
        val targets = packages[launch.getString("app")]
        if (targets == null) {
            return start(activity, Intent.createChooser(view, null))
        }
        return targets.any { start(activity, Intent(view).setPackage(it)) }
    }

    @Suppress("DEPRECATION")
    private fun start(activity: Activity, intent: Intent): Boolean =
        runCatching { activity.startActivityForResult(intent, REQUEST) }.isSuccess

    fun result(data: Intent?): Position? {
        val extras = data?.extras ?: return null
        fun millis(vararg keys: String): Long =
            keys.firstNotNullOfOrNull { key -> @Suppress("DEPRECATION") (extras.get(key) as? Number)?.toLong() } ?: 0L
        val duration = millis("extra_duration", "duration")
        if (duration <= 0L) return null
        val completed = extras.getString("end_by") == "playback_completion"
        val position = if (completed) duration else millis("extra_position", "position")
        return Position(position, duration).takeIf { it.positionMs > 0L }
    }
}
