package org.recall.mic

import org.junit.Assert.assertEquals
import org.junit.Test

class TagsTest {
    private val body =
        """{"items":[
            {"id":3,"name":"1:1","color":"5319e7","description":"","sessions":1},
            {"id":1,"name":"work","color":"fef2c0","description":"day job","sessions":4}
        ]}"""

    @Test
    fun readsTheOwnersTagsWithTheirColours() {
        assertEquals(
            listOf(Tag(3, "1:1", "5319e7"), Tag(1, "work", "fef2c0")),
            Tags.parseList(body),
        )
    }

    @Test
    fun readsNothingFromAnythingElse() {
        assertEquals(emptyList<Tag>(), Tags.parseList("not json"))
        assertEquals(emptyList<Tag>(), Tags.parseList("""{"items":[{"name":"no id"}]}"""))
    }

    @Test
    fun writesDarkOnALightTagAndWhiteOnADarkOne() {
        assertEquals(Tags.DARK_TEXT, Tags.textOn("fef2c0"))
        assertEquals(Tags.LIGHT_TEXT, Tags.textOn("b60205"))
    }

    @Test
    fun aRecordingShowsItsTagsInTheOwnersOrderAndPassesOverDeletedOnes() {
        val known = Tags.parseList(body)
        assertEquals(
            listOf(Tag(3, "1:1", "5319e7"), Tag(1, "work", "fef2c0")),
            Tags.of(listOf(1, 99, 3), known),
        )
    }
}
