import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:http/http.dart' as http;
import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/relay_models.dart';
import 'notification_service.dart';

const String kDefaultRelayUrl = 'https://agent.itsash.in';
const _kAuthStorageKey = 'task_x_relay_auth_v1';

class RelayController extends ChangeNotifier {
  final _storage = const FlutterSecureStorage();
  final _rng = Random();

  PairedAuth? auth;
  bool loadingAuth = true;
  bool connected = false;
  String? errorMessage;

  List<WindowSession> sessions = const [];
  List<RelayAlert> alerts = const [];

  String? activeWindowId;
  String? activeTabId;
  bool activeBusy = false;
  String activeEngine = '';
  String activeModel = '';
  String activeModelKind = '';
  List<ModelGroup> modelGroups = const [];
  List<ChatTabSummary> activeTabs = const [];
  List<ChatItem> items = const [];
  List<ApprovalCard> pendingApprovals = const [];
  List<QuestionCard> pendingQuestions = const [];

  WebSocketChannel? _channel;
  StreamSubscription? _sub;
  Timer? _reconnectTimer;
  int _reconnectAttempt = 0;
  bool _disposed = false;

  Future<void> init() async {
    loadingAuth = true;
    notifyListeners();
    try {
      final raw = await _storage.read(key: _kAuthStorageKey);
      if (raw != null && raw.isNotEmpty) {
        final parsed = PairedAuth.fromJson(jsonDecode(raw) as Map<String, dynamic>);
        if (parsed.token.isNotEmpty && parsed.serverUrl.isNotEmpty) {
          auth = parsed;
          connect();
        }
      }
    } catch (_) {
      // Ignore corrupt storage
    } finally {
      loadingAuth = false;
      notifyListeners();
    }
  }

  Future<void> pair({required String serverUrl, required String code, String? deviceName}) async {
    final cleanUrl = serverUrl.trim().replaceAll(RegExp(r'/+$'), '');
    final cleanCode = code.trim().toUpperCase().replaceAll(RegExp(r'[^A-Z0-9]'), '');
    if (cleanUrl.isEmpty || cleanCode.length != 6) {
      throw Exception('Enter a valid server URL and 6-character pairing code.');
    }
    final name = deviceName?.trim().isNotEmpty == true
        ? deviceName!.trim()
        : (Platform.isAndroid ? 'Android Phone' : Platform.isIOS ? 'iPhone' : 'Mobile App');

    final res = await http.post(
      Uri.parse('$cleanUrl/api/pair/claim'),
      headers: {'Content-Type': 'application/json'},
      body: jsonEncode({'code': cleanCode, 'deviceName': name, 'kind': 'mobile'}),
    );
    if (res.statusCode < 200 || res.statusCode >= 300) {
      String msg = 'Pairing failed (${res.statusCode})';
      try {
        final j = jsonDecode(res.body) as Map<String, dynamic>;
        if (j['error'] is String) msg = j['error'] as String;
      } catch (_) {}
      throw Exception(msg);
    }
    final data = jsonDecode(res.body) as Map<String, dynamic>;
    final paired = PairedAuth(
      serverUrl: cleanUrl,
      token: data['token'] as String,
      deviceId: data['deviceId'] as String,
      groupId: data['groupId'] as String,
    );
    auth = paired;
    await _storage.write(key: _kAuthStorageKey, value: jsonEncode(paired.toJson()));
    errorMessage = null;
    notifyListeners();
    connect();
  }

  Future<void> unpair() async {
    _disconnect(clearAuth: true);
    await _storage.delete(key: _kAuthStorageKey);
    sessions = const [];
    alerts = const [];
    activeWindowId = null;
    items = const [];
    pendingApprovals = const [];
    pendingQuestions = const [];
    notifyListeners();
  }

  void connect() {
    final a = auth;
    if (_disposed || a == null) return;
    _reconnectTimer?.cancel();
    _sub?.cancel();
    _channel?.sink.close();

    final wsUrl = '${a.serverUrl.replaceFirst(RegExp(r'^http'), 'ws')}/ws';
    try {
      final ch = WebSocketChannel.connect(Uri.parse(wsUrl));
      _channel = ch;
      _sub = ch.stream.listen(
        _onMessage,
        onError: (_) => _handleDisconnect(null),
        onDone: () => _handleDisconnect(ch.closeCode),
      );
      _send({'type': 'hello', 'role': 'mobile', 'token': a.token});
    } catch (e) {
      errorMessage = e.toString();
      notifyListeners();
      _scheduleReconnect();
    }
  }

  void _disconnect({bool clearAuth = false}) {
    _reconnectTimer?.cancel();
    _sub?.cancel();
    _sub = null;
    _channel?.sink.close();
    _channel = null;
    connected = false;
    if (clearAuth) auth = null;
  }

