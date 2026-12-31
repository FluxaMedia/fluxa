package com.fluxa.app.ui.rust

import android.content.Context
import android.os.Build
import android.os.PerformanceHintManager
import android.os.Process
import androidx.annotation.RequiresApi

/**
 * Tells the system how long a frame may take and how long it took. A frame only needs a few
 * milliseconds, so without this the CPU stays at a low clock and frames miss 120 Hz.
 */
@RequiresApi(Build.VERSION_CODES.S)
internal class FrameHints(context: Context) {
    private val manager = context.getSystemService(PerformanceHintManager::class.java)
    private var session: PerformanceHintManager.Session? = null
    private var threads = 0 to 0
    private var target = 0L

    @Synchronized
    fun report(tookNanos: Long, frameRate: Float, presenter: Int) {
        val wanted = (1_000_000_000L / frameRate).toLong()
        if (presenter == 0 || tookNanos <= 0L) return
        val current = Process.myTid() to presenter
        if (current != threads) {
            close()
            threads = current
            target = wanted
            session = runCatching {
                manager?.createHintSession(intArrayOf(current.first, current.second), wanted)
            }.getOrNull()
        }
        val session = session ?: return
        if (target != wanted) {
            target = wanted
            session.updateTargetWorkDuration(wanted)
        }
        session.reportActualWorkDuration(tookNanos)
    }

    @Synchronized
    fun close() {
        session?.close()
        session = null
        threads = 0 to 0
    }
}
