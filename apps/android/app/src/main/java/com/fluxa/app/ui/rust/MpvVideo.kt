package com.fluxa.app.ui.rust

import android.content.Context
import android.os.Build
import android.view.SurfaceHolder
import android.view.SurfaceView
import com.fluxa.app.BuildConfig
import org.json.JSONObject

class MpvVideo(
    context: Context,
    options: String,
    audioFilter: String,
    audioSpdif: String,
    audioChannels: String,
    videoOptions: Map<String, String>,
    thumbnails: JSONObject?,
) {
    private val appContext = context.applicationContext
    private val mpv = Mpv.create().also { require(it != 0L) { "libmpv could not be created" } }
    private var surface = 0L
    private var pendingUrl: String? = null
    private var loaded = false
    private var shaders = ""
    private var motion = ""
    private var software = false
    private var held = thumbnails?.optBoolean("hold") == true
    var error: String? = null
        private set

    init {
        val configDir = appContext.filesDir.resolve("mpv").apply { mkdirs() }
        val lowRam = (appContext.getSystemService(Context.ACTIVITY_SERVICE) as? android.app.ActivityManager)?.isLowRamDevice == true
        mapOf(
            "vo" to "mediacodec_embed",
            "hwdec" to "mediacodec",
            "ao" to "audiotrack",
            "android-frame-rate-switch" to if (BuildConfig.IS_TV) "always" else "seamless",
            "config" to "yes",
            "config-dir" to configDir.absolutePath,
            "video-sync" to "audio",
            "cache" to "yes",
            "cache-secs" to if (lowRam) "30" else "60",
            "demuxer-max-bytes" to if (lowRam) "40MiB" else "96MiB",
            "demuxer-lavf-o" to "allowed_extensions=ALL",
            "network-timeout" to "15",
            "keep-open" to "no",
            "sub-auto" to "fuzzy",
            "sub-ass" to "yes",
            "sub-ass-override" to "scale",
            "audio-display" to "no",
            "idle" to "once",
            "thumbnail-width" to "320",
        ).plus(thumbnailOptions(thumbnails)).plus(videoOptions).forEach { (key, value) -> Mpv.setOption(mpv, key, value) }
        options.lines().filter { it.isNotEmpty() }.forEach { line ->
            Mpv.setOption(mpv, line.substringBefore('='), line.substringAfter('='))
        }
        if (audioSpdif.isNotEmpty()) Mpv.setOption(mpv, "audio-spdif", audioSpdif)
        if (audioChannels.isNotEmpty()) Mpv.setOption(mpv, "audio-channels", audioChannels)
        if (audioFilter.isNotEmpty()) Mpv.setOption(mpv, "af", audioFilter)
        check(Mpv.initialize(mpv) >= 0) { "libmpv could not be initialized" }
        if (thumbnailOptions(thumbnails)["thumbnail-url"].orEmpty().isNotEmpty()) Mpv.command(mpv, arrayOf("thumbnail-reload"))
    }

    val position get() = double("time-pos")
    val duration get() = double("duration")
    val paused get() = Mpv.getProperty(mpv, "pause") == "yes"
    val buffering get() = Mpv.getProperty(mpv, "paused-for-cache") == "yes" || (loaded && Mpv.getProperty(mpv, "core-idle") == "yes" && !paused)
    val buffered get() = (double("cache-buffering-state") / 100).toFloat().coerceIn(0f, 1f)
    val hasFrame get() = double("video-params/w") > 0
    val aspect: Double
        get() {
            val width = double("video-out-params/dw")
            val height = double("video-out-params/dh")
            return if (width > 0 && height > 0) width / height else 0.0
        }
    val size: Pair<Int, Int>
        get() = double("video-out-params/dw").toInt() to double("video-out-params/dh").toInt()
    val displayModeHint: DisplayModeHint?
        get() {
            val width = double("display-mode-hint/width").toInt()
            val height = double("display-mode-hint/height").toInt()
            val rate = double("display-mode-hint/refresh-rate").toFloat()
            return if (width > 0 && height > 0 && rate > 0f) DisplayModeHint(width, height, rate) else null
        }

    val dialogue: String
        get() = Mpv.getProperty(mpv, "secondary-sub-text/ass-full") ?: Mpv.getProperty(mpv, "sub-text/ass-full").orEmpty()

    fun statsJson(): String {
        val stats = JSONObject()
        STATS_PROPERTIES.forEach { name -> Mpv.getProperty(mpv, name)?.let { stats.put(name, it) } }
        STATS_NODES.forEach { name ->
            val node = Mpv.getProperty(mpv, name)?.let { runCatching { JSONObject(it) }.getOrNull() }
            if (node != null) stats.put(name, node)
        }
        return stats.toString()
    }

    fun trackListJson(): String {
        val count = Mpv.getProperty(mpv, "track-list/count")?.toIntOrNull() ?: 0
        val tracks = org.json.JSONArray()
        for (index in 0 until count) {
            val prefix = "track-list/$index"
            val type = Mpv.getProperty(mpv, "$prefix/type")
            if (type != "audio" && type != "sub") continue
            tracks.put(
                org.json.JSONObject()
                    .put("id", Mpv.getProperty(mpv, "$prefix/id"))
                    .put("subtitle", type == "sub")
                    .put("language", Mpv.getProperty(mpv, "$prefix/lang"))
                    .put("title", Mpv.getProperty(mpv, "$prefix/title") ?: Mpv.getProperty(mpv, "$prefix/codec")?.uppercase())
                    .put("format", if (type == "sub") Mpv.getProperty(mpv, "$prefix/codec") else null)
                    .put("selected", Mpv.getProperty(mpv, "$prefix/selected") == "yes" && Mpv.getProperty(mpv, "$prefix/main-selection") != "1")
                    .put("external", Mpv.getProperty(mpv, "$prefix/external") == "yes"),
            )
        }
        return tracks.toString()
    }

    fun chapterListJson(): String {
        val count = Mpv.getProperty(mpv, "chapter-list/count")?.toIntOrNull() ?: 0
        val chapters = org.json.JSONArray()
        for (index in 0 until count) {
            val prefix = "chapter-list/$index"
            val start = Mpv.getProperty(mpv, "$prefix/time")?.toDoubleOrNull() ?: continue
            chapters.put(
                org.json.JSONObject()
                    .put("startMs", (start * 1000).toLong())
                    .put("title", Mpv.getProperty(mpv, "$prefix/title")?.takeIf { it.isNotBlank() } ?: "Chapter ${index + 1}"),
            )
        }
        return chapters.toString()
    }

    val thumbnailProgress: Pair<Int, Int>?
        get() {
            val count = Mpv.getProperty(mpv, "thumbnail-info/count")?.toIntOrNull() ?: return null
            val done = Mpv.getProperty(mpv, "thumbnail-info/done")?.toIntOrNull() ?: return null
            return if (count > 0) done to count else null
        }

    fun retargetThumbnails(plan: JSONObject) {
        thumbnailOptions(plan).forEach { (key, value) -> Mpv.setProperty(mpv, key, value) }
        Mpv.command(mpv, arrayOf("thumbnail-reload"))
    }

    fun releaseStart() {
        if (!held) return
        held = false
        if (loaded) setPaused(false)
    }

    fun thumbnail(seconds: Double): ByteArray? = Mpv.thumbnail(mpv, seconds)

    fun selectTracks(audio: String?, subtitle: String?, subtitlesOff: Boolean) {
        if (audio != null) Mpv.setProperty(mpv, "aid", audio)
        if (subtitle != null && Mpv.getProperty(mpv, "secondary-sid") == subtitle) Mpv.setProperty(mpv, "secondary-sid", "no")
        if (subtitle != null) Mpv.setProperty(mpv, "sid", subtitle) else if (subtitlesOff) Mpv.setProperty(mpv, "sid", "no")
    }

    fun mpvCommand(args: Array<String>) {
        Mpv.command(mpv, args)
    }

    private fun double(name: String) = Mpv.getProperty(mpv, name)?.toDoubleOrNull() ?: 0.0

    fun poll(): Boolean {
        val flags = Mpv.drain(mpv)
        if (flags and 1 != 0) {
            val last = Mpv.getProperty(mpv, "last-error")?.let { runCatching { JSONObject(it) }.getOrNull() }
            error = listOf("message", "error").firstNotNullOfOrNull { key -> last?.optString(key)?.trim()?.ifEmpty { null } }
                ?.take(180) ?: "loading failed"
        }
        if (flags and 4 != 0) restoreDroppedVideo()
        return flags and 2 != 0
    }

    private fun restoreDroppedVideo() {
        if (software || surface == 0L || Mpv.getProperty(mpv, "current-tracks/video/id") != null) return
        val count = Mpv.getProperty(mpv, "track-list/count")?.toIntOrNull() ?: return
        val video = (0 until count).map { "track-list/$it" }.firstOrNull {
            Mpv.getProperty(mpv, "$it/type") == "video" && Mpv.getProperty(mpv, "$it/image") != "yes"
        } ?: return
        val id = Mpv.getProperty(mpv, "$video/id") ?: return
        software = true
        applyOutput()
        Mpv.setProperty(mpv, "vid", id)
    }

    fun load(url: String, audioLanguage: String?, subtitleLanguage: String?, headers: List<Pair<String, String>> = emptyList()) {
        Mpv.setProperty(mpv, "http-header-fields", headers.joinToString(",") { (name, value) -> "$name: $value".replace(",", "\\,") })
        Mpv.setProperty(mpv, "alang", audioLanguage.orEmpty())
        Mpv.setProperty(mpv, "slang", subtitleLanguage.orEmpty())
        if (url.startsWith("http://127.0.0.1:")) Mpv.setProperty(mpv, "network-timeout", "90")
        if (surface != 0L) start(url) else pendingUrl = url
    }

    private fun start(url: String) {
        loaded = true
        error = null
        Mpv.command(mpv, arrayOf("loadfile", url, "replace"))
        setPaused(held)
    }

    fun setPaused(paused: Boolean) {
        Mpv.setProperty(mpv, "pause", if (paused) "yes" else "no")
    }

    fun seekTo(seconds: Double) {
        Mpv.command(mpv, arrayOf("seek", seconds.coerceAtLeast(0.0).toString(), "absolute"))
    }

    fun toggleMute() {
        Mpv.command(mpv, arrayOf("cycle", "mute"))
    }

    fun setVolume(volume: Double) {
        Mpv.setProperty(mpv, "volume", volume.toString())
    }

    fun setSpeed(rate: Double) {
        Mpv.setProperty(mpv, "speed", rate.toString())
    }

    private fun applyOutput() {
        if (!software && shaders.isEmpty() && motion.isEmpty()) {
            Mpv.setProperty(mpv, "glsl-shaders", "")
            Mpv.setProperty(mpv, "hwdec", "mediacodec")
            Mpv.setProperty(mpv, "vo", "mediacodec_embed")
        } else {
            Mpv.setProperty(mpv, "hwdec", if (software) "mediacodec-copy" else "mediacodec")
            Mpv.setProperty(mpv, "gpu-context", "android")
            Mpv.setProperty(mpv, "vo", "gpu-next")
            Mpv.setProperty(mpv, "glsl-shaders", "")
            if (shaders.isNotEmpty()) Mpv.command(mpv, arrayOf("apply-profile", shaders))
            Mpv.command(mpv, arrayOf("apply-profile", motion.ifEmpty { "motion-off" }))
        }
    }

    fun setMotion(profile: String) {
        if (profile == motion) return
        motion = profile
        if (surface != 0L) runCatching { applyOutput() }
    }

    fun setShaders(profile: String) {
        if (profile == shaders) return
        shaders = profile
        if (surface != 0L) runCatching { applyOutput() }
    }

    fun attach(holder: SurfaceHolder, width: Int, height: Int) {
        if (surface != 0L) return
        surface = Mpv.attach(mpv, holder.surface)
        resize(width, height)
        applyOutput()
        pendingUrl?.let { pendingUrl = null; start(it) }
    }

    fun resize(width: Int, height: Int) {
        if (width > 0 && height > 0) Mpv.setProperty(mpv, "android-surface-size", "${width}x$height")
    }

    fun detach() {
        if (surface == 0L) return
        Mpv.setProperty(mpv, "vo", "null")
        Mpv.detach(mpv, surface)
        surface = 0L
    }

    fun release() {
        detach()
        Mpv.destroy(mpv)
    }
}

