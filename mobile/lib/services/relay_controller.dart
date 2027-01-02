import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:http/http.dart' as http;
import 'package:local_auth/local_auth.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/relay_models.dart';
import 'notification_service.dart';
import 'widget_service.dart';

const String kDefaultRelayUrl = 'https://cortex.itsash.in';
const _kAuthStorageKey = 'cortex_relay_auth_v1';
const _kBioLockKey = 'cortex_biometric_lock_v1';
const _kCachePrefix = 'cortex_cache_v1_';
const _kCachedIndexKey = 'cortex_cached_index_v1';

class RelayController extends ChangeNotifier {
  final _storage = const FlutterSecureStorage();
  final _localAuth = LocalAuthentication();
  final _rng = Random();

  PairedAuth? auth;
  bool loadingAuth = true;
  bool connected = false;
  bool biometricLock = false;
  String? errorMessage;

  List<WindowSession> sessions = const [];
  List<RelayAlert> alerts = const [];
  Map<String, String> cachedWorkspaces = const {};

  String? activeWindowId;
  String? activeTabId;
  String? pendingWidgetWindowId;
  bool activeBusy = false;
  DateTime? busySince;
  bool viewingCached = false;
  String activeEngine = '';
  String activeModel = '';
  String activeModelKind = '';
  String? activeAgent;
  String? activeEffort;
  String activeEditMode = 'auto';
  bool activeChrome = false;
  bool activeNight = false;
  Map<String, dynamic> usageLimits = const {};
  bool refreshingLimits = false;
  DateTime? lastLimitsSync;

  List<ModelGroup> modelGroups = const [];
  List<AgentOption> agents = const [];
  List<SkillOption> skills = const [];
  List<ChatTabSummary> activeTabs = const [];
  List<ChatItem> items = const [];
  List<ApprovalCard> pendingApprovals = const [];
  List<QuestionCard> pendingQuestions = const [];

  List<ChangedFile> changedFiles = const [];
  final Map<String, String> diffsByPath = {};
  List<ProcEntry> procs = const [];
  final Map<String, String> procOutputs = {};
  List<PortEntry> ports = const [];
  final Map<String, String> toolOutputs = {};
  String? lastNotice;

  WebSocketChannel? _channel;
  StreamSubscription? _sub;
  Timer? _reconnectTimer;
  Timer? _limitsTimer;
  Timer? _refreshFinishTimer;
  int _reconnectAttempt = 0;
  bool _disposed = false;

  void _syncWidget({bool immediate = false}) {
    WidgetService.instance.scheduleSync(
      connected: connected,
      sessions: sessions,
      activeWindowId: activeWindowId,
      activeProcs: procs,
      fallbackLimits: usageLimits,
      immediate: immediate,
    );
  }

  void _startLimitsAutoSync() {
    _limitsTimer?.cancel();
    _limitsTimer = Timer.periodic(const Duration(minutes: 2), (_) {
      if (connected && sessions.isNotEmpty) {
        unawaited(refreshLimits(force: false));
      }
    });
  }

  void setPendingWidgetWindow(String? windowId) {
    if (windowId == null || windowId.isEmpty) return;
    pendingWidgetWindowId = windowId;
    notifyListeners();
  }

  String? consumePendingWidgetWindow() {
    final id = pendingWidgetWindowId;
    pendingWidgetWindowId = null;
    return id;
  }

  void _setBusy(bool busy) {
    if (busy && !activeBusy) {
      busySince = DateTime.now();
    } else if (!busy) {
      busySince = null;
    }
    activeBusy = busy;
  }

