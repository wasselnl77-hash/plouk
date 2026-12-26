package com.plouk.player

import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit
import okhttp3.OkHttpClient
import org.json.JSONArray
import org.json.JSONObject
import okhttp3.RequestBody.Companion.toRequestBody
import org.schabi.newpipe.extractor.MediaFormat
import org.schabi.newpipe.extractor.NewPipe
import org.schabi.newpipe.extractor.ServiceList
import org.schabi.newpipe.extractor.downloader.Downloader
import org.schabi.newpipe.extractor.downloader.Request
import org.schabi.newpipe.extractor.downloader.Response
import org.schabi.newpipe.extractor.exceptions.ContentNotAvailableException
import org.schabi.newpipe.extractor.exceptions.ReCaptchaException
import org.schabi.newpipe.extractor.localization.ContentCountry
import org.schabi.newpipe.extractor.localization.Localization
import org.schabi.newpipe.extractor.playlist.PlaylistInfo
import org.schabi.newpipe.extractor.services.youtube.linkHandler.YoutubeSearchQueryHandlerFactory
import org.schabi.newpipe.extractor.stream.DeliveryMethod
import org.schabi.newpipe.extractor.stream.StreamInfo
import org.schabi.newpipe.extractor.stream.StreamInfoItem

/**
 * Finds a song on YouTube Music with the NewPipe extractor (the library behind
 * the NewPipe app) and downloads its AAC audio stream. Only the audio is
 * fetched, never YouTube's player, so there are no ads.
 */
object NewPipeEngine {
  const val USER_AGENT = "Mozilla/5.0 (Windows NT 10.0; rv:128.0) Gecko/20100101 Firefox/128.0"
  private const val CHUNK = 4L * 1024 * 1024

  val client: OkHttpClient = OkHttpClient.Builder()
    .connectTimeout(20, TimeUnit.SECONDS)
    .readTimeout(30, TimeUnit.SECONDS)
    .build()

  @Volatile private var ready = false

  @Synchronized
  fun init() {
    if (ready) return
    NewPipe.init(OkDownloader(client), Localization("en", "US"), ContentCountry("US"))
    ready = true
  }

  /**
   * Downloads a song's audio into [dest] and returns its path. A [ytId] (a track that came from a
   * YouTube link) plays that exact video; otherwise the best search match for title and artist.
   */
  fun fetch(title: String, artist: String, durationMs: Long, dest: String, ytId: String? = null): String {
    init()
    val youtube = ServiceList.YouTube
    val url = if (!ytId.isNullOrEmpty()) {
      "https://www.youtube.com/watch?v=$ytId"
    } else {
      val wantSecs = durationMs / 1000.0
      var items = search("$artist $title", listOf(YoutubeSearchQueryHandlerFactory.MUSIC_SONGS))
      if (items.isEmpty()) items = search("$artist - $title", emptyList())
      (items.take(8).maxByOrNull { score(it, title, artist, wantSecs) }
        ?: throw IOException("Couldn't find “$title” on YouTube")).url
    }

    val info = StreamInfo.getInfo(youtube, url)
    val audio = info.audioStreams
      .filter { it.format == MediaFormat.M4A && it.deliveryMethod == DeliveryMethod.PROGRESSIVE_HTTP && it.isUrl }
      .maxByOrNull { it.averageBitrate }
      ?: throw IOException("No playable audio for “$title”")

    download(audio.content, File(dest))
    return dest
  }

  /**
   * Reads a YouTube video ("video"), a song search ("search", with the words as [id]) or a
   * playlist ("playlist"), any length: NewPipe hands out a page
   * at a time and every page is followed. Each entry is {id, title, channel, secs}; [progress]
   * gets (songs so far, total or 0).
   */
  fun readLink(kind: String, id: String, progress: (Int, Int) -> Unit): JSONObject {
    init()
    val youtube = ServiceList.YouTube
    val out = JSONObject()
    val entries = JSONArray()
    out.put("entries", entries)
    if (kind == "search") {
      for (item in search(id, listOf(YoutubeSearchQueryHandlerFactory.MUSIC_SONGS))) {
        val videoId = item.url.substringAfter("v=", "").substringBefore('&')
        if (videoId.isNotEmpty()) entries.put(entry(videoId, item.name, item.uploaderName, item.duration))
      }
      return out
    }
    if (kind == "video") {
      val info = StreamInfo.getInfo(youtube, "https://www.youtube.com/watch?v=$id")
      entries.put(entry(id, info.name, info.uploaderName, info.duration))
      return out
    }
    val url = "https://www.youtube.com/playlist?list=$id"
    val info = PlaylistInfo.getInfo(youtube, url)
    out.put("name", info.name)
    out.put("by", info.uploaderName)
    val total = info.streamCount.toInt().coerceAtLeast(0)
    fun add(items: List<StreamInfoItem>) {
      for (item in items) {
        val videoId = item.url.substringAfter("v=", "").substringBefore('&')
        // Deleted and private videos show up without a usable title.
        if (videoId.isNotEmpty() && item.name.isNotBlank() && !item.name.startsWith("[")) {
          entries.put(entry(videoId, item.name, item.uploaderName, item.duration))
        }
      }
      progress(entries.length(), total)
    }
    add(info.relatedItems.filterIsInstance<StreamInfoItem>())
    var page = info.nextPage
    while (page != null) {
      val more = PlaylistInfo.getMoreItems(youtube, url, page)
      add(more.items.filterIsInstance<StreamInfoItem>())
      page = more.nextPage
    }
    return out
  }

