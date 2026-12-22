import 'package:flutter/material.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';
import 'workspace_screen.dart';

class SessionsScreen extends StatelessWidget {
  const SessionsScreen({super.key, required this.controller});
  final RelayController controller;

  void _openSession(BuildContext context, WindowSession session, {String? tabId}) {
    controller.subscribeWindow(session.windowId, tabId: tabId);
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => WorkspaceScreen(controller: controller, initialSession: session),
      ),
    );
  }

  void _showAlertsSheet(BuildContext context) {
    showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      builder: (ctx) {
        final alerts = controller.alerts;
        if (alerts.isEmpty) {
          return const Padding(
            padding: EdgeInsets.all(32),
            child: Center(child: Text('No notifications yet.')),
          );
        }
        return ListView.separated(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
          itemCount: alerts.length,
          separatorBuilder: (_, __) => const Divider(height: 1),
          itemBuilder: (_, i) {
            final a = alerts[i];
            return ListTile(
              leading: Icon(
                a.kind == 'approval'
                    ? Icons.shield_outlined
                    : a.kind == 'question'
                        ? Icons.help_outline
                        : a.kind == 'error'
                            ? Icons.error_outline
                            : Icons.check_circle_outline,
              ),
              title: Text('${a.workspaceName} · ${a.title}'),
              subtitle: Text(a.body, maxLines: 2, overflow: TextOverflow.ellipsis),
              onTap: () {
                Navigator.of(ctx).pop();
                final match = controller.sessions.where((s) => s.windowId == a.windowId).firstOrNull;
                if (match != null) _openSession(context, match, tabId: a.tabId);
              },
            );
          },
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final sessions = controller.sessions;
    final runningAny = sessions.any((s) => s.busy);

    return Scaffold(
      appBar: AppBar(
        title: Row(
          children: [
            ClipRRect(
              borderRadius: BorderRadius.circular(7),
              child: Image.asset('assets/logo.png', width: 26, height: 26),
            ),
            const SizedBox(width: 10),
            const Text('task-x'),
            const SizedBox(width: 8),
            Container(
              width: 9,
              height: 9,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: controller.connected ? Colors.greenAccent.shade400 : Colors.orange,
              ),
            ),
          ],
        ),
        actions: [
          if (runningAny)
            IconButton(
              tooltip: 'Stop all running tasks',
              icon: const Icon(Icons.stop_circle_outlined, color: Colors.redAccent),
              onPressed: () async {
                final ok = await showDialog<bool>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Stop all tasks?'),
                    content: const Text('Cancel running tasks across all connected VS Code windows?'),
                    actions: [
                      TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
                      FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Stop All')),
                    ],
                  ),
                );
                if (ok == true) controller.cancelAllWindows();
              },
            ),
          IconButton(
            tooltip: 'Notifications',
            icon: Badge(
              isLabelVisible: controller.alerts.isNotEmpty,
              label: Text('${controller.alerts.length}'),
              child: const Icon(Icons.notifications_outlined),
            ),
            onPressed: () => _showAlertsSheet(context),
          ),
          PopupMenuButton<String>(
            onSelected: (v) async {
              if (v == 'refresh') controller.refreshSessions();
              if (v == 'unpair') await controller.unpair();
            },
            itemBuilder: (_) => const [
              PopupMenuItem(value: 'refresh', child: Text('Reconnect / Refresh')),
              PopupMenuItem(value: 'unpair', child: Text('Unpair this phone')),
            ],
          ),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: () async => controller.refreshSessions(),
        child: sessions.isEmpty
            ? ListView(
                padding: const EdgeInsets.all(32),
                children: [
                  const SizedBox(height: 80),
                  Icon(Icons.laptop_mac_rounded, size: 56, color: cs.onSurfaceVariant),
                  const SizedBox(height: 16),
                  Text(
                    controller.connected ? 'No VS Code windows online' : 'Connecting to relay…',
                    textAlign: TextAlign.center,
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  Text(
                    'Open any VS Code window with task-x installed and it will appear here automatically.',
                    textAlign: TextAlign.center,
                    style: TextStyle(color: cs.onSurfaceVariant),
                  ),
                ],
              )
            : ListView.separated(
                padding: const EdgeInsets.all(16),
                itemCount: sessions.length,
                separatorBuilder: (_, __) => const SizedBox(height: 10),
                itemBuilder: (_, i) {
                  final s = sessions[i];
                  final needsAttention = s.pendingApprovals > 0 || s.pendingQuestions > 0;
                  final statusColor = needsAttention
                      ? Colors.amber
                      : s.busy
                          ? Colors.lightBlueAccent
                          : Colors.greenAccent.shade400;
                  final statusText = needsAttention
                      ? (s.pendingApprovals > 0 ? 'Needs Approval' : 'Question')
                      : s.busy
                          ? 'Running'
                          : 'Idle';
                  return Card(
                    clipBehavior: Clip.antiAlias,
                    child: InkWell(
                      onTap: () => _openSession(context, s),
                      child: Padding(
                        padding: const EdgeInsets.all(16),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    s.workspaceName,
                                    style: Theme.of(context).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                                Container(
                                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                                  decoration: BoxDecoration(
                                    color: statusColor.withValues(alpha: 0.16),
                                    borderRadius: BorderRadius.circular(99),
                                  ),
                                  child: Text(statusText, style: TextStyle(color: statusColor, fontSize: 12, fontWeight: FontWeight.w600)),
                                ),
                              ],
                            ),
                            const SizedBox(height: 6),
                            Text(
                              '${s.machineName} · ${s.tabs.length} tab${s.tabs.length == 1 ? '' : 's'}${s.model != null && s.model!.isNotEmpty ? ' · ${s.model}' : ''}${s.readOnly ? ' · Read-only' : ''}',
                              style: TextStyle(color: cs.onSurfaceVariant, fontSize: 13),
                              overflow: TextOverflow.ellipsis,
                            ),
                          ],
                        ),
                      ),
                    ),
                  );
                },
              ),
      ),
    );
  }
}
