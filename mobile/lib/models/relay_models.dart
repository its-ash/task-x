class PairedAuth {
  const PairedAuth({
    required this.serverUrl,
    required this.token,
    required this.deviceId,
    required this.groupId,
  });

  final String serverUrl;
  final String token;
  final String deviceId;
  final String groupId;

  Map<String, dynamic> toJson() => {
        'serverUrl': serverUrl,
        'token': token,
        'deviceId': deviceId,
        'groupId': groupId,
      };

  factory PairedAuth.fromJson(Map<String, dynamic> j) => PairedAuth(
        serverUrl: (j['serverUrl'] ?? '') as String,
        token: (j['token'] ?? '') as String,
        deviceId: (j['deviceId'] ?? '') as String,
        groupId: (j['groupId'] ?? '') as String,
      );
}

class ChatTabSummary {
  const ChatTabSummary({
    required this.id,
    required this.title,
    required this.status,
    required this.active,
  });

  final String id;
  final String title;
  final String status;
  final bool active;

  factory ChatTabSummary.fromJson(Map<String, dynamic> j) => ChatTabSummary(
        id: (j['id'] ?? '').toString(),
        title: (j['title'] ?? 'Chat').toString(),
        status: (j['status'] ?? 'idle').toString(),
        active: j['active'] == true,
      );
}

class WindowSession {
  const WindowSession({
    required this.windowId,
    required this.deviceId,
    required this.machineName,
    required this.workspaceName,
    required this.busy,
    required this.pendingApprovals,
    required this.pendingQuestions,
    required this.tabs,
    required this.updatedAt,
    required this.readOnly,
    this.workspacePath,
    this.engine,
    this.model,
  });

  final String windowId;
  final String deviceId;
  final String machineName;
  final String workspaceName;
  final String? workspacePath;
  final String? engine;
  final String? model;
  final bool busy;
  final int pendingApprovals;
  final int pendingQuestions;
  final List<ChatTabSummary> tabs;
  final int updatedAt;
  final bool readOnly;

  factory WindowSession.fromJson(Map<String, dynamic> j) => WindowSession(
        windowId: (j['windowId'] ?? '').toString(),
        deviceId: (j['deviceId'] ?? '').toString(),
        machineName: (j['machineName'] ?? 'Desktop').toString(),
        workspaceName: (j['workspaceName'] ?? 'VS Code').toString(),
        workspacePath: j['workspacePath']?.toString(),
        engine: j['engine']?.toString(),
        model: j['model']?.toString(),
        busy: j['busy'] == true,
        pendingApprovals: (j['pendingApprovals'] as num?)?.toInt() ?? 0,
        pendingQuestions: (j['pendingQuestions'] as num?)?.toInt() ?? 0,
        tabs: ((j['tabs'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ChatTabSummary.fromJson)
            .toList(),
        updatedAt: (j['updatedAt'] as num?)?.toInt() ?? 0,
        readOnly: j['readOnly'] == true,
      );
}

class ChatItem {
  const ChatItem({
    required this.kind,
    this.id,
    this.text = '',
    this.title,
    this.tool,
    this.detail,
    this.status,
    this.ok,
  });

  final String kind;
  final String? id;
  final String text;
  final String? title;
  final String? tool;
  final String? detail;
  final String? status;
  final bool? ok;

  ChatItem copyWith({String? text, String? status, bool? ok}) => ChatItem(
        kind: kind,
        id: id,
        text: text ?? this.text,
        title: title,
        tool: tool,
        detail: detail,
        status: status ?? this.status,
        ok: ok ?? this.ok,
      );

  factory ChatItem.fromJson(Map<String, dynamic> j) => ChatItem(
        kind: (j['kind'] ?? 'context').toString(),
        id: j['id']?.toString() ?? j['callId']?.toString(),
        text: (j['text'] ?? j['message'] ?? j['body'] ?? '').toString(),
        title: j['title']?.toString(),
        tool: j['tool']?.toString() ?? j['name']?.toString(),
        detail: j['detail']?.toString() ?? j['summary']?.toString(),
        status: j['status']?.toString(),
        ok: j['ok'] is bool ? j['ok'] as bool : null,
      );
}

class ApprovalCard {
  const ApprovalCard({
    required this.callId,
    required this.tool,
    required this.permission,
    required this.detail,
    required this.preview,
  });

  final String callId;
  final String tool;
  final String permission;
  final String detail;
  final String preview;

  factory ApprovalCard.fromJson(Map<String, dynamic> j) => ApprovalCard(
        callId: (j['callId'] ?? '').toString(),
        tool: (j['tool'] ?? 'tool').toString(),
        permission: (j['permission'] ?? '').toString(),
        detail: (j['detail'] ?? '').toString(),
        preview: (j['preview'] ?? '').toString(),
      );
}

class QuestionEntry {
  const QuestionEntry({required this.question, required this.options});

  final String question;
  final List<String> options;

  factory QuestionEntry.fromJson(Map<String, dynamic> j) => QuestionEntry(
        question: (j['question'] ?? j['text'] ?? '').toString(),
        options: ((j['options'] as List?) ?? const [])
            .map((o) => o is Map ? (o['label'] ?? o['value'] ?? '').toString() : o.toString())
            .where((s) => s.isNotEmpty)
            .toList(),
      );
}

class QuestionCard {
  const QuestionCard({required this.callId, required this.questions});

  final String callId;
  final List<QuestionEntry> questions;

  factory QuestionCard.fromJson(Map<String, dynamic> j) => QuestionCard(
        callId: (j['callId'] ?? '').toString(),
        questions: ((j['questions'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(QuestionEntry.fromJson)
            .toList(),
      );
}

class RelayAlert {
  const RelayAlert({
    required this.id,
    required this.windowId,
    required this.workspaceName,
    required this.kind,
    required this.title,
    required this.body,
    required this.ts,
    this.tabId,
  });

  final String id;
  final String windowId;
  final String workspaceName;
  final String? tabId;
  final String kind;
  final String title;
  final String body;
  final int ts;

  factory RelayAlert.fromJson(Map<String, dynamic> j) => RelayAlert(
        id: (j['id'] ?? '').toString(),
        windowId: (j['windowId'] ?? '').toString(),
        workspaceName: (j['workspaceName'] ?? 'VS Code').toString(),
        tabId: j['tabId']?.toString(),
        kind: (j['kind'] ?? 'info').toString(),
        title: (j['title'] ?? 'task-x').toString(),
        body: (j['body'] ?? '').toString(),
        ts: (j['ts'] as num?)?.toInt() ?? 0,
      );
}

class ModelOption {
  const ModelOption({
    required this.id,
    this.ctx = '',
    this.details = '',
  });

  final String id;
  final String ctx;
  final String details;

  factory ModelOption.fromJson(Map<String, dynamic> j) => ModelOption(
        id: (j['id'] ?? '').toString(),
        ctx: (j['ctx'] ?? '').toString(),
        details: (j['details'] ?? '').toString(),
      );
}

class ModelGroup {
  const ModelGroup({
    required this.kind,
    required this.label,
    required this.models,
    this.loading = false,
  });

  final String kind;
  final String label;
  final List<ModelOption> models;
  final bool loading;

  factory ModelGroup.fromJson(Map<String, dynamic> j) => ModelGroup(
        kind: (j['kind'] ?? '').toString(),
        label: (j['label'] ?? j['kind'] ?? 'Provider').toString(),
        loading: j['loading'] == true,
        models: ((j['models'] as List?) ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ModelOption.fromJson)
            .where((m) => m.id.isNotEmpty)
            .toList(),
      );
}
