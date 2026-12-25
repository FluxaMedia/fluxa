package com.fluxa.app.ui.rust

import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.os.Build
import org.json.JSONArray
import org.json.JSONObject

private val bitstreams = buildMap {
    put(AudioFormat.ENCODING_DOLBY_TRUEHD, "truehd")
    put(AudioFormat.ENCODING_DTS_HD, "dts-hd")
    put(AudioFormat.ENCODING_E_AC3, "eac3")
    put(AudioFormat.ENCODING_AC3, "ac3")
    put(AudioFormat.ENCODING_DTS, "dts")
}

fun AudioManager.outputCapability(): String {
    val sinks = getDevices(AudioManager.GET_DEVICES_OUTPUTS).filter {
        it.type == AudioDeviceInfo.TYPE_HDMI || it.type == AudioDeviceInfo.TYPE_HDMI_ARC ||
            (Build.VERSION.SDK_INT >= 31 && it.type == AudioDeviceInfo.TYPE_HDMI_EARC)
    }
    if (sinks.isEmpty()) return "{}"
    val encodings = sinks.flatMap { it.encodings.toList() }.toSet()
    val capability = JSONObject()
        .put("passthrough", JSONArray(encodings.mapNotNull(bitstreams::get)))
        .put("ac3Encode", true)
    sinks.flatMap { it.channelCounts.toList() }.maxOrNull()?.let { capability.put("maxChannels", it) }
    return capability.toString()
}
