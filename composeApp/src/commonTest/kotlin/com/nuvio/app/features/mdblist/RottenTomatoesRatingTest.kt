package com.nuvio.app.features.mdblist

import com.nuvio.app.features.details.MetaExternalRating
import com.nuvio.app.features.mdblist.MdbListMetadataService.PROVIDER_AUDIENCE
import com.nuvio.app.features.mdblist.MdbListMetadataService.PROVIDER_IMDB
import com.nuvio.app.features.mdblist.MdbListMetadataService.PROVIDER_TOMATOES
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class RottenTomatoesRatingTest {

    @Test
    fun missingAndInvalidScoresAreSkippedButZeroIsPreserved() {
        val ratings = parseMdbListRatings(
            """
            {
                "ratings": [
                    {"source": "tomatoes", "value": null},
                    {"source": "tomatoes"},
                    {"source": "tomatoes", "value": -1},
                    {"source": "popcorn", "value": 101},
                    {"source": "popcorn", "value": 0}
                ],
                "keywords": null
            }
            """.trimIndent(),
        )

        assertEquals(listOf(rating(PROVIDER_AUDIENCE, 0.0)), ratings)
        assertTrue(parseMdbListRatings("{}").isEmpty())
        assertTrue(parseMdbListRatings("""{"ratings":null}""").isEmpty())
    }

    @Test
    fun audienceAliasesAndStringKeywordsAreAccepted() {
        for (source in listOf("audience", "tomatoesaudience")) {
            val ratings = parseMdbListRatings(
                """{"ratings":[{"source":"$source","value":91}],"keywords":["certified-hot"]}""",
            )
            assertEquals(listOf(rating(PROVIDER_AUDIENCE, 91.0, true)), ratings)
        }
    }

    private fun rating(source: String, value: Double, certified: Boolean = false) =
        MetaExternalRating(source = source, value = value, isCertified = certified)
}
