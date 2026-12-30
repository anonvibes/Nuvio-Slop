package com.nuvio.app.features.streams

object BingeGroupCacheRepository {

    fun save(contentId: String, bingeGroup: String, filename: String? = null, infoHash: String? = null) {
        BingeGroupCacheStorage.save(hashedKey(contentId), bingeGroup)
        val fn = filename?.takeIf { it.isNotBlank() }
        if (fn != null) {
            BingeGroupCacheStorage.save(filenameHashedKey(contentId), fn)
        } else {
            BingeGroupCacheStorage.remove(filenameHashedKey(contentId))
        }
        val ih = infoHash?.takeIf { it.isNotBlank() }
        if (ih != null) {
            BingeGroupCacheStorage.save(infoHashHashedKey(contentId), ih)
        } else {
            BingeGroupCacheStorage.remove(infoHashHashedKey(contentId))
        }
    }

    fun get(contentId: String): String? {
        return BingeGroupCacheStorage.load(hashedKey(contentId))
    }

    fun getFilename(contentId: String): String? {
        return BingeGroupCacheStorage.load(filenameHashedKey(contentId))
    }

    fun getInfoHash(contentId: String): String? {
        return BingeGroupCacheStorage.load(infoHashHashedKey(contentId))
    }

    private fun hashedKey(contentId: String): String = "binge_group_${hash(contentId)}"

    private fun filenameHashedKey(contentId: String): String = "binge_group_fn_${hash(contentId)}"

    private fun infoHashHashedKey(contentId: String): String = "binge_group_ih_${hash(contentId)}"

    private fun hash(contentId: String): ULong = contentId.fold(0L) { acc, c -> acc * 31 + c.code }.toULong()
}
