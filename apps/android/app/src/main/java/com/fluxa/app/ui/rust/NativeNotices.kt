package com.fluxa.app.ui.rust

object NativeNotices {
    @Volatile
    var listener: ((String) -> Unit)? = null

    @JvmStatic
    fun deliver(json: String) {
        listener?.invoke(json)
    }
}
