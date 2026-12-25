package com.aiagentroom.agent_room_remote

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "agent_room/keep_connected").setMethodCallHandler { call, result ->
            val intent = Intent(this, KeepConnectedService::class.java)
            when (call.method) {
                "start" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) startForegroundService(intent) else startService(intent)
                    result.success(true)
                }
                "stop" -> {
                    stopService(intent)
                    result.success(true)
                }
                else -> result.notImplemented()
            }
        }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "agent_room/links").setMethodCallHandler { call, result ->
            val address = Uri.parse(call.arguments as? String ?: "")
            when {
                call.method != "open" -> result.notImplemented()
                // Only web pages. Another kind of address could start something in another app.
                address.scheme?.lowercase() != "https" && address.scheme?.lowercase() != "http" -> result.success(false)
                else -> result.success(
                    try {
                        startActivity(Intent(Intent.ACTION_VIEW, address))
                        true
                    } catch (error: ActivityNotFoundException) {
                        false
                    },
                )
            }
        }
    }

    // Back on the first screen would close the app and its connections. It only leaves the screen, like Home.
    override fun popSystemNavigator(): Boolean = moveTaskToBack(true)

    // The connections end with this screen, so the notification that says they are open goes too.
    override fun onDestroy() {
        stopService(Intent(this, KeepConnectedService::class.java))
        super.onDestroy()
    }
}
