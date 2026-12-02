package org.recall.mic

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TagsTest {
    @Test
    fun aTagIsCleanedAsTheServerKeepsIt() {
        assertEquals("budget review", Tags.clean("  budget   review "))
        assertNull(Tags.clean("   "))
        assertNull(Tags.clean("x".repeat(Tags.MAX_CHARS + 1)))
        assertEquals("x".repeat(Tags.MAX_CHARS), Tags.clean("x".repeat(Tags.MAX_CHARS)))
    }

    @Test
    fun addingKeepsOneSpellingWhateverItsCase() {
        val tags = Tags.add(Tags.add(listOf("Work"), "work"), " planning ")
        assertEquals(listOf("Work", "planning"), tags)
        assertEquals(tags, Tags.add(tags, "  "))
    }

    @Test
    fun knownTagsMergeOnceInAlphabeticalOrder() {
        assertEquals(
            listOf("1:1", "Budget", "work"),
            Tags.merge(listOf("work", "Budget"), listOf("WORK", "1:1")),
        )
    }

    @Test
    fun readsTheServersListAndNothingFromAnythingElse() {
        assertEquals(
            listOf("planning", "work"),
            Tags.parseList("""{"items":["planning","work"]}"""),
        )
        assertEquals(emptyList<String>(), Tags.parseList("not json"))
    }
}
