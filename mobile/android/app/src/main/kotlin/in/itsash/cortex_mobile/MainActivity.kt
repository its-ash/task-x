package `in`.itsash.cortex_mobile

import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Intent
import android.os.Build
import android.os.Bundle
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterFragmentActivity() {
    companion object {
        private const val WIDGET_CHANNEL = "in.itsash.cortex_mobile/widget"
    }

    private var pendingWindowId: String? = null
    private var widgetChannel: MethodChannel? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        extractWindowId(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        extractWindowId(intent)
        pendingWindowId?.let { wid ->
            widgetChannel?.invokeMethod("openWindow", wid)
        }
    }

    private fun extractWindowId(intent: Intent?) {
        val wid = intent?.getStringExtra(CortexWidgetProvider.EXTRA_WINDOW_ID)
        if (!wid.isNullOrBlank()) {
            pendingWindowId = wid
        }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, WIDGET_CHANNEL)
        widgetChannel = channel
        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                "updateWidget" -> {
                    val payload = call.argument<String>("payload")
                    if (payload != null) {
                        CortexWidgetProvider.saveAndRefresh(applicationContext, payload)
                        result.success(true)
                    } else {
                        result.error("INVALID_ARG", "Missing widget payload", null)
                    }
                }
                "canPinWidget" -> {
                    val supported = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
                        AppWidgetManager.getInstance(applicationContext).isRequestPinAppWidgetSupported
                    result.success(supported)
                }
                "pinWidget" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        val mgr = AppWidgetManager.getInstance(applicationContext)
                        if (mgr.isRequestPinAppWidgetSupported) {
                            val provider = ComponentName(applicationContext, CortexWidgetProvider::class.java)
                            val ok = mgr.requestPinAppWidget(provider, null, null)
                            result.success(ok)
                        } else {
                            result.success(false)
                        }
                    } else {
                        result.success(false)
                    }
                }
                "consumeLaunchWindowId" -> {
                    val wid = pendingWindowId
                    pendingWindowId = null
                    result.success(wid)
                }
                else -> result.notImplemented()
            }
        }
    }
}
