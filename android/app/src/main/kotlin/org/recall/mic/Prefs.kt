package org.recall.mic

import android.content.Context
import android.os.Build
import java.time.Instant
import java.util.UUID

/**
 * The app's saved settings, shared by the UI, the service and the boot receiver. Two
 * hosts: [host], the recorder the PCM stream goes to (the Mac, on the home LAN), and
 * [controlHost], Isis, for the capture API and the devices panel.
 */
object Prefs {
    private const val FILE = "recall-mic"
    private const val KEY_HOST = "host"
    private const val KEY_CONTROL_HOST = "control_host"
    private const val KEY_DEVICE_ID = "device_id"
    private const val KEY_DEVICE_TOKEN = "device_token"
    private const val KEY_INGEST_TOKEN = "ingest_token"
    private const val KEY_KNOWN_TAGS = "known_tags"

    // From the version where the id was typed in; kept so the source stays the same.
    private const val KEY_LEGACY_SOURCE_ID = "source_id"
    private const val KEY_ENABLED = "enabled"
    private const val KEY_CAPTURE_WINDOW = "capture_window"
    private const val KEY_RECORD_CALLS = "record_calls"
    private const val KEY_CALL_OPENED = "call_opened"
    private const val MAX_ID_LEN = 40

    // Isis, a name served on the VPN only. Read through [ApiBase], which also takes a
    // bare host.
    const val DEFAULT_CONTROL_HOST = "https://recall.xinutec.org"

    // The previous default, stored by installs that saved the settings; read
    // as unset.
    private const val OLD_DEFAULT_CONTROL_HOST = "10.100.0.2"

    // recalld's ingest, the same server. Not a setting.
    const val INGEST_BASE = "https://recall.xinutec.org"

    private fun prefs(ctx: Context) = ctx.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    private fun sanitize(raw: String): String =
        raw.lowercase().replace(Regex("[^a-z0-9]+"), "-").trim('-')

    fun host(ctx: Context): String = prefs(ctx).getString(KEY_HOST, "") ?: ""

    /** The capture-API host; [DEFAULT_CONTROL_HOST] when unset. */
    fun controlHost(ctx: Context): String =
        effectiveControlHost(prefs(ctx).getString(KEY_CONTROL_HOST, "") ?: "")

    /** A stored control host; unset or the old default means [DEFAULT_CONTROL_HOST]. */
    fun effectiveControlHost(stored: String): String =
        if (stored.isEmpty() || stored == OLD_DEFAULT_CONTROL_HOST) DEFAULT_CONTROL_HOST else stored

    fun saveControlHost(ctx: Context, controlHost: String) {
        prefs(ctx).edit().putString(KEY_CONTROL_HOST, controlHost).apply()
    }

    /**
     * The bearer for uploading a recording (`RECALL_DEVICE_TOKEN` on the server); empty
     * for an ungated server. It authorises `POST /api/sessions` only, so a lost phone
     * costs uploads, not the archive.
     */
    fun deviceToken(ctx: Context): String = prefs(ctx).getString(KEY_DEVICE_TOKEN, "") ?: ""

    fun saveDeviceToken(ctx: Context, token: String) {
        prefs(ctx).edit().putString(KEY_DEVICE_TOKEN, token.trim()).apply()
    }

    /** The bearer for `PUT`ting this phone's own segments to recalld. It also says
     * whose phone this is: recalld shows its owner's recorders and files its meetings
     * under its owner. Empty sends no header. */
    fun ingestToken(ctx: Context): String = prefs(ctx).getString(KEY_INGEST_TOKEN, "") ?: ""

    /** The bearer for a meeting upload: this phone's own token, which files the meeting
     * under its owner, else the shared [deviceToken]. */
    fun uploadToken(ctx: Context): String = ingestToken(ctx).ifBlank { deviceToken(ctx) }

    /** The owner's tags as recall last gave them, for the picker out of its reach. */
    fun knownTags(ctx: Context): List<Tag> =
        Tags.parseList(prefs(ctx).getString(KEY_KNOWN_TAGS, "").orEmpty())

    /** [body]: `GET /api/tags`'s answer, kept as it came. */
    fun saveKnownTags(ctx: Context, body: String) {
        prefs(ctx).edit().putString(KEY_KNOWN_TAGS, body).apply()
    }

    fun saveIngestToken(ctx: Context, token: String) {
        prefs(ctx).edit().putString(KEY_INGEST_TOKEN, token.trim()).apply()
    }

    /** This phone's source id, sent in the handshake; made once and kept. The typed-in
     * id of older versions if there is one, else the model plus a random suffix. */
    fun deviceId(ctx: Context): String {
        val existing = prefs(ctx).getString(KEY_DEVICE_ID, null)
        if (existing != null) return existing
        val legacy = prefs(ctx).getString(KEY_LEGACY_SOURCE_ID, null)?.let(::sanitize)
        val id =
            (
                legacy?.takeIf { it.isNotEmpty() }
                    ?: "${sanitize(Build.MODEL).ifEmpty { "device" }}-" +
                    UUID.randomUUID().toString().take(8)
            ).take(MAX_ID_LEN)
        prefs(ctx).edit().putString(KEY_DEVICE_ID, id).apply()
        return id
    }

    /** Whether streaming should run: set by Start and Stop, read at boot. */
    fun enabled(ctx: Context): Boolean = prefs(ctx).getBoolean(KEY_ENABLED, false)

    fun save(ctx: Context, host: String, enabled: Boolean) {
        prefs(ctx)
            .edit()
            .putString(KEY_HOST, host)
            .putBoolean(KEY_ENABLED, enabled)
            .apply()
    }

    /** The last recording window recall gave this phone, spelled ([FilesOnly]); null
     * before the first answer. */
    fun captureWindow(ctx: Context): String? = prefs(ctx).getString(KEY_CAPTURE_WINDOW, null)

    fun saveCaptureWindow(ctx: Context, window: String?) {
        prefs(ctx).edit().putString(KEY_CAPTURE_WINDOW, window).apply()
    }

    /** Whether a phone call taken at home records the room ([CallWindow]). */
    fun recordCalls(ctx: Context): Boolean = prefs(ctx).getBoolean(KEY_RECORD_CALLS, false)

    fun saveRecordCalls(ctx: Context, on: Boolean) {
        prefs(ctx).edit().putBoolean(KEY_RECORD_CALLS, on).apply()
    }

    /** The end of the window the current call opened; null if it opened none. */
    fun callOpened(ctx: Context): Instant? =
        prefs(
            ctx,
        ).getString(KEY_CALL_OPENED, null)?.let { runCatching { Instant.parse(it) }.getOrNull() }

    /** Written before returning: the process may be ended between the call's start and end. */
    fun saveCallOpened(ctx: Context, until: Instant?) {
        prefs(ctx).edit().putString(KEY_CALL_OPENED, until?.toString()).commit()
    }
}
