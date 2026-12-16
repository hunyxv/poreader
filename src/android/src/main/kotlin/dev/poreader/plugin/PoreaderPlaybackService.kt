package dev.poreader.plugin

import android.app.Notification
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.IBinder
import android.util.Log

class PoreaderPlaybackService : Service() {
    companion object {
        const val CHANNEL_ID = "poreader.playback"
        const val NOTIFICATION_ID = 7311
        const val ACTION_PLAY = "dev.poreader.action.PLAY"
        const val ACTION_PAUSE = "dev.poreader.action.PAUSE"
        const val ACTION_TOGGLE = "dev.poreader.action.TOGGLE"
        const val ACTION_PREV = "dev.poreader.action.PREV"
        const val ACTION_NEXT = "dev.poreader.action.NEXT"
        const val ACTION_STOP = "dev.poreader.action.STOP"

        fun start(context: Context) {
            val intent = Intent(context, PoreaderPlaybackService::class.java)
            if (Build.VERSION.SDK_INT >= 26) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action
        if (action == ACTION_STOP) {
            PoreaderNative.onServiceAction(action)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        if (action != null) PoreaderNative.onServiceAction(action)
        val notification: Notification? = try {
            PoreaderNative.buildNotification(this)
        } catch (t: Throwable) {
            Log.w("Poreader", "Unable to build notification", t)
            null
        }
        if (notification == null) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        startForeground(NOTIFICATION_ID, notification)
        return START_STICKY
    }

    override fun onDestroy() {
        PoreaderNative.onServiceDestroyed()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}

