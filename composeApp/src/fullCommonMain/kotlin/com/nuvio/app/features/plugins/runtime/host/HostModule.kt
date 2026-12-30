package com.nuvio.app.features.plugins.runtime.host

import com.dokar.quickjs.QuickJs

internal interface HostModule {
    fun register(runtime: QuickJs)
}
