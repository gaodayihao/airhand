package app.airhand.android.controller

import app.airhand.android.core.Codec
import org.junit.Assert.assertEquals
import org.junit.Test

class InitialCodecTest {
    @Test
    fun savedCodecUsedWhenDecodable() {
        val decodable = listOf(Codec.H265, Codec.H264)
        assertEquals(Codec.H264, initialCodec("h264", decodable))
        assertEquals(Codec.H264, initialCodec("H264", decodable))
    }

    @Test
    fun unsupportedSavedCodecFallsBackByPriority() {
        val decodable = listOf(Codec.H264, Codec.H265)
        assertEquals(Codec.H265, initialCodec("av1", decodable))
    }

    @Test
    fun emptySavedCodecPicksHighestPriorityNotIterationOrder() {
        val decodable = listOf(Codec.H264, Codec.H265, Codec.AV1)
        assertEquals(Codec.AV1, initialCodec("", decodable))
    }

    @Test
    fun emptyDecodableFallsBackToH264() {
        assertEquals(Codec.H264, initialCodec("av1", emptyList()))
        assertEquals(Codec.H264, initialCodec("", emptyList()))
    }
}
