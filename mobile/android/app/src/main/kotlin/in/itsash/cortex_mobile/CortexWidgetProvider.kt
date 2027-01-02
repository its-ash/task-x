package `in`.itsash.cortex_mobile

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.view.View
import android.widget.RemoteViews
import org.json.JSONArray
import org.json.JSONObject

class CortexWidgetProvider : AppWidgetProvider() {

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        for (appWidgetId in appWidgetIds) {
            updateAppWidget(context, appWidgetManager, appWidgetId)
        }
    }

    companion object {
        const val PREFS_NAME = "cortex_widget_prefs"
        const val KEY_STATE = "widget_state_json"
        const val EXTRA_WINDOW_ID = "cortex_launch_window_id"

        fun saveAndRefresh(context: Context, jsonPayload: String) {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            prefs.edit().putString(KEY_STATE, jsonPayload).apply()

            val manager = AppWidgetManager.getInstance(context)
            val component = ComponentName(context, CortexWidgetProvider::class.java)
            val ids = manager.getAppWidgetIds(component)
            if (ids.isNotEmpty()) {
                for (id in ids) {
                    updateAppWidget(context, manager, id)
                }
            }
        }

        private fun updateAppWidget(
            context: Context,
            appWidgetManager: AppWidgetManager,
            appWidgetId: Int
        ) {
            val views = RemoteViews(context.packageName, R.layout.cortex_widget)
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val raw = prefs.getString(KEY_STATE, null)

            var launchWindowId: String? = null

            if (!raw.isNullOrBlank()) {
                try {
                    val data = JSONObject(raw)
                    val connected = data.optBoolean("connected", false)
                    val runningTasks = data.optInt("runningTasks", 0)
                    val runningProcs = data.optInt("runningProcs", 0)
                    val pendingAttention = data.optInt("pendingAttention", 0)
                    val workspaces = data.optInt("workspaces", 0)
                    val headline = data.optString("headline", "")
                    val subline = data.optString("subline", "")
                    val updatedLabel = data.optString("updatedLabel", "")
                    val winId = data.optString("activeWindowId", "")
                    if (winId.isNotEmpty()) launchWindowId = winId

                    // Status pill styling
                    val (pillText, pillBg, pillColor) = when {
                        !connected -> Triple("OFFLINE", R.drawable.widget_pill_offline, "#D1D5DB")
                        pendingAttention > 0 -> Triple(
                            "ACTION · $pendingAttention",
                            R.drawable.widget_pill_warn,
                            "#FDE68A"
                        )
                        runningTasks > 0 || runningProcs > 0 -> Triple(
                            "LIVE · ${maxOf(runningTasks, 1)} ACTIVE",
                            R.drawable.widget_pill_live,
                            "#93C5FD"
                        )
                        workspaces > 0 -> Triple("ONLINE · $workspaces", R.drawable.widget_pill_ok, "#6EE7B7")
                        else -> Triple("READY", R.drawable.widget_pill_ok, "#6EE7B7")
                    }
                    views.setTextViewText(R.id.widget_status_pill, pillText)
                    views.setInt(R.id.widget_status_pill, "setBackgroundResource", pillBg)
                    views.setTextColor(R.id.widget_status_pill, Color.parseColor(pillColor))

                    if (headline.isNotEmpty()) {
                        views.setTextViewText(R.id.widget_process_headline, headline)
                    }
                    if (subline.isNotEmpty()) {
                        views.setTextViewText(R.id.widget_process_subline, subline)
                    }

                    val limits = data.optJSONArray("limits") ?: JSONArray()
                    bindLimits(views, limits)

                    val footerLeft = when {
                        runningProcs > 0 -> "$runningProcs cmd${if (runningProcs == 1) "" else "s"} running · Tap to inspect"
                        workspaces > 0 -> "$workspaces desktop window${if (workspaces == 1) "" else "s"} · Tap to open"
                        else -> "Tap to open live monitor"
                    }
                    views.setTextViewText(R.id.widget_footer_left, footerLeft)
                    views.setTextViewText(R.id.widget_updated, updatedLabel)
                } catch (_: Exception) {
                    // Keep default layout placeholders on malformed JSON
                }
            }

            // Deep link tap to MainActivity (opens active workspace if running)
            val intent = Intent(context, MainActivity::class.java).apply {
                action = Intent.ACTION_MAIN
                addCategory(Intent.CATEGORY_LAUNCHER)
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                if (!launchWindowId.isNullOrEmpty()) {
                    putExtra(EXTRA_WINDOW_ID, launchWindowId)
                }
            }
            val pendingIntent = PendingIntent.getActivity(
                context,
                appWidgetId,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            views.setOnClickPendingIntent(R.id.widget_root, pendingIntent)

            appWidgetManager.updateAppWidget(appWidgetId, views)
        }

        private fun bindLimits(views: RemoteViews, limits: JSONArray) {
            val rows = intArrayOf(R.id.limit_row_0, R.id.limit_row_1, R.id.limit_row_2, R.id.limit_row_3)
            val labels = intArrayOf(R.id.limit_label_0, R.id.limit_label_1, R.id.limit_label_2, R.id.limit_label_3)
            val metas = intArrayOf(R.id.limit_meta_0, R.id.limit_meta_1, R.id.limit_meta_2, R.id.limit_meta_3)
            val barsOk = intArrayOf(R.id.limit_bar_ok_0, R.id.limit_bar_ok_1, R.id.limit_bar_ok_2, R.id.limit_bar_ok_3)
            val barsWarn = intArrayOf(R.id.limit_bar_warn_0, R.id.limit_bar_warn_1, R.id.limit_bar_warn_2, R.id.limit_bar_warn_3)
            val barsDanger = intArrayOf(R.id.limit_bar_danger_0, R.id.limit_bar_danger_1, R.id.limit_bar_danger_2, R.id.limit_bar_danger_3)

            val count = minOf(limits.length(), 4)
            views.setViewVisibility(R.id.widget_limits_empty, if (count == 0) View.VISIBLE else View.GONE)

            for (i in 0 until 4) {
                if (i >= count) {
                    views.setViewVisibility(rows[i], View.GONE)
                    continue
                }
                val item = limits.optJSONObject(i)
                if (item == null) {
                    views.setViewVisibility(rows[i], View.GONE)
                    continue
                }
                val label = item.optString("label", "Provider")
                val rem = item.optInt("remainingPct", 0).coerceIn(0, 100)
                val reset = item.optString("reset", "")
                val meta = if (reset.isNotEmpty()) "$rem% · $reset" else "$rem% left"

                views.setViewVisibility(rows[i], View.VISIBLE)
                views.setTextViewText(labels[i], label)
                views.setTextViewText(metas[i], meta)

                val metaColor = when {
                    rem <= 20 -> "#F87171"
                    rem <= 50 -> "#FBBF24"
                    else -> "#34D399"
                }
                views.setTextColor(metas[i], Color.parseColor(metaColor))

                views.setViewVisibility(barsOk[i], if (rem > 50) View.VISIBLE else View.GONE)
                views.setViewVisibility(barsWarn[i], if (rem in 21..50) View.VISIBLE else View.GONE)
                views.setViewVisibility(barsDanger[i], if (rem <= 20) View.VISIBLE else View.GONE)

                views.setProgressBar(barsOk[i], 100, rem, false)
                views.setProgressBar(barsWarn[i], 100, rem, false)
                views.setProgressBar(barsDanger[i], 100, rem, false)
            }
        }
    }
}
