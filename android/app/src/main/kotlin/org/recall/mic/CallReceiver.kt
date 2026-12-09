package org.recall.mic

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.telephony.TelephonyManager
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.time.Instant

/**
 * Ordinary phone calls, from the system's call-state broadcast (not app calls, which
 * never reach it): answered or dialled opens the window ([CallWindow]), the last call
 * hung up closes it. Off unless switched on in the settings.
 */
class CallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != TelephonyManager.ACTION_PHONE_STATE_CHANGED) return
        if (!Prefs.recordCalls(context)) return
        val state = intent.getStringExtra(TelephonyManager.EXTRA_STATE)
        val starting = state == TelephonyManager.EXTRA_STATE_OFFHOOK
        if (!starting && state != TelephonyManager.EXTRA_STATE_IDLE) return // ringing
        val ctx = context.applicationContext
        val pending = goAsync()
        scope.launch {
            try {
                // In order: a short call's end must not overtake its start.
                order.withLock { if (starting) started(ctx) else ended(ctx) }
            } finally {
                pending.finish()
            }
        }
    }

    private suspend fun started(ctx: Context) {
        val host = Prefs.controlHost(ctx)
        val token = Prefs.ingestToken(ctx)
        val asked = CaptureApi.state(host, token)?.desiredWindow()
        val until =
            CallWindow.toOpen(asked, CallWindow.atHome(Prefs.host(ctx)), Instant.now()) ?: return
        val opened = CaptureApi.record(host, token, until)?.desiredWindow() == Window.Record(until)
        Log.i(TAG, "call started: ${if (opened) "recording until $until" else "could not open"}")
        if (opened) Prefs.saveCallOpened(ctx, until)
    }

    private suspend fun ended(ctx: Context) {
        val opened = Prefs.callOpened(ctx) ?: return
        Prefs.saveCallOpened(ctx, null)
        val host = Prefs.controlHost(ctx)
        val token = Prefs.ingestToken(ctx)
        val asked = CaptureApi.state(host, token)?.desiredWindow()
        if (!CallWindow.toClose(asked, opened)) return
        val stopped = CaptureApi.stop(host, token) != null
        Log.i(TAG, "call ended: ${if (stopped) "recording stopped" else "could not stop"}")
    }

    private companion object {
        const val TAG = "recall-call"
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val order = Mutex()
    }
}
