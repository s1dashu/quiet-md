package com.s1dashu.quietmd

import android.content.Context
import android.os.Handler
import android.os.HandlerThread
import android.view.textservice.SentenceSuggestionsInfo
import android.view.textservice.SpellCheckerSession
import android.view.textservice.SuggestionsInfo
import android.view.textservice.TextInfo
import android.view.textservice.TextServicesManager
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * 拼写检查 (src/spelling/android.rs): the system's spell checker service, in the language and
 * with the dictionary picked in the system's settings. The session lives on a thread of its
 * own, where its answers arrive; a check (from one of Rust's background threads) waits for its
 * answer, up to 3 s.
 */
object Spelling {
    private val thread = HandlerThread("quiet-spelling").apply { start() }
    private val handler = Handler(thread.looper)
    private var session: SpellCheckerSession? = null
    private var cookie = 0
    @Volatile private var waiting: Pair<Int, CountDownLatch>? = null
    @Volatile private var answer: Array<SentenceSuggestionsInfo?>? = null

    private val listener = object : SpellCheckerSession.SpellCheckerSessionListener {
        override fun onGetSuggestions(results: Array<SuggestionsInfo>?) {}
        override fun onGetSentenceSuggestions(results: Array<SentenceSuggestionsInfo?>?) {
            val (c, latch) = waiting ?: return
            // an answer to an earlier, given-up check carries that check's cookie
            val stale = results.orEmpty().any { s -> s != null && (0 until s.suggestionsCount).any { s.getSuggestionsInfoAt(it).cookie != c } }
            if (stale) return
            answer = results
            latch.countDown()
        }
    }

    private fun <T> onThread(f: () -> T): T? {
        val done = CountDownLatch(1)
        var out: T? = null
        handler.post { out = runCatching(f).getOrNull(); done.countDown() }
        done.await(3, TimeUnit.SECONDS)
        return out
    }

    /** The session, following the system's spell checker language; null when it is turned off. */
    private fun open(ctx: Context): SpellCheckerSession? {
        session?.let { return it }
        val tsm = ctx.getSystemService(Context.TEXT_SERVICES_MANAGER_SERVICE) as? TextServicesManager ?: return null
        session = tsm.newSpellCheckerSession(null, null, listener, true)
        return session
    }

    fun available(ctx: Context): Boolean = onThread { open(ctx) != null } ?: false

    /** Each misspelling of `text` as "start\tlength\tguess\tguess…" (UTF-16 offsets). */
    @Synchronized fun check(ctx: Context, text: String): Array<String> {
        val latch = CountDownLatch(1)
        answer = null
        val c = ++cookie
        waiting = c to latch
        val sent = onThread { open(ctx)?.getSentenceSuggestions(arrayOf(TextInfo(text, c, c)), 5) != null } ?: false
        if (!sent || !latch.await(3, TimeUnit.SECONDS)) { waiting = null; return emptyArray() }
        waiting = null
        val out = ArrayList<String>()
        for (s in answer.orEmpty()) {
            if (s == null) continue
            for (i in 0 until s.suggestionsCount) {
                val info = s.getSuggestionsInfoAt(i)
                val a = info.suggestionsAttributes
                if (a and SuggestionsInfo.RESULT_ATTR_LOOKS_LIKE_TYPO == 0 || a and SuggestionsInfo.RESULT_ATTR_IN_THE_DICTIONARY != 0) continue
                if (s.getOffsetAt(i) < 0 || s.getLengthAt(i) <= 0) continue
                val guesses = (0 until maxOf(info.suggestionsCount, 0)).map { info.getSuggestionAt(it) }
                out.add((listOf(s.getOffsetAt(i).toString(), s.getLengthAt(i).toString()) + guesses).joinToString("\t"))
            }
        }
        return out.toTypedArray()
    }
}
