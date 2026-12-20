package app.media

import com.noma4i.medialayer.CacheStrategy
import com.noma4i.medialayer.Evict
import com.noma4i.medialayer.ImageWindow
import com.noma4i.medialayer.PoolSettings
import com.noma4i.medialayer.specDefaults
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaItem
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.toItem
import org.junit.Assert.assertEquals
import org.junit.Test

class GeneratedSourcesTest {
  private class Row(val source: MediaSource, val item: MediaItem, val size: Pair<Int, Int>?)

  @Test
  fun inv_strategy_15_generated_sources_turn_into_media_items_with_the_dsl_values() {
    val auth = mapOf("Authorization" to "token")
    val rows = listOf(
      Row(RichVideo(url = "https://o.test/v", cover = "https://o.test/c", headers = auth),
        MediaItem(Kind.VIDEO, "https://o.test/v", auth, "https://o.test/c", null, strategy = CacheStrategy.WHOLE), null),
      Row(RichImage(url = "https://o.test/i", blurHash = "LEHV6n", headers = auth),
        MediaItem(Kind.IMAGE, "https://o.test/i", auth, null, "LEHV6n", strategy = CacheStrategy.ON_DEMAND), Pair(320, 240)),
      Row(RichAudio(url = "https://o.test/a", headers = auth),
        MediaItem(Kind.AUDIO, "https://o.test/a", auth, null, null, strategy = CacheStrategy.WHOLE), null),
      Row(PlainVideo(url = "https://o.test/pv"), MediaItem(Kind.VIDEO, "https://o.test/pv", emptyMap(), null, null, strategy = CacheStrategy.WINDOW), null),
      Row(PlainImage(url = "https://o.test/pi"), MediaItem(Kind.IMAGE, "https://o.test/pi", emptyMap(), null, null, strategy = CacheStrategy.WINDOW), null),
      Row(MaxImage(url = "https://o.test/mi"), MediaItem(Kind.IMAGE, "https://o.test/mi", emptyMap(), null, null, strategy = CacheStrategy.WINDOW), Pair(Int.MAX_VALUE, Int.MAX_VALUE)),
      Row(PlainAudio(url = "https://o.test/pa"), MediaItem(Kind.AUDIO, "https://o.test/pa", emptyMap(), null, null, strategy = CacheStrategy.WINDOW), null)
    )
    for (row in rows) {
      assertEquals(row.item, row.source.toItem())
      assertEquals(row.size, row.source.size)
    }
  }

  @Test
  fun inv_gen_03_the_embedded_spec_json_is_the_dsl_data() {
    assertEquals(ExpectedSpecJson.VALUE, MediaSpecJson.VALUE)
  }

  @Test
  fun inv_gen_03_the_generated_spec_reaches_the_core_with_every_dsl_option() {
    val parsed = specDefaults(MediaSpecJson.VALUE)
    val limits = parsed.defaults

    assertEquals(3UL * 1024UL * 1024UL * 1024UL, limits.budget)
    assertEquals(96UL * 1024UL * 1024UL, limits.minBudget)
    assertEquals(0.75, limits.shrinkTo, 0.0)
    assertEquals(Evict.ExpireAfter(2u * 86400u), limits.evict)
    assertEquals(192UL * 1024UL * 1024UL, limits.memoryBudget)
    assertEquals(180u, limits.timeoutSeconds)
    assertEquals(5u, limits.maxConcurrent)
    assertEquals(256UL * 1024UL * 1024UL, limits.diskReserve)
    assertEquals(3u, limits.playlistMaxAgeDays)
    assertEquals(7200u, limits.dedupeWindowSeconds)
    assertEquals(250u, limits.dedupeMaxEntries)
    assertEquals(80u, limits.prefetchBudgetMib)
    assertEquals(4u, limits.slots)
    assertEquals(2u, limits.prefetchFrom)
    assertEquals(5u, limits.prefetchTo)
    assertEquals(listOf(2u, 1u), limits.leadingChunks)
    assertEquals(4u, limits.playbackChunksAhead)
    assertEquals(PoolSettings(reach = 2u, holdOffMs = 7_000UL, trimDelayMs = 60_000UL, lowRamSlots = 1u, lowRamReach = 0u), parsed.pool)
    assertEquals(listOf("Authorization", "Cookie"), parsed.namespaceHeaders)
    assertEquals(listOf("Authorization", "Cookie"), parsed.forwardHeaders)
    assertEquals(Evict.Lfu, parsed.evictVideo)
    assertEquals(Evict.LargestFirst, parsed.evictImage)
    assertEquals(Evict.Fifo, parsed.evictAudio)
    assertEquals(listOf(ImageWindow("rich_image", 3u, 2u, 6u)), parsed.imageWindows)
  }
}
