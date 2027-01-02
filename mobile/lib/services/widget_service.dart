import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../models/relay_models.dart';

/// Bridges Flutter state to the native Android Home Screen Widget (`CortexWidgetProvider`).
/// Safely no-ops on non-Android platforms and during widget tests.
class WidgetService {
  WidgetService._();
  static final WidgetService instance = WidgetService._();

  static const _channel = MethodChannel('in.itsash.cortex_mobile/widget');

  Timer? _debounce;
  String? _lastPayload;
  void Function(String windowId)? _onOpenWindow;

  bool get _isAndroid => !kIsWeb && Platform.isAndroid;

  void init({void Function(String windowId)? onOpenWindow}) {
    _onOpenWindow = onOpenWindow;
    if (!_isAndroid) return;
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'openWindow' && call.arguments is String) {
        final wid = call.arguments as String;
        if (wid.isNotEmpty) _onOpenWindow?.call(wid);
      }
    });
  }

  Future<String?> consumeLaunchWindowId() async {
    if (!_isAndroid) return null;
    try {
      final res = await _channel.invokeMethod<String>('consumeLaunchWindowId');
      return (res != null && res.isNotEmpty) ? res : null;
    } catch (_) {
      return null;
    }
  }

  Future<bool> canPinWidget() async {
    if (!_isAndroid) return false;
    try {
      return await _channel.invokeMethod<bool>('canPinWidget') ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> pinWidget() async {
    if (!_isAndroid) return false;
    try {
      return await _channel.invokeMethod<bool>('pinWidget') ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Builds a compact JSON snapshot for the native Android widget and pushes it.
  void scheduleSync({
    required bool connected,
    required List<WindowSession> sessions,
    String? activeWindowId,
    List<ProcEntry> activeProcs = const [],
    Map<String, dynamic> fallbackLimits = const {},
    bool immediate = false,
  }) {
    if (!_isAndroid) return;
    _debounce?.cancel();
    if (immediate) {
      unawaited(_pushNow(
        connected: connected,
        sessions: sessions,
        activeWindowId: activeWindowId,
        activeProcs: activeProcs,
        fallbackLimits: fallbackLimits,
      ));
      return;
    }
    _debounce = Timer(const Duration(milliseconds: 250), () {
      unawaited(_pushNow(
        connected: connected,
        sessions: sessions,
        activeWindowId: activeWindowId,
        activeProcs: activeProcs,
        fallbackLimits: fallbackLimits,
      ));
    });
  }

  Future<void> _pushNow({
    required bool connected,
    required List<WindowSession> sessions,
    String? activeWindowId,
    List<ProcEntry> activeProcs = const [],
    Map<String, dynamic> fallbackLimits = const {},
  }) async {
    final payload = jsonEncode(
      buildWidgetPayload(
        connected: connected,
        sessions: sessions,
        activeWindowId: activeWindowId,
        activeProcs: activeProcs,
        fallbackLimits: fallbackLimits,
      ),
    );
    if (payload == _lastPayload) return;
    _lastPayload = payload;
    try {
      await _channel.invokeMethod<bool>('updateWidget', {'payload': payload});
    } catch (_) {
      // Ignore platform errors when running headless or in tests
    }
  }

  /// Pure function (unit-testable) that projects live desktop sessions and CLI limits
  /// into the exact JSON structure consumed by `CortexWidgetProvider.kt`.
  static Map<String, dynamic> buildWidgetPayload({
    required bool connected,
    required List<WindowSession> sessions,
    String? activeWindowId,
    List<ProcEntry> activeProcs = const [],
    Map<String, dynamic> fallbackLimits = const {},
    DateTime? now,
  }) {
    final ts = now ?? DateTime.now();
    final hh = ts.hour.toString().padLeft(2, '0');
    final mm = ts.minute.toString().padLeft(2, '0');

    final runningWindows = sessions.where((s) => s.busy).toList();
    final attentionWindows = sessions.where((s) => s.pendingApprovals > 0 || s.pendingQuestions > 0).toList();
    final totalProcs = sessions.fold<int>(0, (sum, s) => sum + s.processes);
    final totalSubagents = sessions.fold<int>(0, (sum, s) => sum + (s.subagents ?? 0));
    final totalAttention = sessions.fold<int>(0, (sum, s) => sum + s.pendingApprovals + s.pendingQuestions);

    final primary = attentionWindows.firstOrNull ??
        runningWindows.firstOrNull ??
        sessions.where((s) => s.windowId == activeWindowId).firstOrNull ??
        sessions.firstOrNull;

    String headline;
    String subline;
    if (!connected) {
      headline = 'Reconnecting to Cortex relay…';
      subline = sessions.isEmpty ? 'Open Cortex on desktop to sync live' : '${sessions.length} cached workspace(s)';
    } else if (primary == null) {
      headline = 'No active VS Code windows';
      subline = 'Open a project with Cortex to monitor live';
    } else {
      final parts = <String>['~/${primary.workspaceName}'];
      if (primary.pendingApprovals > 0) {
        parts.add('Needs approval');
      } else if (primary.pendingQuestions > 0) {
        parts.add('Question waiting');
      } else if (primary.busy) {
        parts.add('Running');
      } else {
        parts.add('Idle');
      }
      if (totalProcs > 0) parts.add('$totalProcs cmd${totalProcs == 1 ? '' : 's'}');
      if (totalSubagents > 0) parts.add('$totalSubagents subagent${totalSubagents == 1 ? '' : 's'}');
      headline = parts.join(' · ');

      final runningCmd = activeProcs.where((p) => p.status == 'running').firstOrNull;
      if (primary.activeTool != null && primary.activeTool!.isNotEmpty) {
        subline = '› ${primary.activeTool}';
      } else if (runningCmd != null && runningCmd.command.isNotEmpty) {
        subline = '› ${runningCmd.command}';
      } else if (primary.lastPrompt != null && primary.lastPrompt!.isNotEmpty) {
        final resp = primary.lastResponse?.isNotEmpty == true ? ' → ${primary.lastResponse}' : '';
        subline = '\$ ${primary.lastPrompt}$resp';
      } else if (primary.lastResponse != null && primary.lastResponse!.isNotEmpty) {
        subline = primary.lastResponse!;
      } else {
        subline = '${primary.machineName} · ${primary.model ?? primary.engine ?? 'Cortex'}';
      }
    }

    // Aggregate remaining limits across all windows, prioritizing 5h / primary windows first.
    final sessionBars = extractRemainingLimits(sessions);
    final bars = sessionBars.isNotEmpty ? sessionBars : extractLimitsFromMap(fallbackLimits);
    final widgetLimits = bars
        .take(4)
        .map((b) => {
              'label': b.shortLabel,
              'remainingPct': b.remainingPct,
              'reset': b.reset,
            })
        .toList();

    return {
      'connected': connected,
      'workspaces': sessions.length,
      'runningTasks': runningWindows.length,
      'runningProcs': totalProcs,
      'runningSubagents': totalSubagents,
      'pendingAttention': totalAttention,
      'activeWindowId': primary?.windowId ?? '',
      'headline': headline,
      'subline': subline,
      'limits': widgetLimits,
      'updatedLabel': '$hh:$mm',
    };
  }
}
