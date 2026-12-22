import 'package:flutter/material.dart';
import '../main.dart';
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

  Future<void> _openCached(BuildContext context, String workspaceName) async {
    final ok = await controller.openCachedWorkspace(workspaceName);
    if (!ok || !context.mounted) return;
    final stub = WindowSession(
      windowId: 'cached:$workspaceName',
      deviceId: '',
      machineName: 'Offline Cache',
      workspaceName: workspaceName,
      busy: false,
      pendingApprovals: 0,
      pendingQuestions: 0,
      tabs: const [],
      updatedAt: 0,
      readOnly: true,
    );
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => WorkspaceScreen(controller: controller, initialSession: stub),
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
            child: Center(
              child: Text('no alerts yet', style: TextStyle(fontFamily: 'monospace', color: TermColors.muted)),
            ),
          );
        }
        return ListView.separated(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
          itemCount: alerts.length,
          separatorBuilder: (_, __) => const Divider(height: 1),
          itemBuilder: (_, i) {
            final a = alerts[i];
            final color = a.kind == 'approval'
                ? TermColors.amber
                : a.kind == 'question'
                    ? TermColors.cyan
                    : a.kind == 'error'
                        ? TermColors.red
                        : TermColors.green;
            return ListTile(
              contentPadding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
              leading: Icon(
                a.kind == 'approval'
                    ? Icons.shield_outlined
                    : a.kind == 'question'
                        ? Icons.help_outline
                        : a.kind == 'error'
                            ? Icons.error_outline
                            : Icons.check_circle_outline,
                color: color,
              ),
              title: Text('${a.workspaceName} · ${a.title}', style: const TextStyle(fontFamily: 'monospace', fontSize: 13.5)),
              subtitle: Text(a.body, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: TermColors.muted, fontSize: 13)),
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
    final sessions = controller.sessions;
    final runningAny = sessions.any((s) => s.busy);
    final onlineNames = sessions.map((s) => s.workspaceName).toSet();
    final offlineCached = controller.cachedWorkspaces.keys.where((k) => !onlineNames.contains(k)).toList();

    return Scaffold(
      backgroundColor: TermColors.bg,
      appBar: AppBar(
        title: Row(
          children: [
            ClipRRect(
              borderRadius: BorderRadius.circular(7),
              child: Image.asset('assets/logo.png', width: 26, height: 26),
            ),
            const SizedBox(width: 10),
            const Text('task-x', style: TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w700, fontSize: 17)),
            const SizedBox(width: 8),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
              decoration: BoxDecoration(
                color: (controller.connected ? TermColors.green : TermColors.amber).withValues(alpha: 0.14),
                borderRadius: BorderRadius.circular(6),
                border: Border.all(color: (controller.connected ? TermColors.green : TermColors.amber).withValues(alpha: 0.4)),
              ),
              child: Text(
                controller.connected ? 'ONLINE' : 'SYNC',
                style: TextStyle(
                  fontFamily: 'monospace',
                  fontSize: 10,
                  fontWeight: FontWeight.w700,
                  color: controller.connected ? TermColors.green : TermColors.amber,
                ),
              ),
            ),
          ],
        ),
        actions: [
          if (runningAny)
            IconButton(
              tooltip: 'Stop all running tasks',
              icon: const Icon(Icons.stop_circle_outlined, color: TermColors.red),
              onPressed: () async {
                final ok = await showDialog<bool>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Stop all tasks?', style: TextStyle(fontFamily: 'monospace', fontSize: 16)),
                    content: const Text('Cancel running tasks across all connected VS Code windows?'),
                    actions: [
                      TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
                      FilledButton(
                        style: FilledButton.styleFrom(backgroundColor: TermColors.red, foregroundColor: Colors.white),
                        onPressed: () => Navigator.pop(ctx, true),
                        child: const Text('Stop All'),
                      ),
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
              backgroundColor: TermColors.green,
              textColor: const Color(0xFF041208),
              label: Text('${controller.alerts.length}'),
              child: const Icon(Icons.notifications_outlined),
            ),
            onPressed: () => _showAlertsSheet(context),
          ),
          PopupMenuButton<String>(
            onSelected: (v) async {
              if (v == 'refresh') controller.refreshSessions();
              if (v == 'bio') await controller.setBiometricLock(!controller.biometricLock);
              if (v == 'unpair') await controller.unpair();
            },
            itemBuilder: (_) => [
              const PopupMenuItem(value: 'refresh', child: Text('Reconnect / Refresh', style: TextStyle(fontFamily: 'monospace', fontSize: 13))),
              PopupMenuItem(
                value: 'bio',
                child: Text(
                  'Biometric Lock: ${controller.biometricLock ? 'ON' : 'OFF'}',
                  style: TextStyle(fontFamily: 'monospace', fontSize: 13, color: controller.biometricLock ? TermColors.green : TermColors.fg),
                ),
              ),
              const PopupMenuItem(value: 'unpair', child: Text('Unpair device', style: TextStyle(fontFamily: 'monospace', fontSize: 13, color: TermColors.red))),
            ],
          ),
        ],
      ),
      body: RefreshIndicator(
        color: TermColors.green,
        backgroundColor: TermColors.card,
        onRefresh: () async => controller.refreshSessions(),
        child: ListView(
          padding: const EdgeInsets.all(14),
          children: [
            if (sessions.isEmpty) ...[
              const SizedBox(height: 64),
              const Icon(Icons.terminal_rounded, size: 48, color: TermColors.muted),
              const SizedBox(height: 16),
              Text(
                controller.connected ? r'$ waiting for vs_code sessions…' : r'$ connecting…',
                textAlign: TextAlign.center,
                style: const TextStyle(fontFamily: 'monospace', fontSize: 15, color: TermColors.fg),
              ),
              const SizedBox(height: 8),
              const Text(
                'Open any VS Code window with task-x installed and it appears here live.',
                textAlign: TextAlign.center,
                style: TextStyle(color: TermColors.muted, fontSize: 13.5),
              ),
              const SizedBox(height: 32),
            ] else ...[
              for (final s in sessions) ...[
                _SessionCard(session: s, onTap: () => _openSession(context, s)),
                const SizedBox(height: 10),
              ],
            ],
            if (offlineCached.isNotEmpty) ...[
              const Padding(
                padding: EdgeInsets.only(top: 12, bottom: 8, left: 4),
                child: Text('OFFLINE CACHE (READ-ONLY)', style: TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted)),
              ),
              for (final name in offlineCached) ...[
                Card(
                  clipBehavior: Clip.antiAlias,
                  child: ListTile(
                    dense: true,
                    leading: const Icon(Icons.history_rounded, size: 18, color: TermColors.muted),
                    title: Text('~/$name', style: const TextStyle(fontFamily: 'monospace', fontSize: 14, color: TermColors.fg)),
                    subtitle: const Text('cached snapshot', style: TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: TermColors.muted)),
                    trailing: const Icon(Icons.chevron_right_rounded, color: TermColors.muted),
                    onTap: () => _openCached(context, name),
                  ),
                ),
                const SizedBox(height: 8),
              ],
            ],
          ],
        ),
      ),
    );
  }
}

