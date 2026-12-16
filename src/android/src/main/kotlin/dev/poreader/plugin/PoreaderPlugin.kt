package dev.poreader.plugin

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.MediaPlayer
import android.media.PlaybackParams
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Build
import android.os.CountDownTimer
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.lang.ref.WeakReference
import java.util.ArrayDeque
import java.util.UUID
import java.util.concurrent.CountDownLatch
import kotlin.math.max
import kotlin.math.min

private const val TAG = "Poreader"
private const val PREFS = "poreader"
private const val SPEED_KEY = "speed"
private const val CHECKPOINT_KEY = "poreader.checkpoint.v1"
private const val NOTIFICATION_PERMISSION_CODE = 7301

private data class QueueItem(
    val bookId: String,
    val bookTitle: String,
    val title: String,
    val path: String,
    val coverPath: String?,
    val chapterIndex: Int,
    val chapterCount: Int,
)

class PoreaderPlugin(activity: Activity) {
    init {
        PoreaderNative.attach(activity)
    }

    fun dataDirectory(): String = PoreaderNative.dataDirectory()

    fun pollState(): String = PoreaderNative.pollState()

    fun command(json: String): String = PoreaderNative.command(json)
}

/**
 * Everything lives in one process-wide object so playback, the foreground service, the
 * notification actions and the WebView all talk to the same state. All mutation happens on the
 * Android main thread; JNI calls from Rust arrive on worker threads and are marshalled over.
 */
object PoreaderNative {
    private val mainHandler = Handler(Looper.getMainLooper())
    private var appContext: Context? = null
    private var activityRef: WeakReference<Activity>? = null
    private var dataDir = File("/")
    private var initialized = false
    private lateinit var prefs: SharedPreferences

    private val queue = mutableListOf<QueueItem>()
    private var index = 0
    private var player: MediaPlayer? = null
    private var durationSec = 0.0
    private var playing = false
    private var loading = false
    private var finished = false
    private var speed = 1.0f
    private var interrupted = false
    private var lastUserIntentPlaying = false
    private var resumeAfterFocusGain = false
    private var sleepMode = "off"
    private var sleepDeadlineMs = 0L
    private var sleepTimer: CountDownTimer? = null
    private var events = ArrayDeque<JSONObject>()
    private var audioManager: AudioManager? = null
    private var mediaSession: MediaSession? = null
    private var focusRequest: AudioFocusRequest? = null
    private var noisyReceiver: BroadcastReceiver? = null
    private var artworkKey: String? = null
    private var artwork: Bitmap? = null
    private var pendingKind: String? = null
    private var pendingCoverDestination: String? = null
    private var notificationPermissionAsked = false

