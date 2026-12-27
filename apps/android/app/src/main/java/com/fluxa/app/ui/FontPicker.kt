package com.fluxa.app.ui

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import com.fluxa.app.BuildConfig
import java.io.File

object FontPicker {
    const val REQUEST = 4202

    private const val STUBS = "com.google.android.tv.frameworkpackagestubs"
    private const val MAX_BYTES = 100L * 1024 * 1024

    private val intent
        get() = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*")

    fun available(context: Context): Boolean {
        if (!BuildConfig.IS_TV) return true
        val target = intent.resolveActivity(context.packageManager) ?: return false
        return target.packageName != STUBS
    }

    fun open(activity: Activity) {
        @Suppress("DEPRECATION")
        activity.startActivityForResult(intent, REQUEST)
    }

    fun copy(context: Context, uri: Uri): String {
        val target = File.createTempFile("font", null, context.cacheDir)
        val source = checkNotNull(context.contentResolver.openInputStream(uri))
        source.use { input ->
            target.outputStream().use { output ->
                val buffer = ByteArray(64 * 1024)
                while (target.length() <= MAX_BYTES) {
                    val count = input.read(buffer)
                    if (count < 0) break
                    output.write(buffer, 0, count)
                }
            }
        }
        return target.absolutePath
    }
}
