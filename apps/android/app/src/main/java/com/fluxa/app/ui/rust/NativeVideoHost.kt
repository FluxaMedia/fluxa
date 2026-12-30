package com.fluxa.app.ui.rust

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.ViewGroup
import android.widget.FrameLayout
import com.fluxa.app.BuildConfig
import org.json.JSONObject
import kotlin.math.abs

class NativeVideoHost(context: Context) : FrameLayout(context) {
    val renderer = FluxaNativeRendererView(context)
    private val videoSurface = VideoSurface(context)
    private val handler = Handler(Looper.getMainLooper())
    private var fit = "fit"
    private var videoSize = 0.0 to 0.0
    private var displayMode: DisplayModeHint? = null
    private var media = ""
    private var playing = false
    private var backgroundPlayback = false
    private val mediaSession = PlaybackMediaSession(context, ::mediaCommand)
    var onPlayingChanged: ((Boolean) -> Unit)? = null
    private val audioManager = context.getSystemService(AudioManager::class.java)
    private val audioDevices = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = reportAudioOutput()

        override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = reportAudioOutput()
    }

    private val follow = object : Runnable {
        override fun run() {
            apply(JSONObject(NativeRenderer.videoReportNative()))
            handler.postDelayed(this, 250L)
        }
    }

    init {
        NativeRenderer.videoSetupNative(context.filesDir.resolve("mpv").absolutePath, BuildConfig.IS_TV)
        val match = LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        addView(videoSurface, match)
        addView(renderer, LayoutParams(match))
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        audioManager?.registerAudioDeviceCallback(audioDevices, handler)
        handler.post(follow)
    }

    private fun reportAudioOutput() {
        audioManager?.let { NativeRenderer.audioOutputNative(it.outputCapability()) }
    }

    private fun apply(report: JSONObject) {
        backgroundPlayback = report.optBoolean("backgroundPlayback")
        val now = report.optBoolean("playing")
        if (now != playing) {
            playing = now
            onPlayingChanged?.invoke(now)
            if (!now) {
                mediaSession.release()
                media = ""
            }
        }
        val size = report.optDouble("width") to report.optDouble("height")
        val mode = report.optString("fit").ifEmpty { "fit" }
        if (size != videoSize || mode != fit) {
            videoSize = size
            fit = mode
            layoutVideo()
        }
        if (BuildConfig.IS_TV) applyDisplayMode(displayHint(report))
        val plan = report.optJSONObject("media") ?: return
        val text = plan.toString()
        if (text != media) {
            media = text
            mediaSession.update(plan)
        }
    }

    private fun displayHint(report: JSONObject): DisplayModeHint? {
        val width = report.optInt("displayWidth")
        val height = report.optInt("displayHeight")
        val rate = report.optDouble("displayRate").toFloat()
        return if (width > 0 && height > 0 && rate > 0f) DisplayModeHint(width, height, rate) else null
    }

    private val pinch = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        private var factor = 1f
        private var stepped = false

        override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
            factor = 1f
            stepped = false
            return playing
        }

        override fun onScale(detector: ScaleGestureDetector): Boolean {
            factor *= detector.scaleFactor
            if (!stepped && (factor > PINCH_STEP || factor < 1f / PINCH_STEP)) {
                stepped = true
                renderer.pushAction(JSONObject(mapOf("type" to "mediaCommand", "command" to "fitStep", "value" to if (factor > 1f) 1.0 else -1.0)).toString())
            }
            return true
        }
    }).apply { isQuickScaleEnabled = false }

    private var pinching = false

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (!playing) return super.dispatchTouchEvent(event)
        pinch.onTouchEvent(event)
        if (pinch.isInProgress && !pinching) {
            pinching = true
            val cancel = MotionEvent.obtain(event).apply { action = MotionEvent.ACTION_CANCEL }
            super.dispatchTouchEvent(cancel)
            cancel.recycle()
        }
        if (pinching) {
            if (event.actionMasked == MotionEvent.ACTION_UP || event.actionMasked == MotionEvent.ACTION_CANCEL) pinching = false
            return true
        }
        return super.dispatchTouchEvent(event)
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        super.onSizeChanged(width, height, oldWidth, oldHeight)
        layoutVideo()
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        if (changed) layoutVideo()
    }

    fun pause() {
        NativeRenderer.videoMediaCommandNative("pause", 0.0)
    }

    private fun mediaCommand(command: String, value: Double) {
        if (renderer.rendering) {
            renderer.pushAction(JSONObject(mapOf("type" to "mediaCommand", "command" to command, "value" to value)).toString())
        } else {
            NativeRenderer.videoMediaCommandNative(command, value)
        }
    }

    fun pauseUnlessBackground() {
        if (!backgroundPlayback) pause()
    }

    fun onPictureInPictureChanged(on: Boolean) {
        renderer.setPictureInPicture(on)
        layoutVideo()
        post { layoutVideo() }
    }

    private fun layoutVideo() {
        if (width <= 0 || height <= 0) return
        val (videoWidth, videoHeight) = videoSize
        val aspect = if (videoWidth > 0 && videoHeight > 0 && fit != "stretch") videoWidth / videoHeight else null
        val (w, h) = when {
            aspect == null -> width to height
            fit == "original" -> videoWidth.toInt() to videoHeight.toInt()
            fit == "fill" -> {
                val w = maxOf(width.toDouble(), height * aspect)
                w.toInt() to (w / aspect).toInt()
            }
            else -> {
                val w = minOf(width.toDouble(), height * aspect)
                w.toInt() to (w / aspect).toInt()
            }
        }
        val params = videoSurface.layoutParams as LayoutParams
        if (params.width == w && params.height == h) return
        videoSurface.layoutParams = LayoutParams(w, h, Gravity.CENTER)
    }

    private fun applyDisplayMode(hint: DisplayModeHint?) {
        if (hint == displayMode) return
        displayMode = hint
        val window = activity()?.window ?: return
        val modes = display?.supportedModes.orEmpty()
        val current = display?.mode
        val mode = hint?.let {
            modes.filter { m -> m.physicalWidth >= it.width && m.physicalHeight >= it.height }
                .filter { m -> rateMatches(m.refreshRate, it.refreshRate) }
                .minWithOrNull(compareBy({ m -> m.physicalWidth != current?.physicalWidth }, { m -> m.physicalWidth }, { m -> m.refreshRate }))
        }
        window.attributes = window.attributes.apply { preferredDisplayModeId = mode?.modeId ?: 0 }
    }

    private fun rateMatches(display: Float, content: Float): Boolean {
        val ratio = display / content
        return ratio >= 0.99f && abs(ratio - Math.round(ratio)) < 0.01f
    }

    private fun activity(): Activity? {
        var ctx = context
        while (ctx is ContextWrapper) {
            if (ctx is Activity) return ctx
            ctx = ctx.baseContext
        }
        return null
    }

    override fun onDetachedFromWindow() {
        audioManager?.unregisterAudioDeviceCallback(audioDevices)
        handler.removeCallbacks(follow)
        NativeRenderer.videoStopNative()
        mediaSession.release()
        applyDisplayMode(null)
        super.onDetachedFromWindow()
    }
}

private const val PINCH_STEP = 1.15f

private data class DisplayModeHint(val width: Int, val height: Int, val refreshRate: Float)

private class VideoSurface(context: Context) : SurfaceView(context), SurfaceHolder.Callback {
    init {
        holder.addCallback(this)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        NativeRenderer.videoSurfaceNative(holder.surface, width, height)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        NativeRenderer.videoSurfaceSizeNative(width, height)
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        NativeRenderer.videoSurfaceGoneNative()
    }
}