  Future<void> init() async {
    loadingAuth = true;
    notifyListeners();
    try {
      WidgetService.instance.init(onOpenWindow: setPendingWidgetWindow);
      final launchWin = await WidgetService.instance.consumeLaunchWindowId();
      if (launchWin != null) pendingWidgetWindowId = launchWin;
      final prefs = await SharedPreferences.getInstance();
      biometricLock = prefs.getBool(_kBioLockKey) ?? false;
      final idxRaw = prefs.getString(_kCachedIndexKey);
      if (idxRaw != null) {
        final decoded = jsonDecode(idxRaw) as Map<String, dynamic>;
        cachedWorkspaces = decoded.map((k, v) => MapEntry(k, v.toString()));
      }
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

  Future<void> setBiometricLock(bool enabled) async {
    if (enabled) {
      final ok = await _authenticate('Enable biometric lock for approvals');
      if (!ok) return;
    }
    biometricLock = enabled;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_kBioLockKey, enabled);
    notifyListeners();
  }

  Future<bool> _authenticate(String reason) async {
    try {
      final supported = await _localAuth.isDeviceSupported();
      if (!supported) return true;
      return await _localAuth.authenticate(
        localizedReason: reason,
        options: const AuthenticationOptions(stickyAuth: true),
      );
    } catch (_) {
      return false;
    }
  }

  Future<void> pair({required String serverUrl, required String code, String? deviceName}) async {
    final cleanUrl = serverUrl.trim().replaceAll(RegExp(r'/+$'), '');
    final cleanCode = code.trim().toUpperCase().replaceAll(RegExp(r'[^A-Z0-9]'), '');
    if (cleanUrl.isEmpty || cleanCode.length != 6) {
      throw Exception('Enter a valid 6-character pairing code.');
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
    _setBusy(false);
    _syncWidget();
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
    _limitsTimer?.cancel();
    _refreshFinishTimer?.cancel();
    _sub?.cancel();
    _sub = null;
    _channel?.sink.close();
    _channel = null;
    connected = false;
    refreshingLimits = false;
    if (clearAuth) auth = null;
  }

  void _handleDisconnect(int? closeCode) {
    connected = false;
    _syncWidget();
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
    if (ch != null) ch.sink.add(jsonEncode(msg));
  }

  void _cmd(String action, [Map<String, dynamic> payload = const {}]) {
    final wid = activeWindowId;
    if (wid == null || viewingCached) return;
    _send({'type': 'cmd', 'windowId': wid, 'action': action, 'payload': payload});
  }

  void refreshSessions() {
    unawaited(refreshLimits(force: true));
  }

  Future<void> refreshLimits({bool force = true}) async {
    if (!connected) {
      connect();
      return;
    }
    refreshingLimits = true;
    notifyListeners();
    _send({'type': 'listSessions'});
    final seen = <String>{};
    for (final session in sessions) {
      if (seen.add(session.deviceId)) {
        _send({
          'type': 'cmd',
          'windowId': session.windowId,
          'action': 'refreshUsage',
          'payload': {'force': force},
        });
      }
    }
    _refreshFinishTimer?.cancel();
    _refreshFinishTimer = Timer(const Duration(seconds: 4), () {
      if (!_disposed && refreshingLimits) {
        refreshingLimits = false;
        notifyListeners();
      }
    });
    await Future<void>.delayed(const Duration(milliseconds: 600));
  }

  void subscribeWindow(String windowId, {String? tabId}) {
    viewingCached = false;
    activeWindowId = windowId;
    activeTabId = tabId;
    items = const [];
    pendingApprovals = const [];
    pendingQuestions = const [];
    modelGroups = const [];
    changedFiles = const [];
    procs = const [];
    ports = const [];
    _setBusy(false);
    notifyListeners();
    _send({'type': 'subscribe', 'windowId': windowId, 'tabId': ?tabId});
    _cmd('listChanges');
    _cmd('listProcs');
  }

  Future<bool> openCachedWorkspace(String workspaceName) async {
    final prefs = await SharedPreferences.getInstance();
    final raw = prefs.getString('$_kCachePrefix$workspaceName');
    if (raw == null) return false;
    final decoded = jsonDecode(raw) as Map<String, dynamic>;
    viewingCached = true;
    activeWindowId = 'cached:$workspaceName';
    activeTabId = null;
    activeBusy = false;
    activeModel = (decoded['model'] ?? '').toString();
    activeTabs = const [];
    pendingApprovals = const [];
    pendingQuestions = const [];
    items = ((decoded['items'] as List?) ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(ChatItem.fromJson)
        .toList();
    notifyListeners();
    return true;
  }

  Future<void> _saveCache(String workspaceName) async {
    if (workspaceName.isEmpty || items.isEmpty) return;
    try {
      final prefs = await SharedPreferences.getInstance();
      final payload = {
        'model': activeModel,
        'savedAt': DateTime.now().millisecondsSinceEpoch,
        'items': items.length > 80 ? items.sublist(items.length - 80).map((i) => i.toJson()).toList() : items.map((i) => i.toJson()).toList(),
      };
      await prefs.setString('$_kCachePrefix$workspaceName', jsonEncode(payload));
      final updated = Map<String, String>.from(cachedWorkspaces);
      updated[workspaceName] = DateTime.now().toIso8601String();
      cachedWorkspaces = updated;
      await prefs.setString(_kCachedIndexKey, jsonEncode(updated));
    } catch (_) {
      // ignore cache errors
    }
  }

  void unsubscribeWindow() {
    if (!viewingCached) _send({'type': 'unsubscribe'});
    activeWindowId = null;
    viewingCached = false;
    notifyListeners();
  }

  void sendPrompt(String text, {List<AttachedImage> images = const []}) {
    if (text.trim().isEmpty && images.isEmpty) return;
    _cmd('send', {
      'tabId': activeTabId,
      'text': text.trim(),
      if (images.isNotEmpty) 'images': images.map((i) => i.toJson()).toList(),
    });
  }

  void cancelActive() => _cmd('cancel', {'tabId': activeTabId});
  void cancelAllWindows() => _send({'type': 'cmd', 'action': 'cancelAllWindows', 'payload': {}});
  void newTab() => _cmd('newTab');

  void switchTab(String tabId) {
    final wid = activeWindowId;
    if (wid == null || viewingCached) return;
    activeTabId = tabId;
    _cmd('switchTab', {'tabId': tabId});
    _send({'type': 'subscribe', 'windowId': wid, 'tabId': tabId});
  }

  void requestModels() => _cmd('listModels');
  void requestSkills() => _cmd('listSkills');
  void requestChanges() => _cmd('listChanges');
  final _documents = <String, Completer<String>>{};

  Future<String> openMarkdown(String path) async {
    if (!connected || viewingCached || activeWindowId == null || activeTabId == null) {
      throw Exception('Reconnect to this workspace to open the document.');
    }
    final id = '${DateTime.now().microsecondsSinceEpoch}-${_rng.nextInt(1<<30)}';
    final response = _documents[id] = Completer<String>();
    try {
      _cmd('openMarkdown', {'path':path,'requestId':id,'tabId':activeTabId});
      return await response.future.timeout(const Duration(seconds: 12),
        onTimeout: () => throw Exception('No reply. Check your connection and update the relay and VS Code extension.'));
    } finally {
      _documents.remove(id);
    }
  }

  void requestDiff(String path) => _cmd('getDiff', {'path': path});
  void keepChanges({List<String>? paths}) => _cmd('keep', {'paths': ?paths});
  void revertChanges({List<String>? paths}) => _cmd('revert', {'paths': ?paths});
  void commitChanges(String message) => _cmd('commit', {'message': message});
  void requestProcs() => _cmd('listProcs');
  void requestProcOutput(String id) => _cmd('procOutput', {'id': id});
  void stopProc(String id) => _cmd('stopProc', {'id': id});
  void stopAllProcs() => _cmd('stopAllProcs');
  void requestPorts() => _cmd('listPorts');
  void stopPort(int pid) => _cmd('stopPort', {'pid': pid});
  void requestToolOutput(String id) => _cmd('getToolOutput', {'id': id});
  void stopSubagent(String taskId) => _cmd('stopSubagent', {'taskId': taskId});

  void selectModel(String kind, String model,{String scope='chat'}) {
    if (model.trim().isEmpty) return;
    activeModelKind = kind;
    activeModel = model.trim();
    notifyListeners();
    _cmd('selectModel', {'tabId': activeTabId, 'kind': kind, 'model': model.trim(),'scope':scope});
  }

  void selectAgent(String? name) {
    activeAgent = name?.isNotEmpty == true ? name : null;
    notifyListeners();
    _cmd('selectAgent', {'name': name ?? ''});
  }

  void selectEffort(String? effort) {
    activeEffort = effort?.isNotEmpty == true ? effort : null;
    notifyListeners();
    _cmd('selectEffort', {'effort': effort ?? ''});
  }

  void selectEditMode(String mode) {
    activeEditMode = mode;
    notifyListeners();
    _cmd('selectEditMode', {'mode': mode});
  }

  void toggleChrome() {
    activeChrome = !activeChrome;
    notifyListeners();
    _cmd('toggleChrome', {'tabId': activeTabId});
  }

  void toggleNight() {
    activeNight = !activeNight;
    notifyListeners();
    _cmd('toggleNight', {'enabled': activeNight});
  }

  Future<bool> approve(String callId, String decision) async {
    if (biometricLock && decision != 'deny') {
      final ok = await _authenticate('Approve tool execution in VS Code');
      if (!ok) return false;
    }
    pendingApprovals = pendingApprovals.where((a) => a.callId != callId).toList();
    notifyListeners();
    _cmd('approve', {'tabId': activeTabId, 'callId': callId, 'decision': decision});
    return true;
  }

  void answerQuestion(String callId, List<List<String>> answers, {List<String>? other}) {
    pendingQuestions = pendingQuestions.where((q) => q.callId != callId).toList();
    notifyListeners();
    _cmd('answer', {'tabId': activeTabId, 'callId': callId, 'answers': answers, 'other': ?other});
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
        if (extractRemainingLimits(sessions).isNotEmpty) {
          lastLimitsSync = DateTime.now();
          refreshingLimits = false;
        }
        alerts = ((msg['alerts'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(RelayAlert.fromJson)
            .toList();
        if (activeWindowId != null && !viewingCached) {
          _send({'type': 'subscribe', 'windowId': activeWindowId, if (activeTabId != null) 'tabId': activeTabId});
        }
        _startLimitsAutoSync();
        if (sessions.isNotEmpty) {
          unawaited(refreshLimits(force: false));
        }
        _syncWidget(immediate: true);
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
        if (extractRemainingLimits(sessions).isNotEmpty) {
          lastLimitsSync = DateTime.now();
          refreshingLimits = false;
          _refreshFinishTimer?.cancel();
        }
        _syncWidget(immediate: true);
        notifyListeners();
        break;

      case 'snapshot':
        if (msg['windowId']?.toString() != activeWindowId) return;
        activeTabId = msg['tabId']?.toString();
        _setBusy(msg['busy'] == true);
        activeEngine = (msg['engine'] ?? '').toString();
        activeModel = (msg['model'] ?? '').toString();
        activeAgent = msg['agent']?.toString();
        activeEffort = msg['effort']?.toString();
        if (msg['editMode'] != null) activeEditMode = msg['editMode'].toString();
        activeChrome = msg['chrome'] == true;
        activeNight = msg['night'] == true;
        if (msg['usageLimits'] is Map<String, dynamic>) {
          usageLimits = msg['usageLimits'] as Map<String, dynamic>;
        }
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
        final wsName = sessions.where((s) => s.windowId == activeWindowId).firstOrNull?.workspaceName;
        if (wsName != null) unawaited(_saveCache(wsName));
        if (extractLimitsFromMap(usageLimits).isNotEmpty) {
          lastLimitsSync = DateTime.now();
        }
        _syncWidget(immediate: true);
        notifyListeners();
        break;

      case 'document':
        if (msg['windowId'] != activeWindowId) return;
        final reply = _documents.remove(msg['requestId']);
        if (msg['text'] is String) {
          reply?.complete(msg['text'] as String);
        } else {
          reply?.completeError(Exception(msg['error'] ?? 'Document unavailable'));
        }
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

      case 'notifyDismiss':
        NotificationService.instance.cancelAll();
        break;

      case 'error':
        errorMessage = (msg['message'] ?? 'Relay error').toString();
        notifyListeners();
        break;
    }
  }

  static const _busyStatuses = {'running', 'sleeping', 'attention'};

  bool? get _tabBusy {
    final own = activeTabs.where((t) => t.id == activeTabId).firstOrNull;
    return own == null ? null : _busyStatuses.contains(own.status);
  }

  static const _tabEvents = {'item', 'itemUpdate', 'delta', 'approval', 'approvalDone', 'questions', 'questionsDone'};

  void _upsert(ChatItem item) {
    final idx = item.id == null ? -1 : items.lastIndexWhere((i) => i.id == item.id && i.kind == item.kind);
    final next = [...items];
    if (idx >= 0) {
      next[idx] = item;
    } else {
      next.add(item);
    }
    items = next.length > 200 ? next.sublist(next.length - 200) : next;
    final wsName = sessions.where((s) => s.windowId == activeWindowId).firstOrNull?.workspaceName;
    if (wsName != null) unawaited(_saveCache(wsName));
    _syncWidget();
    notifyListeners();
  }

  void _applyChatEvent(Map<String, dynamic> ev) {
    final tab = ev['tabId']?.toString();
    if (tab != null && activeTabId != null && tab != activeTabId && _tabEvents.contains(ev['type'])) return;
    switch (ev['type']) {
      case 'status':
        _setBusy(_tabBusy ?? ev['busy'] == true);
        if (ev['model'] != null) activeModel = ev['model'].toString();
        if (ev.containsKey('agent')) activeAgent = ev['agent']?.toString();
        if (ev.containsKey('effort')) activeEffort = ev['effort']?.toString();
        if (ev['editMode'] != null) activeEditMode = ev['editMode'].toString();
        if (ev['chrome'] is Map && (ev['chrome'] as Map)['on'] is bool) {
          activeChrome = (ev['chrome'] as Map)['on'] == true;
        }
        if (ev['night'] is bool) activeNight = ev['night'] == true;
        _syncWidget();
        notifyListeners();
        break;
      case 'tabs':
        activeTabs = ((ev['tabs'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ChatTabSummary.fromJson)
            .toList();
        _setBusy(_tabBusy ?? activeBusy);
        _syncWidget();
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
        final limits = Map<String, dynamic>.from(usageLimits);
        for (final rawG in (ev['groups'] as List?) ?? const []) {
          if (rawG is Map<String, dynamic> && rawG['limit'] != null) {
            limits[(rawG['kind'] ?? '').toString()] = rawG['limit'];
          }
        }
        usageLimits = limits;
        if (extractLimitsFromMap(usageLimits).isNotEmpty) {
          lastLimitsSync = DateTime.now();
          _syncWidget(immediate: true);
        }
        notifyListeners();
        break;
      case 'skills':
        agents = ((ev['agents'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(AgentOption.fromJson)
            .where((a) => a.name.isNotEmpty)
            .toList();
        skills = ((ev['skills'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(SkillOption.fromJson)
            .where((s) => s.name.isNotEmpty)
            .toList();
        notifyListeners();
        break;
      case 'changes':
        changedFiles = ((ev['files'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ChangedFile.fromJson)
            .where((f) => f.path.isNotEmpty)
            .toList();
        notifyListeners();
        break;
      case 'remoteData':
        switch (ev['kind']) {
          case 'fileDiff':
            final p = (ev['path'] ?? '').toString();
            if (p.isNotEmpty) diffsByPath[p] = (ev['diff'] ?? '').toString();
            notifyListeners();
            break;
          case 'procs':
            procs = ((ev['procs'] as List?) ?? const [])
                .whereType<Map<String, dynamic>>()
                .map(ProcEntry.fromJson)
                .toList();
            _syncWidget();
            notifyListeners();
            break;
          case 'procOutput':
            final id = (ev['id'] ?? '').toString();
            if (id.isNotEmpty) procOutputs[id] = (ev['data'] ?? '').toString();
            notifyListeners();
            break;
          case 'ports':
            ports = ((ev['ports'] as List?) ?? const [])
                .whereType<Map<String, dynamic>>()
                .map(PortEntry.fromJson)
                .toList();
            notifyListeners();
            break;
          case 'toolOutput':
            final id = (ev['id'] ?? '').toString();
            if (id.isNotEmpty) toolOutputs[id] = (ev['text'] ?? '').toString();
            notifyListeners();
            break;
          case 'commitResult':
            lastNotice = (ev['message'] ?? '').toString();
            notifyListeners();
            break;
        }
        break;
      case 'item':
        final raw = ev['item'];
        if (raw is Map<String, dynamic>) {
          final parsed = ChatItem.fromJson(raw);
          _upsert(parsed);
          if (parsed.kind == 'tool' && (parsed.tool == 'run_command' || parsed.tool == 'Bash')) {
            requestProcs();
          }
          if (parsed.kind == 'file') {
            requestChanges();
          }
        }
        break;
      case 'itemUpdate':
        final raw = ev['item'];
        if (raw is Map<String, dynamic>) _upsert(ChatItem.fromJson(raw));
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
