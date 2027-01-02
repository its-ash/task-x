import 'package:flutter/material.dart';
import 'package:theme/theme.dart';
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

  void _showAppearanceSheet(BuildContext context) {
    UiSheet.show<void>(
      context,
      title: 'Appearance',
      subtitle: 'Dark mode is active by default.',
      child: const Padding(
        padding: EdgeInsets.only(bottom: UiSpace.md),
        child: UiAppearanceSection(),
      ),
    );
  }

  void _showAlertsSheet(BuildContext context) {
    UiSheet.show<void>(
      context,
      title: 'Notifications',
      scrollable: false,
      child: Builder(
        builder: (ctx) {
          final alerts = controller.alerts;
          if (alerts.isEmpty) {
            return const Padding(
              padding: EdgeInsets.symmetric(vertical: UiSpace.xl),
              child: UiEmptyState(
                title: 'No alerts yet',
                message: 'Approvals, questions, and task completions appear here.',
                icon: Icons.notifications_none_rounded,
                compact: true,
              ),
            );
          }
          return SizedBox(
            height: 360,
            child: ListView.separated(
              itemCount: alerts.length,
              separatorBuilder: (_, _) => const UiDivider(),
              itemBuilder: (_, i) {
                final a = alerts[i];
                final status = a.kind == 'approval'
                    ? UiStatus.warning
                    : a.kind == 'question'
                        ? UiStatus.info
                        : a.kind == 'error'
                            ? UiStatus.danger
                            : UiStatus.success;
                final icon = a.kind == 'approval'
                    ? Icons.shield_outlined
                    : a.kind == 'question'
                        ? Icons.help_outline_rounded
                        : a.kind == 'error'
                            ? Icons.error_outline_rounded
                            : Icons.check_circle_outline_rounded;
                return UiListTile(
                  '${a.workspaceName} · ${a.title}',
                  subtitle: a.body,
                  icon: icon,
                  iconStatus: status,
                  chevron: true,
                  onTap: () {
                    Navigator.of(ctx).pop();
                    final match = controller.sessions.where((s) => s.windowId == a.windowId).firstOrNull;
                    if (match != null) _openSession(context, match, tabId: a.tabId);
                  },
                );
              },
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final sessions = controller.connected ? controller.sessions : <WindowSession>[];
    final runningAny = sessions.any((s) => s.busy && !s.readOnly);
    final onlineNames = sessions.map((s) => s.workspaceName).toSet();
    final offlineCached = controller.cachedWorkspaces.keys.where((k) => !onlineNames.contains(k)).toList();

    return UiScaffold(
      scrollable: true,
      onRefresh: () async => controller.refreshSessions(),
      appBar: UiAppBar(
        titleWidget: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            ClipRRect(
              borderRadius: UiRadius.all(7),
              child: Image.asset('assets/logo.png', width: 26, height: 26),
            ),
            const UiGap(UiSpace.sm),
            Text('Cortex', style: context.text.titleLarge),
            const UiGap(UiSpace.sm),
            UiStatusPill(
              controller.connected ? 'Online' : 'Syncing',
              status: controller.connected ? UiStatus.success : UiStatus.warning,
              pulse: controller.connected,
            ),
          ],
        ),
        actions: [
          if (runningAny)
            UiIconButton(
              Icons.stop_circle_outlined,
              tooltip: 'Stop tasks in controllable windows',
              status: UiStatus.danger,
              onPressed: () async {
                final ok = await UiDialog.confirm(
                  context,
                  title: 'Stop all tasks?',
                  message: 'Cancel tasks in all connected windows with full control?',
                  confirmLabel: 'Stop All',
                  destructive: true,
                );
                if (ok) controller.cancelAllWindows();
              },
            ),
          UiIconButton(
            Icons.notifications_outlined,
            tooltip: 'Notifications',
            badge: controller.alerts.isEmpty ? null : controller.alerts.length,
            onPressed: () => _showAlertsSheet(context),
          ),
          UiMenuButton<String>(
            items: [
              const UiMenuItem('refresh', 'Reconnect / Refresh', icon: Icons.sync_rounded),
              const UiMenuItem('appearance', 'Appearance', icon: Icons.palette_outlined),
              UiMenuItem(
                'bio',
                'Biometric Lock: ${controller.biometricLock ? 'ON' : 'OFF'}',
                icon: Icons.fingerprint_rounded,
              ),
              const UiMenuItem.divider(),
              const UiMenuItem('unpair', 'Unpair device', icon: Icons.link_off_rounded, destructive: true),
            ],
            onSelected: (v) async {
              if (v == 'refresh') controller.refreshSessions();
              if (v == 'appearance') _showAppearanceSheet(context);
              if (v == 'bio') await controller.setBiometricLock(!controller.biometricLock);
              if (v == 'unpair') await controller.unpair();
            },
          ),
        ],
      ),
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (sessions.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: UiSpace.xxl),
              child: UiEmptyState(
                title: controller.connected ? 'Waiting for VS Code sessions' : 'Connecting to relay…',
                message: 'Open any VS Code window with Cortex installed and it appears here live.',
                icon: Icons.terminal_rounded,
              ),
            )
          else
            for (final machine in sessions.map((s) => s.deviceId).toSet()) ...[
              _MachineOverview(windows: sessions.where((s) => s.deviceId == machine).toList()),
              for (final s in sessions.where((s) => s.deviceId == machine)) ...[
                _SessionCard(session: s, onTap: () => _openSession(context, s)),
                const UiGap(UiSpace.sm),
              ],
              const UiGap(UiSpace.md),
            ],
          if (offlineCached.isNotEmpty) ...[
            const UiGap(UiSpace.md),
            UiListGroup(
              header: 'Offline cache (read-only)',
              children: [
                for (final name in offlineCached)
                  UiListTile(
                    '~/$name',
                    subtitle: 'Cached snapshot',
                    icon: Icons.history_rounded,
                    iconStatus: UiStatus.neutral,
                    chevron: true,
                    onTap: () => _openCached(context, name),
                  ),
              ],
            ),
          ],
        ],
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
    final colors = context.colors;
    final s = session;
    final needsAttention = s.pendingApprovals > 0 || s.pendingQuestions > 0;
    final status = needsAttention
        ? UiStatus.warning
        : s.busy
            ? UiStatus.info
            : UiStatus.success;
    final statusText = needsAttention
        ? (s.pendingApprovals > 0 ? 'Approval' : 'Question')
        : s.busy
            ? 'Running'
            : 'Idle';
    return UiCard(
      onTap: onTap,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text('~/', style: UiTypography.mono(fontSize: 15, fontWeight: FontWeight.w600, color: colors.accent)),
              Expanded(
                child: Text(
                  s.workspaceName,
                  style: context.text.titleMedium,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              const UiGap(UiSpace.sm),
              UiStatusPill(statusText, status: status, pulse: s.busy),
            ],
          ),
          const UiGap(UiSpace.sm),
          Text(
            '${s.machineName}  ·  ${s.tabs.length} tab${s.tabs.length == 1 ? '' : 's'}${s.model != null && s.model!.isNotEmpty ? '  ·  ${s.model}' : ''}${s.readOnly ? '  ·  RO' : ''}',
            style: UiTypography.mono(fontSize: 12, color: colors.textMuted),
            overflow: TextOverflow.ellipsis,
          ),
          if (s.daily case final daily? when daily['runs'] is num && (daily['runs'] as num) > 0) ...[
            const UiGap(UiSpace.xs),
            Text(
              "Today · ${daily['input']} in · ${daily['output']} out · ${daily['cached']} cached · ${daily['cost'] is num ? '\$${(daily['cost'] as num).toStringAsFixed(3)}' : '—'} est.",
              style: context.text.bodySmall?.copyWith(color: colors.textMuted),
            ),
          ],
        ],
      ),
    );
  }
}

