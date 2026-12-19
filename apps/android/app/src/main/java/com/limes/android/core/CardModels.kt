package com.limes.android.core

import org.json.JSONObject

sealed interface CollabCard {
    data class AckNotice(
        val title: String,
        val requireAck: Boolean,
        val ackedUserIds: Map<String, Long>,
    ) : CollabCard

    data class PollOption(
        val id: String,
        val label: String,
    )

    data class Poll(
        val mode: String, // "single" | "multi" | "jielong"
        val title: String,
        val description: String,
        val options: List<PollOption>,
        val closed: Boolean,
        val votesByUser: Map<String, List<String>>,
        val entriesByUser: Map<String, String>,
    ) : CollabCard

    data class Raffle(
        val mode: String, // "signup" | "blind_box"
        val title: String,
        val description: String,
        val participantCount: Int,
        val joinedUserIds: Set<String>,
        val drawnUserIds: Set<String>,
        val poolSize: Int,
        val myLotText: String?,
        val finalized: Boolean,
    ) : CollabCard

    data class Sticker(
        val hash: String,
        val mime: String,
    ) : CollabCard
}

object CardParser {
    fun parse(extraJson: String?, selfUserId: String): CollabCard? {
        if (extraJson.isNullOrBlank()) return null
        return runCatching {
            val obj = JSONObject(extraJson)
            when (obj.optString("kind")) {
                "ack_notice" -> {
                    val acksObj = obj.optJSONObject("acks")
                    val acks = buildMap {
                        if (acksObj != null) {
                            val keys = acksObj.keys()
                            while (keys.hasNext()) {
                                val uid = keys.next()
                                val entry = acksObj.optJSONObject(uid)
                                put(uid, entry?.optLong("acked_at", 0L) ?: 0L)
                            }
                        }
                    }
                    CollabCard.AckNotice(
                        title = obj.optCleanString("title").ifBlank { "确认通知" },
                        requireAck = obj.optBoolean("require_ack", true),
                        ackedUserIds = acks,
                    )
                }

                "poll" -> {
                    val optsArr = obj.optJSONArray("options")
                    val options = buildList {
                        if (optsArr != null) {
                            for (i in 0 until optsArr.length()) {
                                val o = optsArr.optJSONObject(i) ?: continue
                                val id = o.optCleanString("id")
                                val label = o.optCleanString("label")
                                if (id.isNotBlank() && label.isNotBlank()) {
                                    add(CollabCard.PollOption(id = id, label = label))
                                }
                            }
                        }
                    }
                    val votesObj = obj.optJSONObject("votes")
                    val votes = buildMap<String, List<String>> {
                        if (votesObj != null) {
                            val keys = votesObj.keys()
                            while (keys.hasNext()) {
                                val uid = keys.next()
                                val voteObj = votesObj.optJSONObject(uid) ?: continue
                                val idsArr = voteObj.optJSONArray("option_ids") ?: continue
                                val ids = buildList {
                                    for (j in 0 until idsArr.length()) {
                                        val s = idsArr.optString(j)
                                        if (s.isNotBlank()) add(s)
                                    }
                                }
                                put(uid, ids)
                            }
                        }
                    }
                    val entriesObj = obj.optJSONObject("entries")
                    val entries = buildMap<String, String> {
                        if (entriesObj != null) {
                            val keys = entriesObj.keys()
                            while (keys.hasNext()) {
                                val uid = keys.next()
                                val eObj = entriesObj.optJSONObject(uid) ?: continue
                                val text = eObj.optCleanString("text")
                                if (text.isNotBlank()) put(uid, text)
                            }
                        }
                    }
                    CollabCard.Poll(
                        mode = obj.optCleanString("mode").ifBlank { "single" },
                        title = obj.optCleanString("title").ifBlank { "投票接龙" },
                        description = obj.optCleanString("description"),
                        options = options,
                        closed = obj.optBoolean("closed", false),
                        votesByUser = votes,
                        entriesByUser = entries,
                    )
                }

                "raffle" -> {
                    val mode = obj.optCleanString("mode").ifBlank { "signup" }
                    val partsObj = obj.optJSONObject("participants")
                    val joined = buildSet<String> {
                        if (partsObj != null) {
                            val keys = partsObj.keys()
                            while (keys.hasNext()) add(keys.next())
                        }
                    }
                    val drawsObj = obj.optJSONObject("draws")
                    val drawn = buildSet<String> {
                        if (drawsObj != null) {
                            val keys = drawsObj.keys()
                            while (keys.hasNext()) add(keys.next())
                        }
                    }
                    val myLot = drawsObj?.optJSONObject(selfUserId)?.optString("lot_text")
                        ?.takeIf { it.isNotBlank() && it != "null" }
                    val poolArr = obj.optJSONArray("pool")
                    val finalizedArr = obj.optJSONArray("finalized_participants")
                    val revealedSeed = obj.optString("revealed_seed")
                        .takeIf { it.isNotBlank() && it != "null" }
                    CollabCard.Raffle(
                        mode = mode,
                        title = obj.optCleanString("title").ifBlank { "抽签" },
                        description = obj.optCleanString("description"),
                        participantCount = if (mode == "blind_box") drawn.size else joined.size,
                        joinedUserIds = joined,
                        drawnUserIds = drawn,
                        poolSize = poolArr?.length() ?: 0,
                        myLotText = myLot,
                        finalized = (finalizedArr?.length() ?: 0) > 0 || revealedSeed != null,
                    )
                }

                "sticker" -> {
                    val hash = obj.optCleanString("hash").takeIf { it.isNotBlank() } ?: return null
                    CollabCard.Sticker(
                        hash = hash,
                        mime = obj.optCleanString("mime").ifBlank { "image/png" },
                    )
                }

                else -> null
            }
        }.getOrNull()
    }

    private fun JSONObject.optCleanString(key: String): String {
        if (!has(key) || isNull(key)) return ""
        val value = optString(key, "")
        return if (value == "null") "" else value.trim()
    }
}
