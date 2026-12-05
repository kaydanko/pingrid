package app.syntrope.pingrid

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.os.Build
import android.util.Log
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class InstallApkArgs {
  lateinit var path: String
}

/**
 * Installs an update downloaded and verified by the Rust side
 * (src-tauri/src/updater) through a PackageInstaller session. Android shows
 * its own confirmation; the APK must be signed with the same key as the
 * installed app, or Android refuses it.
 */
@TauriPlugin
class UpdaterPlugin(private val activity: Activity) : Plugin(activity) {
  private val action = "${activity.packageName}.UPDATE_INSTALL_STATUS"
  @Volatile private var sessionId = -1

  private val receiver = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      // Only the session we opened; anything else is not ours to act on.
      if (intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -2) != sessionId) return
      when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
        PackageInstaller.STATUS_PENDING_USER_ACTION -> {
          val confirm = if (Build.VERSION.SDK_INT >= 33) {
            intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
          } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_INTENT)
          }
          if (confirm != null) {
            confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            activity.startActivity(confirm)
          }
        }
        PackageInstaller.STATUS_SUCCESS -> Log.i(TAG, "update installed")
        else -> Log.w(TAG, "update not installed: $status ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
      }
    }
  }

  init {
    // Not exported: only our own PendingIntent, sent by the system for us, reaches it.
    ContextCompat.registerReceiver(activity, receiver, IntentFilter(action), ContextCompat.RECEIVER_NOT_EXPORTED)
  }

  @Command
  fun installApk(invoke: Invoke) {
    val args = invoke.parseArgs(InstallApkArgs::class.java)
    val apk = File(args.path)
    if (!apk.isFile) {
      invoke.reject("update file is missing")
      return
    }
    try {
      val installer = activity.packageManager.packageInstaller
      val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
      params.setAppPackageName(activity.packageName)
      params.setSize(apk.length())
      val id = installer.createSession(params)
      installer.openSession(id).use { session ->
        apk.inputStream().use { input ->
          session.openWrite("pingrid.apk", 0, apk.length()).use { out ->
            input.copyTo(out)
            session.fsync(out)
          }
        }
        sessionId = id
        val intent = Intent(action).setPackage(activity.packageName)
        // The system adds the status extras, so the PendingIntent must be mutable.
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or
          (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
        val pending = PendingIntent.getBroadcast(activity, id, intent, flags)
        session.commit(pending.intentSender)
      }
      invoke.resolve()
    } catch (e: Exception) {
      Log.e(TAG, "update install failed", e)
      invoke.reject(e.message ?: e.javaClass.simpleName)
    }
  }

  companion object {
    private const val TAG = "PingridUpdater"
  }
}
