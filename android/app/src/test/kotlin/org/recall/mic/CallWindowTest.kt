package org.recall.mic

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.Instant

/** A phone call at home opens the household's window, and its end closes only that. */
class CallWindowTest {
    private val now = Instant.parse("2026-12-09T14:00:00.750Z")
    private val later = Instant.parse("2026-12-09T18:00:00Z")

    @Test
    fun `a call at home with recording off opens a window with a cap`() {
        assertEquals(
            Instant.parse("2026-12-09T17:00:00Z"),
            CallWindow.toOpen(Window.Off, home = true, now = now),
        )
    }

    @Test
    fun `away from home, or with recall unreadable, a call opens nothing`() {
        assertNull(CallWindow.toOpen(Window.Off, home = false, now = now))
        assertNull(CallWindow.toOpen(null, home = true, now = now))
    }

    @Test
    fun `a window already open or paused is a person's and is left alone`() {
        assertNull(CallWindow.toOpen(Window.Record(later), home = true, now = now))
        assertNull(CallWindow.toOpen(Window.Hold(later), home = true, now = now))
    }

    @Test
    fun `a window past its end counts as off`() {
        val ended = Window.Record(now.minusSeconds(60))
        assertEquals(
            Instant.parse("2026-12-09T17:00:00Z"),
            CallWindow.toOpen(ended, home = true, now = now),
        )
    }

    @Test
    fun `the call's end closes the window it opened`() {
        val opened = CallWindow.toOpen(Window.Off, home = true, now = now)!!
        assertTrue(CallWindow.toClose(Window.Record(opened), opened))
    }

    @Test
    fun `the call's end leaves a window a person changed or opened`() {
        val opened = Instant.parse("2026-12-09T17:00:00Z")
        // Moved its end, paused it, or stopped it during the call.
        assertFalse(CallWindow.toClose(Window.Record(later), opened))
        assertFalse(CallWindow.toClose(Window.Hold(opened), opened))
        assertFalse(CallWindow.toClose(Window.Off, opened))
        // The call opened nothing, or recall could not be read.
        assertFalse(CallWindow.toClose(Window.Record(opened), null))
        assertFalse(CallWindow.toClose(null, opened))
    }
}
