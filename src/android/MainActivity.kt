package dev.dioxus.main

import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import android.webkit.WebView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

typealias BuildConfig = dev.poreader.audiobook.BuildConfig

/**
 * Draws the WebView behind the status and navigation bars, and mirrors the real WindowInsets
 * into CSS custom properties so the page can respect notches/gesture bars while its backgrounds
 * still fill the whole screen.
 */
class MainActivity : WryActivity() {
    private val handler = Handler(Looper.getMainLooper())
    private var webView: WebView? = null
    private var safeTop = 0
    private var safeBottom = 0
    private var safeLeft = 0
    private var safeRight = 0
    private var injectAttempts = 0
    private var insetsInstalled = false
    private var edgeToEdgeConfigured = false

    private val injectRunnable = object : Runnable {
        override fun run() {
            injectSafeArea()
            injectAttempts += 1
            if (injectAttempts < 48) {
                handler.postDelayed(this, 250)
            }
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        configureEdgeToEdge()
    }

    override fun onPostCreate(savedInstanceState: Bundle?) {
        super.onPostCreate(savedInstanceState)
        configureEdgeToEdge()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        scheduleSafeAreaInjection()
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        this.webView = webView
        webView.setBackgroundColor(Color.rgb(8, 10, 13))
        injectSafeArea()
        scheduleSafeAreaInjection()
    }

    private fun configureEdgeToEdge() {
        if (edgeToEdgeConfigured) return
        edgeToEdgeConfigured = true

        val background = Color.rgb(8, 10, 13)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.setBackgroundDrawable(ColorDrawable(background))
        window.decorView.setBackgroundColor(background)
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isStatusBarContrastEnforced = false
            window.isNavigationBarContrastEnforced = false
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val attrs = window.attributes
            attrs.layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            window.attributes = attrs
        }
        val controller = WindowCompat.getInsetsController(window, window.decorView)
        controller.isAppearanceLightStatusBars = false
        controller.isAppearanceLightNavigationBars = false

        if (!insetsInstalled) {
            insetsInstalled = true
            ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { _, insets ->
                val bars = insets.getInsets(
                    WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
                )
                safeTop = bars.top
                safeBottom = bars.bottom
                safeLeft = bars.left
                safeRight = bars.right
                injectSafeArea()
                insets
            }
            ViewCompat.requestApplyInsets(window.decorView)
        }
        scheduleSafeAreaInjection()
    }

    private fun scheduleSafeAreaInjection() {
        handler.removeCallbacks(injectRunnable)
        injectAttempts = 0
        handler.postDelayed(injectRunnable, 0)
    }

    private fun injectSafeArea() {
        val view = webView ?: return
        // WindowInsets are physical pixels; CSS px live in WebView device pixel ratio units.
        val script = "(function(){var d=window.devicePixelRatio||1;var s=document.documentElement.style;" +
            "s.setProperty('--safe-top',(${safeTop}/d)+'px');" +
            "s.setProperty('--safe-bottom',(${safeBottom}/d)+'px');" +
            "s.setProperty('--safe-left',(${safeLeft}/d)+'px');" +
            "s.setProperty('--safe-right',(${safeRight}/d)+'px');})()"
        try {
            view.evaluateJavascript(script, null)
        } catch (_: Throwable) {
            // The WebView can already be gone while the activity is being torn down.
        }
    }
}
