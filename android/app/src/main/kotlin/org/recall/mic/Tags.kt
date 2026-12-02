package org.recall.mic

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * Words a meeting is marked with, to filter by in recall. Kept as recall keeps them
 * (`recalld::sessions::Tag`): trimmed, inner spaces one each, one per spelling whatever
 * its case. The picker offers the owner's tags from recall, cached for when it is out of
 * reach.
 */
object Tags {
    const val MAX_CHARS = 40

    /** The tag as recall keeps it, or null for one it would refuse. */
    fun clean(raw: String): String? =
        raw
            .trim()
            .split(Regex("""\s+"""))
            .joinToString(" ")
            .takeIf { it.isNotEmpty() && it.codePointCount(0, it.length) <= MAX_CHARS }

    /** [tags] with [raw] after them, unless it is empty or already there in any case. */
    fun add(tags: List<String>, raw: String): List<String> {
        val tag = clean(raw) ?: return tags
        return if (tags.any { it.equals(tag, ignoreCase = true) }) tags else tags + tag
    }

    /** Every tag in any of [lists], once, alphabetical. */
    fun merge(vararg lists: List<String>): List<String> =
        lists
            .flatMap { it }
            .fold(emptyList<String>(), ::add)
            .sortedWith(String.CASE_INSENSITIVE_ORDER)

    /** `GET /api/tags`'s items; nothing from an answer that is not one. */
    fun parseList(body: String): List<String> =
        runCatching {
            val items = JSONObject(body).getJSONArray("items")
            List(items.length()) { items.getString(it) }
        }.getOrDefault(emptyList())

    /**
     * The owner's tags from recall. Only this phone's own token says whose they are;
     * without one there is nothing to ask for.
     */
    suspend fun fetch(host: String, token: String): Result<List<String>> =
        withContext(Dispatchers.IO) {
            runCatching {
                require(token.isNotBlank()) { "no token of this phone's own" }
                val conn =
                    (URL("${ApiBase.of(host)}/api/tags").openConnection() as HttpURLConnection)
                        .apply {
                            connectTimeout = 8000
                            readTimeout = 8000
                            setRequestProperty("Authorization", "Bearer $token")
                        }
                try {
                    val code = conn.responseCode
                    if (code !in 200..299) error("HTTP $code")
                    parseList(conn.inputStream.bufferedReader().use { it.readText() })
                } finally {
                    conn.disconnect()
                }
            }
        }
}
