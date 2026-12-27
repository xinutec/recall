package org.recall.mic

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.time.Instant

class SegmentWriterTest {
    @get:Rule
    val tmp = TemporaryFolder()

    @Test
    fun `pcm rotates into capture-stamped closed segments`() {
        val instants =
            ArrayDeque(
                listOf(
                    Instant.parse("2026-09-05T12:00:00Z"),
                    Instant.parse("2026-09-05T12:01:00Z"),
                ),
            )
        // A spool that holds the whole feed makes the test deterministic:
        // everything offered before close() must land, drop-free, whatever
        // the writer thread's scheduling did.
        val writer =
            SegmentWriter(
                tmp.root,
                "pixel5",
                now = { instants.removeFirst() },
                spoolBytes = SegmentNames.SEGMENT_BYTES + 100_000,
                // A minute of FLAC takes a busy machine more than a phone's patience.
                closeTimeoutMs = 60_000,
            )
        writer.start()
        // One full segment plus one second of the next.
        val full = ByteArray(SegmentNames.SEGMENT_BYTES) { (it % 251).toByte() }
        val tail = ByteArray(96_000) { 7 }
        writer.offer(full, full.size)
        writer.offer(tail, tail.size)
        writer.close()
        assertEquals(0L, writer.droppedBytes())
        val closed = SegmentStore.undelivered(tmp.root)
        assertEquals(
            listOf("pixel5-20260905T120000.phone.flac", "pixel5-20260905T120100.phone.flac"),
            closed.map { it.name },
        )
        // Exactly one minute of the fed audio, then the one-second tail that
        // close() finished.
        assertArrayEquals(full, FlacDecode.bytesOf(FlacDecode.samples(closed[0].readBytes())))
        assertArrayEquals(tail, FlacDecode.bytesOf(FlacDecode.samples(closed[1].readBytes())))
    }

    @Test
    fun `closing with nothing recorded ships no empty claim`() {
        val writer =
            SegmentWriter(tmp.root, "pixel5", now = { Instant.parse("2026-09-05T12:00:00Z") })
        writer.start()
        writer.close()
        assertTrue(SegmentStore.undelivered(tmp.root).isEmpty())
    }

    @Test
    fun `each closed segment is announced`() {
        var announced = 0
        val writer =
            SegmentWriter(
                tmp.root,
                "pixel5",
                now = { Instant.parse("2026-09-05T12:00:00Z") },
                onSegmentClosed = { announced += 1 },
            )
        writer.start()
        val second = ByteArray(96_000) { 1 }
        writer.offer(second, second.size)
        writer.close()
        assertEquals(1, announced)
    }

    @Test
    fun `a writer that cannot write says so, and one that can does not`() {
        // A file where the segments' directory should be: nothing can be created in it.
        val base = tmp.newFolder("full")
        File(base, "segments").writeText("in the way")
        val second = ByteArray(96_000) { 1 }
        val broken = SegmentWriter(base, "phone")
        val fine = SegmentWriter(tmp.newFolder("empty"), "phone")
        for (writer in listOf(broken, fine)) {
            writer.start()
            writer.offer(second, second.size)
            writer.close()
        }
        assertNotNull(broken.failure)
        assertNull(fine.failure)
    }

    @Test
    fun `a segment that cannot be put in place is said, not announced`() {
        // A directory holds the segment's name, so the rename is refused.
        File(SegmentStore.root(tmp.root), "pixel5-20260905T120000.phone.flac").mkdirs()
        val failures = mutableListOf<String>()
        var announced = 0
        val writer =
            SegmentWriter(
                tmp.root,
                "pixel5",
                now = { Instant.parse("2026-09-05T12:00:00Z") },
                onFailure = { failures += it },
                onSegmentClosed = { announced += 1 },
            )
        writer.start()
        val second = ByteArray(96_000) { 1 }
        writer.offer(second, second.size)
        writer.close()
        assertEquals(0, announced)
        assertEquals(1, failures.size)
    }
}
