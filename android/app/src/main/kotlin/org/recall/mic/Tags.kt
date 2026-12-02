package org.recall.mic

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/** One of the owner's tags, as recall's Tags page made it. */
data class Tag(
    val id: Long,
    val name: String,
    /** Six hex digits, no `#`. */
    val color: String,
)

/**
 * The owner's tags, made on recall's Tags page and only picked here. A recording keeps
 * the ids of its tags; recall adds them to the session when it arrives.
 */
object Tags {
    /** Black and white text, as `textOn` picks: the web app's. */
    const val DARK_TEXT = 0xFF1F2328
    const val LIGHT_TEXT = 0xFFFFFFFF

    /** `GET /api/tags`'s items; nothing from an answer that is not one. */
    fun parseList(body: String): List<Tag> =
        runCatching {
            val items = JSONObject(body).getJSONArray("items")
            List(items.length()) {
                val item = items.getJSONObject(it)
                Tag(item.getLong("id"), item.getString("name"), item.getString("color"))
            }
        }.getOrDefault(emptyList())

    /** The text colour that reads on [hex], by perceived brightness, as GitHub does. */
    fun textOn(hex: String): Long {
        val (r, g, b) = listOf(0, 2, 4).map { hex.substring(it, it + 2).toInt(16) }
        return if ((r * 299 + g * 587 + b * 114) / 1000 > 150) DARK_TEXT else LIGHT_TEXT
    }

    /** The tags among [known] that [ids] name, in [known]'s order; a deleted one is gone. */
    fun of(ids: List<Long>, known: List<Tag>): List<Tag> = known.filter { it.id in ids }

    /**
     * The owner's tags from recall, as its answer's body, for [Prefs] to keep. Only this
     * phone's own token says whose they are; without one there is nothing to ask for.
     */
    suspend fun fetch(host: String, token: String): Result<String> =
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
                    conn.inputStream.bufferedReader().use { it.readText() }
                } finally {
                    conn.disconnect()
                }
            }
        }
}
