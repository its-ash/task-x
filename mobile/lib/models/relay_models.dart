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

class ProviderLimitBar {
  const ProviderLimitBar({
    required this.providerLabel,
    required this.windowLabel,
    required this.remainingPct,
    required this.reset,
    required this.isPrimaryWindow,
  });

  final String providerLabel;
  final String windowLabel;
  final int remainingPct;
  final String reset;
  final bool isPrimaryWindow;

  double get remainingFraction => (remainingPct.clamp(0, 100)) / 100.0;

  String get fullLabel => '$providerLabel · $windowLabel';

  String get shortLabel {
    final shortProv = providerLabel
        .replaceAll(' CLI', '')
        .replaceAll(' Code', '')
        .replaceAll('Antigravity', 'Gemini')
        .trim();
    final shortWin = windowLabel
        .replaceAll('5-hour', '5h')
        .replaceAll('5 hour', '5h')
        .replaceAll('7-day', '7d')
        .replaceAll('Weekly', '7d')
        .replaceAll('weekly', '7d')
        .trim();
    return shortWin.isEmpty ? shortProv : '$shortProv · $shortWin';
  }

  String get metaLabel =>
      reset.isNotEmpty ? '$remainingPct% left · $reset' : '$remainingPct% left';
}

/// Extracts deduplicated remaining quota bars across all connected desktop sessions,
/// ordered with primary 5-hour windows first for quick scanning and home-widget display.
List<ProviderLimitBar> extractRemainingLimits(List<WindowSession> sessions) {
  final bars = <ProviderLimitBar>[];
  final seen = <String>{};
  for (final group in sessions.expand((w) => w.limits)) {
    final limit = group['limit'];
    if (limit is! Map) continue;
    final provider = (group['label'] ?? 'Provider').toString().trim();
    for (final key in ['fiveHour', 'weekly']) {
      final bar = limit[key];
      if (bar is Map && bar['remainingPct'] is num) {
        final window = (bar['label'] ?? (key == 'fiveHour' ? '5h' : 'Weekly')).toString().trim();
        final dedupKey = '$provider::$window';
        if (!seen.add(dedupKey)) continue;
        final rem = (bar['remainingPct'] as num).round().clamp(0, 100);
        final reset = (bar['reset']?.toString() ?? '').trim();
        bars.add(
          ProviderLimitBar(
            providerLabel: provider,
            windowLabel: window,
            remainingPct: rem,
            reset: reset,
            isPrimaryWindow: key == 'fiveHour',
          ),
        );
      }
    }
  }
  bars.sort((a, b) {
    if (a.isPrimaryWindow != b.isPrimaryWindow) {
      return a.isPrimaryWindow ? -1 : 1;
    }
    return a.providerLabel.compareTo(b.providerLabel);
  });
  return bars;
}