    private val audioAttributes: AudioAttributes by lazy {
        AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
            .build()
    }

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        mainHandler.post { handleAudioFocusChange(change) }
    }

    private val ticker = object : Runnable {
        override fun run() {
            if (playing) {
                persistCheckpoint()
                mainHandler.postDelayed(this, 2000)
            }
        }
    }

    internal fun attach(activity: Activity) {
        appContext = activity.applicationContext
        activityRef = WeakReference(activity)
        mainHandler.post { ensureInit() }
    }

    internal fun <T> onMain(block: () -> T): T {
        if (Looper.myLooper() == Looper.getMainLooper()) return block()
        val latch = CountDownLatch(1)
        var value: T? = null
        var failure: Throwable? = null
        mainHandler.post {
            try {
                value = block()
            } catch (t: Throwable) {
                failure = t
            } finally {
                latch.countDown()
            }
        }
        latch.await()
        failure?.let { throw it }
        @Suppress("UNCHECKED_CAST")
        return value as T
    }

    internal fun dataDirectory(): String = onMain {
        ensureInit()
        dataDir.absolutePath
    }

    internal fun pollState(): String = onMain {
        ensureInit()
        snapshotJson()
    }

    internal fun command(raw: String): String = onMain {
        ensureInit()
        handleCommand(raw)
    }

    private fun ensureInit() {
        if (initialized) return
        val ctx = appContext ?: return
        initialized = true
        dataDir = File(ctx.filesDir, "Poreader")
        dataDir.mkdirs()
        prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        speed = prefs.getFloat(SPEED_KEY, 1.0f).coerceIn(0.5f, 3.0f)
        audioManager = ctx.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        createNotificationChannel(ctx)
        setupMediaSession(ctx)
        registerNoisyReceiver(ctx)
        restoreCheckpointIfUseful()
    }

    // ---------------------------------------------------------------------
    // Media session / notification / audio focus
    // ---------------------------------------------------------------------

    private fun setupMediaSession(ctx: Context) {
        val session = MediaSession(ctx, "Poreader")
        session.setFlags(
            MediaSession.FLAG_HANDLES_MEDIA_BUTTONS or
                MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS
        )
        session.setCallback(object : MediaSession.Callback() {
            override fun onPlay() {
                lastUserIntentPlaying = true
                playInternal()
                publish()
            }

            override fun onPause() {
                pauseInternal()
                publish()
            }

            override fun onStop() {
                pauseInternal()
                publish()
            }

            override fun onSkipToNext() {
                nextInternal()
                publish()
            }

            override fun onSkipToPrevious() {
                previousInternal()
                publish()
            }

            override fun onFastForward() {
                skipInternal(15.0)
                publish()
            }

            override fun onRewind() {
                skipInternal(-15.0)
                publish()
            }

            override fun onSeekTo(pos: Long) {
                seekInternal(pos / 1000.0)
                publish()
            }
        }, mainHandler)
        session.isActive = true
        mediaSession = session
    }

    private fun createNotificationChannel(ctx: Context) {
        val manager = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        val channel = NotificationChannel(
            PoreaderPlaybackService.CHANNEL_ID,
            "播放控制",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "有声书播放控制与睡眠定时"
            setShowBadge(false)
            lockscreenVisibility = Notification.VISIBILITY_PUBLIC
        }
        manager.createNotificationChannel(channel)
    }

    private fun registerNoisyReceiver(ctx: Context) {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                if (intent?.action != AudioManager.ACTION_AUDIO_BECOMING_NOISY) return
                if (player?.isPlaying == true) {
                    val name = currentOutput().second
                    pauseInternal()
                    emit("routeLost", name = name, message = "$name 已断开，已暂停播放")
                    publish()
                }
            }
        }
        try {
            val filter = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
            if (Build.VERSION.SDK_INT >= 33) {
                ctx.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
            } else {
                @Suppress("DEPRECATION")
                ctx.registerReceiver(receiver, filter)
            }
            noisyReceiver = receiver
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to register noisy receiver", t)
        }
    }

    private fun requestAudioFocus(): Boolean {
        val manager = audioManager ?: return true
        return try {
            val request = focusRequest ?: AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(audioAttributes)
                .setAcceptsDelayedFocusGain(false)
                .setOnAudioFocusChangeListener(focusListener, mainHandler)
                .build()
                .also { focusRequest = it }
            manager.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        } catch (t: Throwable) {
            Log.w(TAG, "Audio focus request failed", t)
            false
        }
    }

    private fun handleAudioFocusChange(change: Int) {
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                if (player?.isPlaying == true) {
                    val wasPlaying = lastUserIntentPlaying || playing
                    pauseInternal()
                    resumeAfterFocusGain = wasPlaying
                    interrupted = true
                    emit("interruptionBegan", message = "音频被中断，已暂停播放")
                    publish()
                }
            }
            AudioManager.AUDIOFOCUS_GAIN -> {
                if (interrupted && resumeAfterFocusGain) {
                    interrupted = false
                    resumeAfterFocusGain = false
                    playInternal()
                    publish()
                }
            }
        }
    }

    private fun updateMediaSession() {
        val session = mediaSession ?: return
        val item = queue.getOrNull(index) ?: return
        val actions = PlaybackState.ACTION_PLAY or
            PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_PLAY_PAUSE or
            PlaybackState.ACTION_SEEK_TO or
            PlaybackState.ACTION_SKIP_TO_NEXT or
            PlaybackState.ACTION_SKIP_TO_PREVIOUS or
            PlaybackState.ACTION_FAST_FORWARD or
            PlaybackState.ACTION_REWIND
        val state = if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        val positionMs = if (finished) {
            (durationSec * 1000).toLong()
        } else {
            (currentPosition() * 1000).toLong()
        }
        val metadata = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, item.title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, item.bookTitle)
            .putString(MediaMetadata.METADATA_KEY_ALBUM, item.bookTitle)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, (durationSec * 1000).toLong())
            .apply { artworkFor(item)?.let { putBitmap(MediaMetadata.METADATA_KEY_ART, it) } }
            .build()
        session.setMetadata(metadata)
        session.setPlaybackState(
            PlaybackState.Builder()
                .setActions(actions)
                .setState(state, positionMs, if (playing) speed else 0f)
                .build()
        )
    }

    private fun artworkFor(item: QueueItem): Bitmap? {
        val path = item.coverPath ?: return null
        if (artworkKey == path) return artwork
        val file = File(path)
        if (!file.isFile) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, bounds)
        var sample = 1
        while (bounds.outWidth / sample > 1280 || bounds.outHeight / sample > 1280) sample *= 2
        val options = BitmapFactory.Options().apply { inSampleSize = sample }
        val decoded = try {
            BitmapFactory.decodeFile(path, options)
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to decode cover", t)
            null
        } ?: return null
        val longest = max(decoded.width, decoded.height)
        val result = if (longest > 640) {
            val scale = 640f / longest
            Bitmap.createScaledBitmap(
                decoded,
                max(1, (decoded.width * scale).toInt()),
                max(1, (decoded.height * scale).toInt()),
                true
            ).also { if (it !== decoded) decoded.recycle() }
        } else {
            decoded
        }
        artworkKey = path
        artwork = result
        return result
    }

    internal fun buildNotification(ctx: Context): Notification? {
        ensureInit()
        val item = queue.getOrNull(index) ?: return null
        val manager = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        if (manager?.getNotificationChannel(PoreaderPlaybackService.CHANNEL_ID) == null) {
            createNotificationChannel(ctx)
        }
        val launch = ctx.packageManager.getLaunchIntentForPackage(ctx.packageName)
            ?: Intent(Intent.ACTION_MAIN).setPackage(ctx.packageName)
        val contentIntent = PendingIntent.getActivity(
            ctx,
            1,
            launch,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        fun action(icon: Int, title: String, action: String, requestCode: Int): Notification.Action {
            val intent = Intent(ctx, PoreaderPlaybackService::class.java).setAction(action)
            val pending = PendingIntent.getService(
                ctx,
                requestCode,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            return Notification.Action.Builder(icon, title, pending).build()
        }

        val builder = Notification.Builder(ctx, PoreaderPlaybackService.CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_poreader)
            .setContentTitle(item.title)
            .setContentText(item.bookTitle)
            .setContentIntent(contentIntent)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .setShowWhen(false)
            .setLargeIcon(artworkFor(item))
            .addAction(action(android.R.drawable.ic_media_previous, "上一集", PoreaderPlaybackService.ACTION_PREV, 11))
            .addAction(
                action(
                    if (playing) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play,
                    if (playing) "暂停" else "播放",
                    PoreaderPlaybackService.ACTION_TOGGLE,
                    12
                )
            )
            .addAction(action(android.R.drawable.ic_media_next, "下一集", PoreaderPlaybackService.ACTION_NEXT, 13))
            .addAction(
                action(
                    android.R.drawable.ic_menu_close_clear_cancel,
                    "关闭",
                    PoreaderPlaybackService.ACTION_STOP,
                    14
                )
            )

        builder.setSubText(
            when (sleepMode) {
                "chapterEnd" -> "睡眠定时：本集播完后停止"
                "minutes" -> "睡眠定时：还剩 ${sleepRemaining().toInt() / 60 + 1} 分钟"
                else -> "Poreader 听书"
            }
        )
        mediaSession?.sessionToken?.let { token ->
            builder.setStyle(
                Notification.MediaStyle()
                    .setMediaSession(token)
                    .setShowActionsInCompactView(0, 1, 2)
            )
        }
        return builder.build()
    }

    internal fun onServiceAction(action: String?) {
        ensureInit()
        when (action) {
            PoreaderPlaybackService.ACTION_PLAY -> {
                lastUserIntentPlaying = true
                playInternal()
            }
            PoreaderPlaybackService.ACTION_PAUSE -> pauseInternal()
            PoreaderPlaybackService.ACTION_TOGGLE -> {
                if (playing || player?.isPlaying == true) pauseInternal()
                else {
                    lastUserIntentPlaying = true
                    playInternal()
                }
            }
            PoreaderPlaybackService.ACTION_NEXT -> nextInternal()
            PoreaderPlaybackService.ACTION_PREV -> previousInternal()
            PoreaderPlaybackService.ACTION_STOP -> pauseInternal()
            else -> return
        }
        updateMediaSession()
    }

    internal fun onServiceDestroyed() = Unit

    internal fun requestNotification() {
        val ctx = appContext ?: return
        if (queue.isEmpty()) return
        try {
            PoreaderPlaybackService.start(ctx)
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to update playback notification", t)
        }
    }

    // ---------------------------------------------------------------------
    // Command handling
    // ---------------------------------------------------------------------

    private fun handleCommand(raw: String): String {
        val obj = try {
            JSONObject(raw)
        } catch (t: Throwable) {
            return errorJson("命令格式错误")
        }
        return when (val cmd = obj.optString("cmd")) {
            "loadQueue" -> handleLoadQueue(obj)
            "updateQueue" -> handleUpdateQueue(obj)
            "play" -> {
                maybeRequestNotificationPermission()
                lastUserIntentPlaying = true
                playInternal()
                publish()
                okJson()
            }
            "pause" -> {
                pauseInternal()
                publish()
                okJson()
            }
            "toggle" -> {
                if (playing || player?.isPlaying == true) pauseInternal() else {
                    lastUserIntentPlaying = true
                    playInternal()
                }
                publish()
                okJson()
            }
            "seek" -> {
                if (queue.isEmpty()) return errorJson("还没有可以播放的内容")
                seekInternal(obj.optDouble("position", 0.0))
                publish()
                okJson()
            }
            "skip" -> {
                if (queue.isEmpty()) return errorJson("还没有可以播放的内容")
                skipInternal(obj.optDouble("delta", 0.0))
                publish()
                okJson()
            }
            "next" -> {
                if (queue.isEmpty()) return errorJson("还没有可以播放的内容")
                if (index + 1 >= queue.size) return errorJson("已经是最后一集")
                nextInternal()
                publish()
                okJson()
            }
            "prev" -> {
                if (queue.isEmpty()) return errorJson("还没有可以播放的内容")
                previousInternal()
                publish()
                okJson()
            }
            "setSpeed" -> {
                setSpeedInternal(obj.optDouble("speed", speed.toDouble()).toFloat())
                publish()
                okJson()
            }
            "setSleepTimer" -> {
                setSleepMinutes(obj.optInt("minutes", 0))
                publish()
                okJson()
            }
            "setSleepChapterEnd" -> {
                cancelSleepInternal()
                sleepMode = "chapterEnd"
                publish()
                okJson()
            }
            "cancelSleep" -> {
                cancelSleepInternal()
                publish()
                okJson()
            }
            "pickFolder" -> launchPicker("folder", null)
            "pickCoverPhoto" -> launchPicker("photo", obj.optString("destination"))
            "pickCoverFile" -> launchPicker("file", obj.optString("destination"))
            "getCheckpoint" -> {
                val result = JSONObject()
                result.put("ok", true)
                val rawCheckpoint = try {
                    prefs.getString(CHECKPOINT_KEY, null)
                } catch (t: Throwable) {
                    null
                }
                result.put(
                    "checkpoint",
                    if (rawCheckpoint == null) JSONObject.NULL else runCatching { JSONObject(rawCheckpoint) }.getOrNull() ?: JSONObject.NULL
                )
                result.toString()
            }
            else -> errorJson("未知命令：$cmd")
        }
    }

    private fun handleLoadQueue(obj: JSONObject): String {
        val arr = obj.optJSONArray("queue") ?: return errorJson("播放队列格式无效")
        val items = parseQueue(arr) ?: return errorJson("播放队列格式无效")
        if (items.isEmpty()) return errorJson("播放队列为空")
        queue.clear()
        queue.addAll(items)
        index = obj.optInt("index", 0).coerceIn(0, queue.lastIndex)
        val markFinished = obj.optBoolean("finished", false)
        val position = max(0.0, obj.optDouble("position", 0.0))
        loadTrack(index, position, obj.optBoolean("autoplay", false) && !markFinished, markFinished)
        publish()
        maybeRequestNotificationPermission()
        return okJson()
    }

    private fun handleUpdateQueue(obj: JSONObject): String {
        val arr = obj.optJSONArray("queue") ?: return errorJson("播放队列格式无效")
        val items = parseQueue(arr) ?: return errorJson("播放队列格式无效")
        if (items.isEmpty()) return errorJson("播放队列格式无效")
        val current = queue.getOrNull(index) ?: return errorJson("当前没有加载播放队列")
        val nextIndex = items.indexOfFirst {
            it.bookId == current.bookId && it.chapterIndex == current.chapterIndex && it.path == current.path
        }
        if (nextIndex < 0) return errorJson("播放队列与当前内容不一致")
        queue.clear()
        queue.addAll(items)
        index = nextIndex
        publish()
        return okJson()
    }

    private fun parseQueue(arr: JSONArray): List<QueueItem>? {
        return try {
            buildList {
                for (i in 0 until arr.length()) {
                    val item = arr.getJSONObject(i)
                    add(
                        QueueItem(
                            bookId = item.optString("bookId"),
                            bookTitle = item.optString("bookTitle"),
                            title = item.optString("title"),
                            path = item.optString("path"),
                            coverPath = item.optString("coverPath").takeIf { it.isNotBlank() },
                            chapterIndex = item.optInt("chapterIndex", i),
                            chapterCount = item.optInt("chapterCount", arr.length())
                        )
                    )
                }
            }
        } catch (t: Throwable) {
            null
        }
    }

    // ---------------------------------------------------------------------
    // Transport
    // ---------------------------------------------------------------------

    private fun loadTrack(newIndex: Int, position: Double, autoplay: Boolean, markFinished: Boolean) {
        if (newIndex !in queue.indices) return
        releasePlayer()
        index = newIndex
        finished = markFinished
        playing = false
        loading = true
        durationSec = 0.0
        val item = queue[newIndex]
        val mp = MediaPlayer()
        player = mp
        try {
            mp.setAudioAttributes(audioAttributes)
            mp.setWakeMode(appContext, PowerManager.PARTIAL_WAKE_LOCK)
            mp.setOnCompletionListener {
                if (player === mp) trackDidEnd()
            }
            mp.setOnErrorListener { _, what, extra ->
                Log.w(TAG, "MediaPlayer error what=$what extra=$extra")
                if (player === mp) {
                    playing = false
                    loading = false
                    lastUserIntentPlaying = false
                    emit("error", message = "无法播放，请检查音频文件是否存在或格式是否受支持")
                    publish()
                }
                true
            }
            mp.setDataSource(item.path)
            mp.prepare()
            durationSec = mp.duration / 1000.0
            if (markFinished) {
                mp.seekTo(mp.duration)
                mp.pause()
                finished = true
                lastUserIntentPlaying = false
            } else {
                if (position > 0) {
                    mp.seekTo((position * 1000).toLong().coerceIn(0L, mp.duration.toLong()).toInt())
                }
                if (autoplay && requestAudioFocus()) {
                    applySpeed(mp)
                    mp.start()
                    playing = true
                    lastUserIntentPlaying = true
                    startTicker()
                } else {
                    mp.pause()
                    playing = false
                    lastUserIntentPlaying = false
                }
            }
            loading = false
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to load track ${item.path}", t)
            mp.release()
            if (player === mp) player = null
            loading = false
            playing = false
            finished = false
            lastUserIntentPlaying = false
            emit("error", message = "无法播放“${item.title}”，请检查音频文件是否存在或格式是否受支持")
        }
        persistCheckpoint()
    }

    private fun playInternal() {
        if (queue.isEmpty()) return
        if (finished) {
            loadTrack(0, 0.0, true, false)
            return
        }
        if (index !in queue.indices) index = 0
        val mp = player
        if (mp == null) {
            loadTrack(index, 0.0, true, false)
            return
        }
        val dur = durationSec
        val pos = currentPosition()
        if (dur > 0 && pos >= dur - 0.05) {
            if (index + 1 < queue.size) {
                loadTrack(index + 1, 0.0, true, false)
            } else {
                loadTrack(0, 0.0, true, false)
            }
            return
        }
        if (!requestAudioFocus()) {
            playing = false
            lastUserIntentPlaying = false
            return
        }
        try {
            applySpeed(mp)
            mp.start()
            playing = true
            loading = false
            finished = false
            interrupted = false
            lastUserIntentPlaying = true
            startTicker()
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to start playback", t)
            playing = false
            lastUserIntentPlaying = false
            emit("error", message = "无法开始播放：${t.message ?: "未知错误"}")
        }
    }

    private fun pauseInternal() {
        try {
            player?.takeIf { it.isPlaying }?.pause()
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to pause", t)
        }
        playing = false
        lastUserIntentPlaying = false
        interrupted = false
        stopTicker()
    }

    private fun currentPosition(): Double {
        if (finished) return durationSec
        return try {
            max(0.0, (player?.currentPosition ?: 0) / 1000.0)
        } catch (t: Throwable) {
            0.0
        }
    }

    private fun seekInternal(seconds: Double) {
        if (queue.isEmpty()) return
        val target = seconds.coerceIn(0.0, max(0.0, durationSec))
        if (finished && target < durationSec - 0.25) finished = false
        try {
            player?.seekTo((target * 1000).toLong().toInt())
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to seek", t)
        }
    }

    private fun skipInternal(delta: Double) {
        seekInternal(currentPosition() + delta)
    }

    private fun nextInternal() {
        if (queue.isEmpty()) return
        if (index + 1 >= queue.size) return
        val wasPlaying = playing || lastUserIntentPlaying
        loadTrack(index + 1, 0.0, wasPlaying, false)
    }

    private fun previousInternal() {
        if (queue.isEmpty()) return
        val wasPlaying = playing || lastUserIntentPlaying
        if (currentPosition() > 5.0 && !finished) {
            seekInternal(0.0)
            if (wasPlaying) playInternal()
            return
        }
        if (index > 0) {
            loadTrack(index - 1, 0.0, wasPlaying, false)
        } else {
            finished = false
            seekInternal(0.0)
            if (wasPlaying) playInternal()
        }
    }

    private fun setSpeedInternal(newSpeed: Float) {
        speed = newSpeed.coerceIn(0.5f, 3.0f)
        prefs.edit().putFloat(SPEED_KEY, speed).apply()
        if (playing) player?.let { applySpeed(it) }
    }

    private fun applySpeed(mp: MediaPlayer) {
        if (Build.VERSION.SDK_INT >= 23) {
            try {
                mp.playbackParams = PlaybackParams().setSpeed(speed).setPitch(1.0f)
            } catch (t: Throwable) {
                Log.w(TAG, "Unable to apply playback speed", t)
            }
        }
    }

    private fun trackDidEnd() {
        playing = false
        if (finished) return
        if (sleepMode == "chapterEnd") {
            cancelSleepInternal()
            if (index + 1 < queue.size) loadTrack(index + 1, 0.0, false, false) else markFinishedInternal()
            emit("sleepTimerFired", message = "本集已播完，已停止播放")
            publish()
            return
        }
        val wasPlaying = lastUserIntentPlaying
        if (index + 1 < queue.size) {
            loadTrack(index + 1, 0.0, wasPlaying, false)
        } else {
            markFinishedInternal()
        }
        publish()
    }

    private fun markFinishedInternal() {
        try {
            player?.pause()
            player?.seekTo(player?.duration ?: 0)
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to mark finished", t)
        }
        finished = true
        playing = false
        loading = false
        lastUserIntentPlaying = false
        stopTicker()
        val title = queue.getOrNull(index)?.bookTitle ?: "本书"
        emit("bookFinished", message = "已听完《$title》")
    }

    // ---------------------------------------------------------------------
    // Sleep timer
    // ---------------------------------------------------------------------

    private fun setSleepMinutes(minutes: Int) {
        cancelSleepInternal()
        if (minutes <= 0) return
        sleepMode = "minutes"
        sleepDeadlineMs = SystemClock.elapsedRealtime() + minutes * 60_000L
        sleepTimer = object : CountDownTimer(minutes * 60_000L, 500L) {
            override fun onTick(millisUntilFinished: Long) = Unit
            override fun onFinish() {
                if (sleepMode != "minutes") return
                val wasActive = playing || player?.isPlaying == true
                cancelSleepInternal()
                if (wasActive) {
                    try {
                        player?.pause()
                    } catch (t: Throwable) {
                        Log.w(TAG, "Unable to pause for sleep timer", t)
                    }
                    playing = false
                    lastUserIntentPlaying = false
                    stopTicker()
                }
                emit("sleepTimerFired", message = "睡眠定时已到，已停止播放")
                publish()
            }
        }.also { it.start() }
    }

    private fun cancelSleepInternal() {
        sleepTimer?.cancel()
        sleepTimer = null
        sleepMode = "off"
        sleepDeadlineMs = 0
    }

    private fun sleepRemaining(): Double = when (sleepMode) {
        "minutes" -> max(0.0, (sleepDeadlineMs - SystemClock.elapsedRealtime()) / 1000.0)
        "chapterEnd" -> -1.0
        else -> 0.0
    }

    // ---------------------------------------------------------------------
    // Snapshot / persistence
    // ---------------------------------------------------------------------

    private fun snapshotJson(): String {
        val item = queue.getOrNull(index)
        val obj = JSONObject()
        obj.put("status", if (loading) "loading" else if (playing || player?.isPlaying == true) "playing" else "paused")
        obj.put("bookId", item?.bookId ?: "")
        obj.put("index", if (item == null) 0 else index)
        obj.put("position", if (finished) durationSec else currentPosition())
        obj.put("duration", durationSec)
        obj.put("speed", speed.toDouble())
        obj.put("finished", finished)
        obj.put("title", item?.title ?: "")
        obj.put("bookTitle", item?.bookTitle ?: "")
        obj.put("chapterCount", queue.size)
        obj.put("sleepMode", sleepMode)
        obj.put("sleepRemaining", sleepRemaining())
        val output = currentOutput()
        obj.put("outputType", output.first)
        obj.put("outputName", output.second)
        obj.put("interrupted", interrupted)
        if (events.isNotEmpty()) {
            val arr = JSONArray()
            while (events.isNotEmpty()) arr.put(events.removeFirst())
            obj.put("events", arr)
        }
        return obj.toString()
    }

    private fun currentOutput(): Pair<String, String> {
        val manager = audioManager ?: return "speaker" to ""
        val devices = try {
            manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
        } catch (t: Throwable) {
            emptyArray()
        }
        fun find(vararg types: Int): AudioDeviceInfo? = devices.firstOrNull { it.type in types }
        find(
            AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
            AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
            AudioDeviceInfo.TYPE_BLE_HEADSET,
            AudioDeviceInfo.TYPE_BLE_SPEAKER
        )?.let { return "bluetooth" to (it.productName?.toString()?.takeIf { name -> name.isNotBlank() } ?: "蓝牙设备") }
        find(AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE)?.let {
            return "usb" to (it.productName?.toString()?.takeIf { name -> name.isNotBlank() } ?: "USB 音频")
        }
        find(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES)?.let {
            return "headphones" to (it.productName?.toString()?.takeIf { name -> name.isNotBlank() } ?: "耳机")
        }
        find(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER)?.let { return "speaker" to "" }
        return "speaker" to ""
    }

    private fun persistCheckpoint() {
        val item = queue.getOrNull(index) ?: return
        val obj = JSONObject()
        obj.put("bookId", item.bookId)
        obj.put("index", index)
        obj.put("position", if (finished) durationSec else currentPosition())
        obj.put("finished", finished)
        obj.put("updatedAt", System.currentTimeMillis().toDouble())
        try {
            prefs.edit().putString(CHECKPOINT_KEY, obj.toString()).apply()
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to save checkpoint", t)
        }
    }

    private fun restoreCheckpointIfUseful() = Unit

    private fun publish() {
        updateMediaSession()
        persistCheckpoint()
        requestNotification()
    }

    private fun startTicker() {
        mainHandler.removeCallbacks(ticker)
        mainHandler.postDelayed(ticker, 2000)
    }

    private fun stopTicker() {
        mainHandler.removeCallbacks(ticker)
    }

    private fun releasePlayer() {
        try {
            player?.release()
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to release player", t)
        }
        player = null
        playing = false
        loading = false
        stopTicker()
    }

    private fun emit(type: String, path: String? = null, name: String? = null, message: String? = null) {
        val event = JSONObject()
        event.put("type", type)
        path?.let { event.put("path", it) }
        name?.let { event.put("name", it) }
        message?.let { event.put("message", it) }
        events.addLast(event)
        while (events.size > 50) events.removeFirst()
    }

    private fun emitOnMain(type: String, path: String? = null, name: String? = null, message: String? = null) {
        mainHandler.post { emit(type, path, name, message) }
    }

    private fun okJson(): String = "{\"ok\":true}"

    private fun errorJson(message: String): String =
        JSONObject().put("ok", false).put("error", message).toString()

    private fun maybeRequestNotificationPermission() {
        if (notificationPermissionAsked || Build.VERSION.SDK_INT < 33) return
        val activity = activityRef?.get() ?: return
        notificationPermissionAsked = true
        try {
            if (activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), NOTIFICATION_PERMISSION_CODE)
            }
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to request notification permission", t)
        }
    }

    // ---------------------------------------------------------------------
    // Pickers
    // ---------------------------------------------------------------------

    private fun launchPicker(kind: String, destination: String?): String {
        if (kind != "folder" && destination.isNullOrBlank()) return errorJson("封面保存路径无效")
        val activity = activityRef?.get() ?: return errorJson("暂时无法打开选择器")
        pendingKind = kind
        pendingCoverDestination = destination
        return try {
            val intent = Intent(activity, PoreaderPickerActivity::class.java)
                .putExtra(PoreaderPickerActivity.EXTRA_KIND, kind)
            activity.startActivity(intent)
            okJson()
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to open picker", t)
            pendingKind = null
            pendingCoverDestination = null
            errorJson("暂时无法打开选择器")
        }
    }

    internal fun pickerStartFailed(kind: String, message: String?) {
        mainHandler.post {
            pendingKind = null
            pendingCoverDestination = null
            emit(
                if (kind == "folder") "folderPickFailed" else "coverPickFailed",
                message = message ?: "无法打开选择器"
            )
        }
    }

    internal fun handlePickerCancelled(kind: String) {
        pendingKind = null
        pendingCoverDestination = null
        emit(if (kind == "folder") "folderPickCancelled" else "coverPickCancelled")
    }

    internal fun handlePickerResult(activity: Activity, kind: String, uri: Uri) {
        val destination = pendingCoverDestination
        pendingKind = null
        pendingCoverDestination = null
        if (kind == "folder") {
            Thread {
                copyFolder(activity.applicationContext, uri)
            }.start()
        } else {
            if (destination.isNullOrBlank()) {
                emitOnMain("coverPickFailed", message = "封面保存路径无效")
                return
            }
            Thread {
                processCover(activity.applicationContext, uri, destination)
            }.start()
        }
    }

    private fun copyFolder(ctx: Context, treeUri: Uri) {
        try {
            try {
                ctx.contentResolver.takePersistableUriPermission(
                    treeUri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION
                )
            } catch (_: Throwable) {
                // The one-shot read grant is enough for the copy.
            }
            val name = sanitizedFolderName(treeDisplayName(ctx, treeUri) ?: "有声书")
            val wrapper = File(dataDir, "Imports/${UUID.randomUUID()}")
            val destination = File(wrapper, name)
            if (!destination.mkdirs()) throw IllegalStateException("无法创建导入目录")
            val rootId = DocumentsContract.getTreeDocumentId(treeUri)
            copyDocumentChildren(ctx, treeUri, rootId, destination, 0)
            if (destination.listFiles().isNullOrEmpty()) {
                wrapper.deleteRecursively()
                emitOnMain("folderPickFailed", message = "所选文件夹里没有可导入的文件")
                return
            }
            emitOnMain("folderPicked", path = destination.absolutePath, name = name)
        } catch (t: Throwable) {
            Log.w(TAG, "Folder import failed", t)
            emitOnMain("folderPickFailed", message = "复制文件夹失败：${t.message ?: "未知错误"}")
        }
    }

    private fun copyDocumentChildren(
        ctx: Context,
        treeUri: Uri,
        parentId: String,
        destination: File,
        depth: Int,
    ) {
        if (depth > 24) return
        val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentId)
        val projection = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE
        )
        ctx.contentResolver.query(childrenUri, projection, null, null, null)?.use { cursor ->
            while (cursor.moveToNext()) {
                val id = cursor.getString(0) ?: continue
                val displayName = cursor.getString(1) ?: "未命名"
                val mime = cursor.getString(2) ?: ""
                val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, id)
                if (mime == DocumentsContract.Document.MIME_TYPE_DIR) {
                    val dir = uniqueFile(destination, sanitizedFileName(displayName))
                    if (dir.mkdirs()) copyDocumentChildren(ctx, treeUri, id, dir, depth + 1)
                } else if (isImportable(displayName, mime)) {
                    val output = uniqueFile(destination, sanitizedFileName(displayName))
                    ctx.contentResolver.openInputStream(docUri)?.use { input ->
                        output.outputStream().use { out -> input.copyTo(out) }
                    }
                }
            }
        }
    }

    private fun isImportable(name: String, mime: String): Boolean {
        val ext = name.substringAfterLast('.', "").lowercase()
        if (ext in setOf("mp3", "m4a", "m4b", "aac", "wav", "aif", "aiff", "caf", "flac", "ogg", "opus")) return true
        if (ext in setOf("jpg", "jpeg", "png", "webp", "gif", "heic", "heif")) return true
        return mime.startsWith("audio/") || mime.startsWith("image/")
    }

    private fun treeDisplayName(ctx: Context, treeUri: Uri): String? {
        return try {
            val rootId = DocumentsContract.getTreeDocumentId(treeUri)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootId)
            ctx.contentResolver.query(docUri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            }
        } catch (t: Throwable) {
            null
        }
    }

    private fun sanitizedFolderName(raw: String): String {
        val value = sanitizedFileName(raw).trim()
        return if (value.isEmpty() || value == "." || value == "..") "有声书" else value
    }

    private fun sanitizedFileName(raw: String): String {
        val value = raw.replace('/', '-').replace('\\', '-').replace("\u0000", "").trim()
        return if (value.isEmpty() || value == "." || value == "..") "未命名" else value
    }

    private fun uniqueFile(dir: File, name: String): File {
        var candidate = File(dir, name)
        if (!candidate.exists()) return candidate
        val dot = name.lastIndexOf('.')
        val base = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        var n = 2
        while (candidate.exists()) {
            candidate = File(dir, "$base ($n)$ext")
            n += 1
        }
        return candidate
    }

    private fun processCover(ctx: Context, uri: Uri, destination: String) {
        try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            ctx.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
            var sample = 1
            while (bounds.outWidth / sample > 1280 || bounds.outHeight / sample > 1280) sample *= 2
            val options = BitmapFactory.Options().apply { inSampleSize = sample }
            val decoded = ctx.contentResolver.openInputStream(uri)?.use {
                BitmapFactory.decodeStream(it, null, options)
            } ?: throw IllegalStateException("无法读取所选图片")
            val longest = max(decoded.width, decoded.height)
            val scaled = if (longest > 640) {
                val scale = 640f / longest
                Bitmap.createScaledBitmap(
                    decoded,
                    max(1, (decoded.width * scale).toInt()),
                    max(1, (decoded.height * scale).toInt()),
                    true
                ).also { if (it !== decoded) decoded.recycle() }
            } else {
                decoded
            }
            val out = File(destination)
            out.parentFile?.mkdirs()
            out.outputStream().use { stream ->
                if (!scaled.compress(Bitmap.CompressFormat.JPEG, 82, stream)) {
                    throw IllegalStateException("无法写入封面")
                }
            }
            scaled.recycle()
            emitOnMain("coverPicked", path = destination)
        } catch (t: Throwable) {
            Log.w(TAG, "Cover processing failed", t)
            emitOnMain("coverPickFailed", message = "封面图片处理失败：${t.message ?: "未知错误"}")
        }
    }
}