class _SessionCard extends StatelessWidget {
  const _SessionCard({required this.session, required this.onTap});
  final WindowSession session;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final s = session;
    final needsAttention = s.pendingApprovals > 0 || s.pendingQuestions > 0;
    final statusColor = needsAttention
        ? TermColors.amber
        : s.busy
            ? TermColors.cyan
            : TermColors.green;
    final statusText = needsAttention
        ? (s.pendingApprovals > 0 ? 'APPROVAL' : 'QUESTION')
        : s.busy
            ? 'RUNNING'
            : 'IDLE';
    return Card(
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Text('~/', style: TextStyle(fontFamily: 'monospace', color: TermColors.green, fontWeight: FontWeight.w700, fontSize: 15)),
                  Expanded(
                    child: Text(
                      s.workspaceName,
                      style: const TextStyle(fontFamily: 'monospace', fontSize: 15.5, fontWeight: FontWeight.w700, color: TermColors.fg),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  const SizedBox(width: 8),
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                    decoration: BoxDecoration(
                      color: statusColor.withValues(alpha: 0.14),
                      borderRadius: BorderRadius.circular(6),
                      border: Border.all(color: statusColor.withValues(alpha: 0.45)),
                    ),
                    child: Text(
                      statusText,
                      style: TextStyle(fontFamily: 'monospace', color: statusColor, fontSize: 11, fontWeight: FontWeight.w700),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                '${s.machineName}  ·  ${s.tabs.length} tab${s.tabs.length == 1 ? '' : 's'}${s.model != null && s.model!.isNotEmpty ? '  ·  ${s.model}' : ''}${s.readOnly ? '  ·  RO' : ''}',
                style: const TextStyle(fontFamily: 'monospace', color: TermColors.muted, fontSize: 12),
                overflow: TextOverflow.ellipsis,
              ),
            ],
          ),
        ),
      ),
    );
  }
}