class _MachineOverview extends StatelessWidget {
  const _MachineOverview({required this.windows});
  final List<WindowSession> windows;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final tabs = windows.expand((w) => w.tabs);
    int sum(int Function(WindowSession) metric) => windows.fold(0, (a, w) => a + metric(w));
    final metrics = {
      'VS Code': windows.where((w) => !w.windowId.startsWith('review_')).length,
      'Queued': tabs.where((t) => t.status == 'queued').length,
      'Running': tabs.where((t) => t.status == 'running').length,
      'Subagents': windows.any((w) => w.subagents == null) ? '—' : sum((w) => w.subagents!),
      'Sleeping': tabs.where((t) => t.status == 'sleeping').length,
      'Approvals': sum((w) => w.pendingApprovals),
      'Questions': sum((w) => w.pendingQuestions),
      'Commands': sum((w) => w.processes),
      'Tokens': sum((w) => w.tokens),
    };
    final limitBars = <({String label, double used, String meta})>[];
    final seen = <String>{};
    for (final group in windows.expand((w) => w.limits)) {
      final limit = group['limit'];
      if (limit is! Map) continue;
      for (final key in ['fiveHour', 'weekly']) {
        final bar = limit[key];
        if (bar is Map && bar['remainingPct'] is num) {
          final title = "${group['label']} · ${bar['label']}";
          if (!seen.add(title)) continue;
          final rem = (bar['remainingPct'] as num).clamp(0, 100);
          final reset = (bar['reset']?.toString() ?? '').trim();
          limitBars.add((
            label: title,
            used: (100 - rem) / 100.0,
            meta: '$rem% left${reset.isNotEmpty ? ' · resets in $reset' : ''}',
          ));
        }
      }
    }
    return Padding(
      padding: const EdgeInsets.only(bottom: UiSpace.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          UiSectionHeader(windows.first.machineName),
          const UiGap(UiSpace.sm),
          Wrap(
            spacing: UiSpace.sm,
            runSpacing: UiSpace.sm,
            children: [
              for (final metric in metrics.entries)
                UiTag('${metric.key}  ${metric.value}', status: UiStatus.neutral),
            ],
          ),
          if (limitBars.isNotEmpty) ...[
            const UiGap(UiSpace.md),
            UiCard(
              variant: UiCardVariant.filled,
              padding: const EdgeInsets.all(UiSpace.md),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('Provider limits', style: context.text.labelLarge?.copyWith(color: colors.text)),
                  const UiGap(UiSpace.sm),
                  for (var i = 0; i < limitBars.length; i++) ...[
                    if (i > 0) const UiGap(UiSpace.sm),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Flexible(child: Text(limitBars[i].label, style: context.text.bodySmall?.copyWith(color: colors.text))),
                        Text(limitBars[i].meta, style: UiTypography.mono(fontSize: 11, color: colors.textMuted)),
                      ],
                    ),
                    const UiGap(UiSpace.xs),
                    UiProgressBar(
                      limitBars[i].used,
                      height: 6,
                      status: limitBars[i].used >= 0.9
                          ? UiStatus.danger
                          : limitBars[i].used >= 0.75
                              ? UiStatus.warning
                              : UiStatus.accent,
                    ),
                  ],
                ],
              ),
            ),
          ],
        ],
      ),
    );
  }
}