/// Extracts remaining quota bars from a snapshot/models `usageLimits` map
/// (`{ agy: { fiveHour, weekly }, claude: ..., codex: ..., grok: ... }`).
List<ProviderLimitBar> extractLimitsFromMap(Map<String, dynamic> usageLimits) {
  const labels = {
    'agy': 'Antigravity',
    'antigravity': 'Antigravity',
    'claude': 'Claude Code',
    'claudeCode': 'Claude Code',
    'codex': 'Codex CLI',
    'grok': 'Grok CLI',
  };
  final bars = <ProviderLimitBar>[];
  final seen = <String>{};
  for (final entry in usageLimits.entries) {
    final limit = entry.value;
    if (limit is! Map) continue;
    final provider = labels[entry.key] ?? entry.key;
    for (final key in ['fiveHour', 'weekly']) {
      final bar = limit[key];
      if (bar is Map && bar['remainingPct'] is num) {
        final window = (bar['label'] ?? (key == 'fiveHour' ? '5h' : 'Weekly')).toString().trim();
        final dedupKey = '$provider::$window';
        if (!seen.add(dedupKey)) continue;
        final rem = (bar['remainingPct'] as num).round().clamp(0, 100);
        final reset = (bar['reset']?.toString() ?? '').trim();
        bars.add(
          ProviderLimitBar(
            providerLabel: provider,
            windowLabel: window,
            remainingPct: rem,
            reset: reset,
            isPrimaryWindow: key == 'fiveHour',
          ),
        );
      }
    }
  }
  bars.sort((a, b) {
    if (a.isPrimaryWindow != b.isPrimaryWindow) {
      return a.isPrimaryWindow ? -1 : 1;
    }
    return a.providerLabel.compareTo(b.providerLabel);
  });
  return bars;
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
    this.daily,
    this.subagents,
    this.processes = 0,
    this.tokens = 0,
    this.limits = const [],
    this.workspacePath,
    this.engine,
    this.model,
    this.lastPrompt,
    this.lastResponse,
    this.activeTool,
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
  final Map<String, dynamic>? daily;
  final int? subagents;
  final int processes;
  final int tokens;
  final List<Map<String, dynamic>> limits;
  final String? lastPrompt;
  final String? lastResponse;
  final String? activeTool;

  bool get needsAttention => pendingApprovals > 0 || pendingQuestions > 0;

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
        daily: j['daily'] is Map<String, dynamic> ? j['daily'] as Map<String, dynamic> : null,
        subagents: (j['runningSubagents'] as num?)?.toInt(),
        processes: (j['runningProcs'] as num?)?.toInt() ?? 0,
        tokens: (j['tokens'] as num?)?.toInt() ?? 0,
        limits: (j['usageLimits'] as List? ?? []).whereType<Map<String, dynamic>>().toList(),
        lastPrompt: j['lastPrompt']?.toString(),
        lastResponse: j['lastResponse']?.toString(),
        activeTool: j['activeTool']?.toString(),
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
    this.taskId,
    this.role,
    this.agent,
    this.steps = const [],
    this.stats = const [],
    this.added = 0,
    this.removed = 0,
  });

  final String kind;
  final String? id;
  final String text;
  final String? title;
  final String? tool;
  final String? detail;
  final String? status;
  final bool? ok;
  final String? taskId;
  final String? role;
  final String? agent;
  final List<String> steps;
  final List<String> stats;
  final int added;
  final int removed;

  bool get isRunningTool => kind == 'tool' && ok == null && status != 'done';

  ChatItem copyWith({String? text, String? status, bool? ok}) => ChatItem(
        kind: kind,
        id: id,
        text: text ?? this.text,
        title: title,
        tool: tool,
        detail: detail,
        status: status ?? this.status,
        ok: ok ?? this.ok,
        taskId: taskId,
        role: role,
        agent: agent,
        steps: steps,
        stats: stats,
        added: added,
        removed: removed,
      );

  Map<String, dynamic> toJson() => {
        'kind': kind,
        if (id != null) 'id': id,
        'text': text,
        if (title != null) 'title': title,
        if (tool != null) 'tool': tool,
        if (detail != null) 'detail': detail,
        if (status != null) 'status': status,
        if (ok != null) 'ok': ok,
        if (taskId != null) 'taskId': taskId,
        if (role != null) 'role': role,
        if (agent != null) 'agent': agent,
        if (steps.isNotEmpty) 'steps': steps,
        if (stats.isNotEmpty) 'stats': stats,
        if (added != 0) 'added': added,
        if (removed != 0) 'removed': removed,
      };

  factory ChatItem.fromJson(Map<String, dynamic> j) => ChatItem(
        kind: (j['kind'] ?? 'context').toString(),
        id: j['id']?.toString() ?? j['callId']?.toString(),
        text: (j['text'] ?? j['message'] ?? j['body'] ?? '').toString(),
        title: j['title']?.toString(),
        tool: j['tool']?.toString() ?? j['name']?.toString(),
        detail: j['path']?.toString() ?? j['detail']?.toString() ?? j['summary']?.toString(),
        status: j['status']?.toString(),
        ok: j['ok'] is bool ? j['ok'] as bool : null,
        taskId: j['taskId']?.toString(),
        role: j['role']?.toString(),
        agent: j['agent']?.toString(),
        steps: ((j['steps'] as List?) ?? const [])
            .map((s) => s is Map ? '${s['tool'] ?? ''} ${s['detail'] ?? ''}'.trim() : s.toString())
            .where((s) => s.isNotEmpty)
            .toList(),
        stats: ((j['stats'] as List?) ?? const []).map((s) => s.toString()).where((s) => s.isNotEmpty).toList(),
        added: (j['added'] as num?)?.toInt() ?? 0,
        removed: (j['removed'] as num?)?.toInt() ?? 0,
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
        title: (j['title'] ?? 'Cortex').toString(),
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

class ChangedFile {
  const ChangedFile({
    required this.path,
    this.added = 0,
    this.removed = 0,
    this.status = 'modified',
  });

  final String path;
  final int added;
  final int removed;
  final String status;

  factory ChangedFile.fromJson(Map<String, dynamic> j) => ChangedFile(
        path: (j['path'] ?? '').toString(),
        added: (j['added'] as num?)?.toInt() ?? 0,
        removed: (j['removed'] as num?)?.toInt() ?? 0,
        status: (j['status'] ?? (j['deleted'] == true ? 'deleted' : 'modified')).toString(),
      );
}

class ProcEntry {
  const ProcEntry({
    required this.id,
    required this.command,
    required this.status,
    this.pid = 0,
    this.cwd = '',
    this.exitCode,
  });

  final String id;
  final String command;
  final String status;
  final int pid;
  final String cwd;
  final int? exitCode;

  factory ProcEntry.fromJson(Map<String, dynamic> j) => ProcEntry(
        id: (j['id'] ?? '').toString(),
        command: (j['command'] ?? '').toString(),
        status: (j['status'] ?? 'exited').toString(),
        pid: (j['pid'] as num?)?.toInt() ?? 0,
        cwd: (j['cwd'] ?? '').toString(),
        exitCode: (j['exitCode'] as num?)?.toInt(),
      );
}

class PortEntry {
  const PortEntry({
    required this.pid,
    required this.port,
    required this.process,
    this.address = '',
  });

  final int pid;
  final int port;
  final String process;
  final String address;

  factory PortEntry.fromJson(Map<String, dynamic> j) => PortEntry(
        pid: (j['pid'] as num?)?.toInt() ?? 0,
        port: (j['port'] as num?)?.toInt() ?? 0,
        process: (j['process'] ?? j['command'] ?? 'server').toString(),
        address: (j['address'] ?? '').toString(),
      );
}

class AgentOption {
  const AgentOption({required this.name, this.description = ''});
  final String name;
  final String description;

  factory AgentOption.fromJson(Map<String, dynamic> j) => AgentOption(
        name: (j['name'] ?? '').toString(),
        description: (j['description'] ?? '').toString(),
      );
}

class SkillOption {
  const SkillOption({required this.name, this.description = ''});
  final String name;
  final String description;

  factory SkillOption.fromJson(Map<String, dynamic> j) => SkillOption(
        name: (j['name'] ?? '').toString(),
        description: (j['description'] ?? '').toString(),
      );
}

class AttachedImage {
  const AttachedImage({required this.mediaType, required this.data, required this.name});
  final String mediaType;
  final String data;
  final String name;

  Map<String, dynamic> toJson() => {'mediaType': mediaType, 'data': data};
}