  private fun entry(id: String, title: String?, channel: String?, secs: Long) = JSONObject()
    .put("id", id)
    .put("title", title ?: "")
    .put("channel", channel ?: "")
    .put("secs", secs.coerceAtLeast(0).toDouble())

  /** Plain words for the errors people actually hit while reading a link. */
  fun plainError(e: Exception, kind: String): String = when {
    e is ContentNotAvailableException -> "That $kind is private or unavailable"
    e is IOException || e.cause is IOException -> "Couldn't reach YouTube. Check your internet connection"
    else -> e.message ?: "Couldn't read that $kind"
  }

  private fun search(query: String, filters: List<String>): List<StreamInfoItem> {
    val youtube = ServiceList.YouTube
    val handler = youtube.searchQHFactory.fromQuery(query, filters, "")
    val extractor = youtube.getSearchExtractor(handler)
    extractor.fetchPage()
    return extractor.initialPage.items.filterIsInstance<StreamInfoItem>()
  }

  /** Same idea as the desktop matcher: close length, right title, right artist, no live/remix versions. */
  private fun score(item: StreamInfoItem, title: String, artist: String, wantSecs: Double): Double {
    val name = item.name.lowercase()
    val uploader = (item.uploaderName ?: "").lowercase()
    val wantTitle = title.lowercase()
    val coreTitle = wantTitle.substringBefore(" - ").substringBefore(" (")
    var s = 0.0
    s -= if (item.duration > 0 && wantSecs > 0) minOf(kotlin.math.abs(item.duration - wantSecs) * 1.5, 90.0) else 20.0
    if (name.contains(coreTitle)) s += 25
    if (uploader.contains(artist.lowercase()) || name.contains(artist.lowercase())) s += 15
    if (uploader.endsWith(" - topic")) s += 20
    for (bad in listOf("live", "cover", "remix", "sped up", "slowed", "nightcore", "8d", "karaoke", "instrumental", "hour", "loop")) {
      if (name.contains(bad) && !wantTitle.contains(bad)) s -= 40
    }
    return s
  }

  /** Ranged chunks keep YouTube's servers from throttling one long request. */
  private fun download(url: String, out: File) {
    out.parentFile?.mkdirs()
    val part = File(out.path + ".part")
    part.outputStream().use { os ->
      var start = 0L
      var total = -1L
      while (total < 0 || start < total) {
        val req = okhttp3.Request.Builder()
          .url(url)
          .header("User-Agent", USER_AGENT)
          .header("Range", "bytes=$start-${start + CHUNK - 1}")
          .build()
        client.newCall(req).execute().use { resp ->
          if (!resp.isSuccessful) throw IOException("Download failed (HTTP ${resp.code})")
          val body = resp.body ?: throw IOException("Empty download")
          val got = body.byteStream().copyTo(os)
          start += got
          total = if (resp.code == 206) {
            resp.header("Content-Range")?.substringAfter('/')?.toLongOrNull() ?: start
          } else {
            start // the server ignored the range and sent everything
          }
          if (got == 0L) total = start
        }
      }
    }
    if (!part.renameTo(out)) throw IOException("Couldn't save the song")
  }

  private class OkDownloader(private val client: OkHttpClient) : Downloader() {
    override fun execute(request: Request): Response {
      val body = request.dataToSend()?.toRequestBody(null)
      val builder = okhttp3.Request.Builder()
        .url(request.url())
        .method(request.httpMethod(), body)
        .header("User-Agent", USER_AGENT)
      for ((name, values) in request.headers()) {
        builder.removeHeader(name)
        for (value in values) builder.addHeader(name, value)
      }
      client.newCall(builder.build()).execute().use { resp ->
        if (resp.code == 429) throw ReCaptchaException("YouTube is asking for a captcha", request.url())
        return Response(resp.code, resp.message, resp.headers.toMultimap(), resp.body?.string(), resp.request.url.toString())
      }
    }
  }
}