  void _handleDisconnect(int? closeCode) {
    connected = false;
    notifyListeners();
    if (closeCode == 4003) {
      errorMessage = 'This device was revoked from VS Code. Pair again to reconnect.';
      unpair();
      return;
    }
    _scheduleReconnect();
  }

  void _scheduleReconnect() {
    if (_disposed || auth == null) return;
    final cap = min(30000, 1000 * pow(2, min(_reconnectAttempt, 5)).toInt());
    final delayMs = max(600, _rng.nextInt(cap + 1));
    _reconnectAttempt += 1;
    _reconnectTimer?.cancel();
    _reconnectTimer = Timer(Duration(milliseconds: delayMs), connect);
  }

  void _send(Map<String, dynamic> msg) {
    final ch = _channel;
    if (ch != null) {
      ch.sink.add(jsonEncode(msg));
    }
  }

  void refreshSessions() {
    if (!connected) {
      connect();
      return;
    }
    _send({'type': 'listSessions'});
  }

  void subscribeWindow(String windowId, {String? tabId}) {
    activeWindowId = windowId;
    activeTabId = tabId;
    items = const [];
    pendingApprovals = const [];
    pendingQuestions = const [];
    modelGroups = const [];
    notifyListeners();
    _send({'type': 'subscribe', 'windowId': windowId, if (tabId != null) 'tabId': tabId});
  }

  void unsubscribeWindow() {
    activeWindowId = null;
    _send({'type': 'unsubscribe'});
    notifyListeners();
  }

  void sendPrompt(String text) {
    final wid = activeWindowId;
    if (wid == null || text.trim().isEmpty) return;
    _send({
      'type': 'cmd',
      'windowId': wid,
      'action': 'send',
      'payload': {'tabId': activeTabId, 'text': text.trim()},
    });
  }

  void cancelActive() {
    final wid = activeWindowId;
    if (wid == null) return;
    _send({
      'type': 'cmd',
      'windowId': wid,
      'action': 'cancel',
      'payload': {'tabId': activeTabId},
    });
  }

  void cancelAllWindows() {
    _send({'type': 'cmd', 'action': 'cancelAllWindows', 'payload': {}});
  }

  void newTab() {
    final wid = activeWindowId;
    if (wid == null) return;
    _send({'type': 'cmd', 'windowId': wid, 'action': 'newTab', 'payload': {}});
  }

  void switchTab(String tabId) {
    final wid = activeWindowId;
    if (wid == null) return;
    activeTabId = tabId;
    _send({'type': 'cmd', 'windowId': wid, 'action': 'switchTab', 'payload': {'tabId': tabId}});
    _send({'type': 'subscribe', 'windowId': wid, 'tabId': tabId});
  }

  void requestModels() {
    final wid = activeWindowId;
    if (wid == null) return;
    _send({'type': 'cmd', 'windowId': wid, 'action': 'listModels', 'payload': {}});
  }

  void selectModel(String kind, String model) {
    final wid = activeWindowId;
    if (wid == null || model.trim().isEmpty) return;
    activeModelKind = kind;
    activeModel = model.trim();
    notifyListeners();
    _send({
      'type': 'cmd',
      'windowId': wid,
      'action': 'selectModel',
      'payload': {'tabId': activeTabId, 'kind': kind, 'model': model.trim()},
    });
  }

  void approve(String callId, String decision) {
    final wid = activeWindowId;
    if (wid == null) return;
    pendingApprovals = pendingApprovals.where((a) => a.callId != callId).toList();
    notifyListeners();
    _send({
      'type': 'cmd',
      'windowId': wid,
      'action': 'approve',
      'payload': {'tabId': activeTabId, 'callId': callId, 'decision': decision},
    });
  }

  void answerQuestion(String callId, List<List<String>> answers, {List<String>? other}) {
    final wid = activeWindowId;
    if (wid == null) return;
    pendingQuestions = pendingQuestions.where((q) => q.callId != callId).toList();
    notifyListeners();
    _send({
      'type': 'cmd',
      'windowId': wid,
      'action': 'answer',
      'payload': {'tabId': activeTabId, 'callId': callId, 'answers': answers, if (other != null) 'other': other},
    });
  }

