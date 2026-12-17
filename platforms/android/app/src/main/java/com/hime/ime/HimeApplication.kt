package com.hime.ime

import android.app.Application
import com.hime.ime.engine.HimeEngineManager

class HimeApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        HimeEngineManager.initialize(this)
    }
}
