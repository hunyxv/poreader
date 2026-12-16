package dev.poreader.plugin

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import android.util.Log

/**
 * A tiny transparent activity used as an ActivityResult trampoline. It lets a library plugin
 * open SAF without requiring the host activity to override onActivityResult.
 */
class PoreaderPickerActivity : Activity() {
    companion object {
        const val EXTRA_KIND = "dev.poreader.extra.KIND"
        private const val REQUEST = 7412
    }

    private var kind: String = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        kind = intent?.getStringExtra(EXTRA_KIND) ?: ""
        if (kind.isEmpty()) {
            finish()
            return
        }
        val picker = when (kind) {
            "folder" -> Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            "photo" -> {
                if (Build.VERSION.SDK_INT >= 33) {
                    Intent(MediaStore.ACTION_PICK_IMAGES).setType("image/*")
                } else {
                    imagePicker()
                }
            }
            else -> imagePicker()
        }
        try {
            startActivityForResult(picker, REQUEST)
        } catch (t: Throwable) {
            Log.w("Poreader", "Unable to launch picker", t)
            PoreaderNative.pickerStartFailed(kind, "无法打开选择器")
            finish()
        }
    }

    private fun imagePicker(): Intent =
        Intent(Intent.ACTION_GET_CONTENT)
            .setType("image/*")
            .addCategory(Intent.CATEGORY_OPENABLE)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQUEST) return
        val uri: Uri? = data?.data
        if (resultCode == RESULT_OK && uri != null) {
            PoreaderNative.handlePickerResult(this, kind, uri)
        } else {
            PoreaderNative.handlePickerCancelled(kind)
        }
        finish()
    }
}