  void _onMessage(dynamic raw) {
    Map<String, dynamic> msg;
    try {
      msg = jsonDecode(raw.toString()) as Map<String, dynamic>;
    } catch (_) {
      return;
    }

    switch (msg['type']) {
      case 'ready':
        connected = true;
        _reconnectAttempt = 0;
        errorMessage = null;
        sessions = ((msg['sessions'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(WindowSession.fromJson)
            .toList();
        alerts = ((msg['alerts'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(RelayAlert.fromJson)
            .toList();
        if (activeWindowId != null) {
          _send({'type': 'subscribe', 'windowId': activeWindowId, if (activeTabId != null) 'tabId': activeTabId});
        }
        notifyListeners();
        break;

      case 'ping':
        _send({'type': 'pong', 'ts': DateTime.now().millisecondsSinceEpoch});
        break;

      case 'sessions':
        sessions = ((msg['sessions'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(WindowSession.fromJson)
            .toList();
        notifyListeners();
        break;

      case 'snapshot':
        if (msg['windowId']?.toString() != activeWindowId) return;
        activeTabId = msg['tabId']?.toString();
        activeBusy = msg['busy'] == true;
        activeEngine = (msg['engine'] ?? '').toString();
        activeModel = (msg['model'] ?? '').toString();
        activeTabs = ((msg['tabs'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ChatTabSummary.fromJson)
            .toList();
        items = ((msg['items'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ChatItem.fromJson)
            .toList();
        pendingApprovals = ((msg['pendingApprovals'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ApprovalCard.fromJson)
            .toList();
        pendingQuestions = ((msg['pendingQuestions'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(QuestionCard.fromJson)
            .toList();
        notifyListeners();
        break;

      case 'event':
        if (msg['windowId']?.toString() != activeWindowId) return;
        final ev = msg['event'];
        if (ev is Map<String, dynamic>) _applyChatEvent(ev);
        break;

      case 'notify':
        final a = msg['alert'];
        if (a is Map<String, dynamic>) {
          final alert = RelayAlert.fromJson(a);
          alerts = [alert, ...alerts.take(49)];
          NotificationService.instance.showAlert(alert);
          notifyListeners();
        }
        break;

      case 'error':
        errorMessage = (msg['message'] ?? 'Relay error').toString();
        notifyListeners();
        break;
    }
  }

  void _applyChatEvent(Map<String, dynamic> ev) {
    switch (ev['type']) {
      case 'status':
        activeBusy = ev['busy'] == true;
        if (ev['model'] != null) activeModel = ev['model'].toString();
        notifyListeners();
        break;
      case 'tabs':
        activeTabs = ((ev['tabs'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ChatTabSummary.fromJson)
            .toList();
        notifyListeners();
        break;
      case 'models':
        modelGroups = ((ev['groups'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ModelGroup.fromJson)
            .where((g) => g.models.isNotEmpty || g.loading)
            .toList();
        final act = ev['active'];
        if (act is Map<String, dynamic>) {
          if (act['kind'] != null) activeModelKind = act['kind'].toString();
          if (act['model'] != null) activeModel = act['model'].toString();
        }
        notifyListeners();
        break;
      case 'item':
        final raw = ev['item'];
        if (raw is Map<String, dynamic>) {
          items = [...items, ChatItem.fromJson(raw)];
          if (items.length > 200) items = items.sublist(items.length - 200);
          notifyListeners();
        }
        break;
      case 'itemUpdate':
        final raw = ev['item'];
        if (raw is Map<String, dynamic>) {
          final updated = ChatItem.fromJson(raw);
          final idx = items.lastIndexWhere((i) => i.id != null && i.id == updated.id);
          if (idx >= 0) {
            final copy = [...items];
            copy[idx] = updated;
            items = copy;
          } else {
            items = [...items, updated];
          }
          notifyListeners();
        }
        break;
      case 'delta':
        final chunk = (ev['text'] ?? '').toString();
        if (chunk.isEmpty) return;
        if (items.isNotEmpty && items.last.kind == 'assistant') {
          final copy = [...items];
          copy[copy.length - 1] = copy.last.copyWith(text: copy.last.text + chunk);
          items = copy;
        } else {
          items = [...items, ChatItem(kind: 'assistant', text: chunk)];
        }
        notifyListeners();
        break;
      case 'approval':
        final card = ApprovalCard.fromJson(ev);
        pendingApprovals = [...pendingApprovals.where((a) => a.callId != card.callId), card];
        notifyListeners();
        break;
      case 'approvalDone':
        final id = ev['callId']?.toString();
        pendingApprovals = pendingApprovals.where((a) => a.callId != id).toList();
        notifyListeners();
        break;
      case 'questions':
        final card = QuestionCard.fromJson(ev);
        pendingQuestions = [...pendingQuestions.where((q) => q.callId != card.callId), card];
        notifyListeners();
        break;
      case 'questionsDone':
        final id = ev['callId']?.toString();
        pendingQuestions = pendingQuestions.where((q) => q.callId != id).toList();
        notifyListeners();
        break;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _disconnect();
    super.dispose();
  }
}
