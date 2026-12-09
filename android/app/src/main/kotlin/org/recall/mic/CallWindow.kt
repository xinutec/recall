package org.recall.mic

import java.net.InetSocketAddress
import java.net.Socket
import java.time.Duration
import java.time.Instant
import java.time.temporal.ChronoUnit

/**
 * A phone call taken at home records the room: its start opens the household's
 * window, its end closes it. Only a window the call opened is closed, so one a person
 * opened, moved or paused is theirs.
 */
object CallWindow {
    /** Ends the window if the call's end is never heard. */
    val LONGEST: Duration = Duration.ofHours(3)

    private const val HOME_TIMEOUT_MS = 2000

    /** The end of the window to open for a call starting at [now], or null to leave
     * [asked] (the window as asked; null when recall could not be read) alone. */
    fun toOpen(asked: Window?, home: Boolean, now: Instant): Instant? {
        if (!home || asked?.at(now) != Window.Off) return null
        return now.plus(LONGEST).truncatedTo(ChronoUnit.SECONDS)
    }

    /** Whether the call's end closes [asked]: only the window it opened, until [opened]. */
    fun toClose(asked: Window?, opened: Instant?): Boolean =
        opened != null && asked == Window.Record(opened)

    /** Home is where the Mac's beat relay answers on [lanHost], a home LAN address.
     * Not the stream's port, which is closed while recording is off. */
    fun atHome(lanHost: String): Boolean =
        lanHost.isNotBlank() &&
            runCatching {
                Socket().use {
                    it.connect(InetSocketAddress(lanHost, ApiBase.RELAY_PORT), HOME_TIMEOUT_MS)
                }
            }.isSuccess
}