class MpvSurface(context: Context) : SurfaceView(context), SurfaceHolder.Callback {
    var video: MpvVideo? = null
        set(value) {
            if (field === value) return
            field?.detach()
            field = value
            if (holder.surface?.isValid == true) value?.attach(holder, width, height)
        }

    init {
        holder.addCallback(this)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        video?.attach(holder, width, height)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        video?.resize(width, height)
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        video?.detach()
    }
}

data class DisplayModeHint(val width: Int, val height: Int, val refreshRate: Float)

private fun thumbnailOptions(plan: JSONObject?): Map<String, String> {
    if (plan == null) return mapOf("thumbnails" to "no")
    if (!plan.optBoolean("enabled", true)) return mapOf("thumbnails" to "no")
    val headers = plan.optJSONArray("headers")
    val fields = List(headers?.length() ?: 0) { index ->
        val pair = headers!!.optJSONArray(index)
        "${pair?.optString(0)}: ${pair?.optString(1)}".replace(",", "\\,")
    }
    val url = plan.optString("url").takeUnless { plan.isNull("url") }
    return mapOf(
        "thumbnail-url" to url.orEmpty(),
        "thumbnail-http-header-fields" to fields.joinToString(","),
        "thumbnail-interval" to plan.optDouble("interval", 10.0).coerceAtLeast(5.0).toString(),
        "thumbnail-keyframes" to if (plan.optBoolean("keyframesOnly", false)) "yes" else "no",
        "thumbnail-sweep" to if (plan.optBoolean("sheet", true)) "yes" else "no",
        "thumbnail-cache" to plan.optString("cache").takeUnless { plan.isNull("cache") }.orEmpty(),
        "thumbnail-delay" to "0",
        "thumbnails" to "yes",
    )
}

private val STATS_PROPERTIES = listOf(
    "file-format", "video-codec", "hwdec-current", "width", "height", "estimated-vf-fps",
    "container-fps", "display-fps", "video-bitrate", "video-params/primaries", "video-params/gamma",
    "video-out-params/primaries", "video-out-params/gamma", "video-params/sig-peak",
    "audio-codec-name", "audio-params/samplerate", "audio-params/channels", "audio-bitrate",
    "current-tracks/video/decoder", "demuxer-cache-duration", "cache-speed",
    "decoder-frame-drop-count", "frame-drop-count", "mistimed-frame-count",
    "vo-delayed-frame-count", "avsync",
)

private val STATS_NODES = listOf("dolby-vision-summary", "dolby-vision-status", "audio-status")
