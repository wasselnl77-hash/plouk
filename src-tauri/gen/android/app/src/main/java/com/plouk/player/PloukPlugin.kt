package com.plouk.player

import android.Manifest
import android.app.Activity
import android.content.ContentValues
import android.content.pm.PackageManager
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.WebView
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors

@InvokeArg
class FetchArgs {
  var title: String = ""
  var artist: String = ""
  var durationMs: Long = 0
  var dest: String = ""
  var ytId: String? = null
}

@InvokeArg
class ReadArgs {
  var kind: String = ""
  var id: String = ""
}

@InvokeArg
class SaveArgs {
  var src: String = ""
  var name: String = ""
}

@InvokeArg
class ChannelArgs {
  lateinit var channel: Channel
}

@InvokeArg
class MetadataArgs {
  var title: String = ""
  var artist: String = ""
  var album: String = ""
  var cover: String? = null
  var durationMs: Long = 0
}

@InvokeArg
class UpdateArgs {
  var manifest: String = ""
  var current: String = ""
}

@InvokeArg
class PlaybackArgs {
  var playing: Boolean = false
  var positionMs: Long = 0
}

/** The bridge the Rust side talks to (see src/android.rs). */
@TauriPlugin
class PloukPlugin(private val activity: Activity) : Plugin(activity) {
  private val io = Executors.newFixedThreadPool(3)
  private var askedForNotifications = false

  companion object {
    /** Link shared before the page was ready (cold start). */
    @Volatile var pendingShare: String? = null
    @Volatile private var events: Channel? = null

    private fun emit(kind: String, fill: JSObject.() -> Unit) {
      val channel = events ?: return
      val payload = JSObject()
      payload.put("kind", kind)
      payload.fill()
      channel.send(payload)
    }

    fun mediaKey(action: String, value: Double? = null) = emit("media-key") {
      put("action", action)
      if (value != null) put("value", value)
    }

    /** A link shared while Plouk is already running. */
    fun shared(text: String) = emit("shared") { put("text", text) }

    /** How far a big playlist has been read. */
    fun readProgress(count: Int, total: Int) = emit("read-progress") {
      put("count", count)
      if (total > 0) put("total", total)
    }
  }

  override fun load(webView: WebView) {
    io.execute { runCatching { NewPipeEngine.init() } }
  }

  @Command
  fun setEventChannel(invoke: Invoke) {
    events = invoke.parseArgs(ChannelArgs::class.java).channel
    invoke.resolve()
  }

  @Command
  fun takeShared(invoke: Invoke) {
    val result = JSObject()
    result.put("text", pendingShare)
    pendingShare = null
    invoke.resolve(result)
  }

  @Command
  fun fetch(invoke: Invoke) {
    val args = invoke.parseArgs(FetchArgs::class.java)
    io.execute {
      try {
        val path = NewPipeEngine.fetch(args.title, args.artist, args.durationMs, args.dest, args.ytId)
        val result = JSObject()
        result.put("path", path)
        invoke.resolve(result)
      } catch (e: Exception) {
        invoke.reject(e.message ?: "Couldn't find “${args.title}”")
      }
    }
  }

  /** Reads a YouTube video or playlist link (kind "video" or "playlist") through NewPipe. */
  @Command
  fun readLink(invoke: Invoke) {
    val args = invoke.parseArgs(ReadArgs::class.java)
    io.execute {
      try {
        invoke.resolve(JSObject(NewPipeEngine.readLink(args.kind, args.id) { count, total -> readProgress(count, total) }.toString()))
      } catch (e: Exception) {
        invoke.reject(NewPipeEngine.plainError(e, args.kind))
      }
    }
  }

  /** Copies a song into Downloads/Plouk. The system picks a free name if this one is taken. */
  @Command
  fun saveSong(invoke: Invoke) {
    val args = invoke.parseArgs(SaveArgs::class.java)
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
      invoke.reject("saving songs needs Android 10 or newer")
      return
    }
    io.execute {
      val resolver = activity.contentResolver
      val details = ContentValues().apply {
        put(MediaStore.MediaColumns.DISPLAY_NAME, args.name)
        put(MediaStore.MediaColumns.MIME_TYPE, if (args.name.endsWith(".m4a")) "audio/mp4" else "application/octet-stream")
        put(MediaStore.MediaColumns.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/Plouk")
        put(MediaStore.MediaColumns.IS_PENDING, 1) // hidden until it is complete
      }
      var uri: android.net.Uri? = null
      try {
        uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, details) ?: throw IOException("Downloads isn't available")
        val out = resolver.openOutputStream(uri) ?: throw IOException("Downloads isn't available")
        out.use { File(args.src).inputStream().use { song -> song.copyTo(it) } }
        resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
        val result = JSObject()
        result.put("path", args.name)
        invoke.resolve(result)
      } catch (e: Exception) {
        uri?.let { runCatching { resolver.delete(it, null, null) } }
        invoke.reject(e.message ?: "Couldn't save the song")
      }
    }
  }

  @Command
  fun setMetadata(invoke: Invoke) {
    val args = invoke.parseArgs(MetadataArgs::class.java)
    PlaybackService.title = args.title
    PlaybackService.artist = args.artist
    PlaybackService.album = args.album
    PlaybackService.durationMs = args.durationMs
    PlaybackService.setCover(args.cover)
    PlaybackService.update(activity)
    invoke.resolve()
  }

  @Command
  fun setPlayback(invoke: Invoke) {
    val args = invoke.parseArgs(PlaybackArgs::class.java)
    PlaybackService.playing = args.playing
    PlaybackService.positionMs = args.positionMs
    if (args.playing) askForNotifications()
    PlaybackService.update(activity)
    invoke.resolve()
  }

  @Command
  fun checkUpdate(invoke: Invoke) {
    val args = invoke.parseArgs(UpdateArgs::class.java)
    io.execute {
      try {
        val result = JSObject()
        result.put("version", Updater.check(activity, args.manifest, args.current))
        invoke.resolve(result)
      } catch (e: Exception) {
        invoke.reject(e.message ?: "Couldn't check for updates")
      }
    }
  }

  @Command
  fun installUpdate(invoke: Invoke) {
    activity.runOnUiThread { Updater.install(activity) }
    invoke.resolve()
  }

  /** Android 13+ needs permission before the playback notification can show. */
  private fun askForNotifications() {
    if (askedForNotifications || Build.VERSION.SDK_INT < 33) return
    askedForNotifications = true
    if (activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
      activity.runOnUiThread { activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7) }
    }
  }
}
