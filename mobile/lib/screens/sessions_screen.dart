import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:theme/theme.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';
import '../services/update_service.dart';
import '../services/widget_service.dart';
import '../widgets/update_sheet.dart';
import 'workspace_screen.dart';

class SessionsScreen extends StatefulWidget {
  const SessionsScreen({super.key, required this.controller});
  final RelayController controller;

  @override
  State<SessionsScreen> createState() => _SessionsScreenState();
}

class _SessionsScreenState extends State<SessionsScreen> {
  bool _canPinWidget = false;
  bool _widgetBannerDismissed = false;
  bool _updateSheetOpen = false;

  RelayController get controller => widget.controller;
  UpdateService get updater => UpdateService.instance;

  @override
  void initState() {
    super.initState();
    controller.addListener(_onControllerChanged);
    updater.addListener(_onUpdaterChanged);
    _checkWidgetSupport();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _consumeWidgetLaunch();
      _autoCheckForUpdates();
    });
  }

  @override
  void dispose() {
    controller.removeListener(_onControllerChanged);
    updater.removeListener(_onUpdaterChanged);
    super.dispose();
  }

  Future<void> _autoCheckForUpdates() async {
    await updater.checkForUpdate(serverUrl: controller.auth?.serverUrl);
    _maybePromptUpdate();
  }

  void _onUpdaterChanged() {
    if (!mounted) return;
    setState(() {});
    _maybePromptUpdate();
  }

  void _maybePromptUpdate() {
    if (!mounted || _updateSheetOpen || !updater.shouldAutoPrompt) return;
    if (ModalRoute.of(context)?.isCurrent != true) return;
    _updateSheetOpen = true;
    showUpdateSheet(context, updater).whenComplete(() {
      _updateSheetOpen = false;
    });
  }

  Future<void> _toggleAutoUpdate() async {
    await updater.setAutoCheck(!updater.autoCheck);
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          updater.autoCheck ? 'Automatic update checks enabled.' : 'Automatic update checks paused.',
        ),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  Future<void> _manualCheckForUpdates() async {
    HapticFeedback.lightImpact();
    final found = await updater.checkForUpdate(serverUrl: controller.auth?.serverUrl, manual: true);
    if (!mounted) return;
    if (found != null) {
      _updateSheetOpen = true;
      await showUpdateSheet(context, updater);
      _updateSheetOpen = false;
      return;
    }
    final err = updater.errorMessage;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(err ?? 'Cortex ${updater.currentVersion.display} is up to date.'),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  Future<void> _checkWidgetSupport() async {
    final supported = await WidgetService.instance.canPinWidget();
    if (mounted && supported != _canPinWidget) {
      setState(() => _canPinWidget = supported);
    }
  }

  void _onControllerChanged() {
    if (!mounted) return;
    setState(() {});
    _consumeWidgetLaunch();
  }

  void _consumeWidgetLaunch() {
    final targetId = controller.pendingWidgetWindowId;
    if (targetId == null || !controller.connected) return;
    final match = controller.sessions.where((s) => s.windowId == targetId).firstOrNull;
    if (match == null) return;
    controller.consumePendingWidgetWindow();
    if (ModalRoute.of(context)?.isCurrent == true) {
      _openSession(context, match);
    }
  }

  void _openSession(BuildContext context, WindowSession session, {String? tabId}) {
    HapticFeedback.selectionClick();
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

  Future<void> _pinHomeWidget() async {
    HapticFeedback.lightImpact();
    final ok = await WidgetService.instance.pinWidget();
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          ok
              ? 'Confirm on your home screen to place the Cortex Live Monitor widget.'
              : 'Add "Cortex Live Monitor" from your launcher\'s Widgets menu.',
        ),
        behavior: SnackBarBehavior.floating,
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
    final attentionList = sessions.where((s) => s.needsAttention).toList();
    final onlineNames = sessions.map((s) => s.workspaceName).toSet();
    final offlineCached = controller.cachedWorkspaces.keys.where((k) => !onlineNames.contains(k)).toList();

    return UiScaffold(
      scrollable: true,
      onRefresh: () => controller.refreshLimits(force: true),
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
              controller.connected ? 'Live' : 'Syncing',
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
                if (ok) {
                  HapticFeedback.mediumImpact();
                  controller.cancelAllWindows();
                }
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
              if (_canPinWidget)
                const UiMenuItem('widget', 'Add Home Screen Widget', icon: Icons.widgets_outlined),
              UiMenuItem(
                'checkUpdate',
                updater.availableUpdate != null
                    ? 'Update to ${updater.availableUpdate!.display}'
                    : 'Check for Updates (${updater.currentVersion.display})',
                icon: Icons.system_update_rounded,
              ),
              UiMenuItem(
                'autoUpdate',
                'Auto-check Updates: ${updater.autoCheck ? 'ON' : 'OFF'}',
                icon: Icons.autorenew_rounded,
              ),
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
              switch (v) {
                case 'refresh':
                  controller.refreshSessions();
                case 'widget':
                  await _pinHomeWidget();
                case 'checkUpdate':
                  await _manualCheckForUpdates();
                case 'autoUpdate':
                  await _toggleAutoUpdate();
                case 'appearance':
                  _showAppearanceSheet(context);
                case 'bio':
                  await controller.setBiometricLock(!controller.biometricLock);
                case 'unpair':
                  await controller.unpair();
              }
            },
          ),
        ],
      ),
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (updater.availableUpdate != null) ...[
            _UpdateAvailableBanner(
              current: updater.currentVersion,
              release: updater.availableUpdate!,
              downloading: updater.downloading,
              progress: updater.downloadProgress,
              onUpdate: () {
                _updateSheetOpen = true;
                showUpdateSheet(context, updater).whenComplete(() {
                  _updateSheetOpen = false;
                });
              },
            ),
            const UiGap(UiSpace.sm),
          ],
          if (attentionList.isNotEmpty) ...[
            for (final att in attentionList) ...[
              _AttentionCallout(
                session: att,
                onTap: () => _openSession(context, att),
              ),
              const UiGap(UiSpace.sm),
            ],
            const UiGap(UiSpace.xs),
          ],
          if (_canPinWidget && !_widgetBannerDismissed) ...[
            _WidgetPinBanner(
              onPin: _pinHomeWidget,
              onDismiss: () => setState(() => _widgetBannerDismissed = true),
            ),
            const UiGap(UiSpace.md),
          ],
          if (sessions.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: UiSpace.xxl),
              child: UiEmptyState(
                title: controller.connected ? 'Waiting for VS Code sessions' : 'Connecting to relay…',
                message: 'Open any VS Code window with Cortex installed — live prompts, streaming replies, processes, and limits appear here.',
                icon: Icons.terminal_rounded,
              ),
            )
          else
            for (final machine in sessions.map((s) => s.deviceId).toSet()) ...[
              _MachineOverview(
                windows: sessions.where((s) => s.deviceId == machine).toList(),
                fallbackLimits: controller.usageLimits,
                refreshingLimits: controller.refreshingLimits,
                lastLimitsSync: controller.lastLimitsSync,
                onRefreshLimits: () {
                  HapticFeedback.lightImpact();
                  controller.refreshLimits(force: true);
                },
              ),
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

class _UpdateAvailableBanner extends StatelessWidget {
  const _UpdateAvailableBanner({
    required this.current,
    required this.release,
    required this.downloading,
    required this.progress,
    required this.onUpdate,
  });

  final AppVersion current;
  final UpdateRelease release;
  final bool downloading;
  final double? progress;
  final VoidCallback onUpdate;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return UiCard(
      onTap: onUpdate,
      selected: true,
      padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
      child: Row(
        children: [
          Icon(Icons.system_update_rounded, size: 20, color: colors.accent),
          const UiGap(UiSpace.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  downloading
                      ? 'Downloading ${release.display}${progress != null ? ' (${(progress! * 100).round()}%)' : '…'}'
                      : 'Cortex ${release.display} is ready',
                  style: context.text.titleSmall?.copyWith(color: colors.text),
                ),
                Text(
                  '${current.display} → ${release.display} · Tap to update',
                  style: context.text.bodySmall?.copyWith(color: colors.textMuted),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ],
            ),
          ),
          const UiGap(UiSpace.sm),
          UiButton(
            downloading ? 'Progress' : 'Update',
            size: UiSize.sm,
            variant: UiButtonVariant.primary,
            onPressed: onUpdate,
          ),
        ],
      ),
    );
  }
}

class _AttentionCallout extends StatelessWidget {
  const _AttentionCallout({required this.session, required this.onTap});
  final WindowSession session;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final label = session.pendingApprovals > 0
        ? '${session.pendingApprovals} tool approval${session.pendingApprovals == 1 ? '' : 's'} waiting'
        : '${session.pendingQuestions} question${session.pendingQuestions == 1 ? '' : 's'} waiting';
    return UiCard(
      onTap: onTap,
      selected: true,
      padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
      child: Row(
        children: [
          Icon(
            session.pendingApprovals > 0 ? Icons.shield_outlined : Icons.help_outline_rounded,
            size: 18,
            color: colors.warning,
          ),
          const UiGap(UiSpace.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '~/${session.workspaceName} · $label',
                  style: context.text.titleSmall?.copyWith(color: colors.text),
                  overflow: TextOverflow.ellipsis,
                ),
                if (session.activeTool != null && session.activeTool!.isNotEmpty)
                  Text(
                    session.activeTool!,
                    style: UiTypography.mono(fontSize: 11.5, color: colors.textMuted),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
              ],
            ),
          ),
          const UiGap(UiSpace.xs),
          Icon(Icons.chevron_right_rounded, size: 18, color: colors.textMuted),
        ],
      ),
    );
  }
}

class _WidgetPinBanner extends StatelessWidget {
  const _WidgetPinBanner({required this.onPin, required this.onDismiss});
  final VoidCallback onPin;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return UiCard(
      variant: UiCardVariant.filled,
      padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
      child: Row(
        children: [
          Icon(Icons.widgets_outlined, size: 18, color: colors.accent),
          const UiGap(UiSpace.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Home Screen Widget', style: context.text.labelLarge?.copyWith(color: colors.text)),
                Text(
                  'Track remaining CLI limits & running desktop tasks at a glance.',
                  style: context.text.bodySmall?.copyWith(color: colors.textMuted),
                ),
              ],
            ),
          ),
          const UiGap(UiSpace.xs),
          UiButton('Add', size: UiSize.sm, onPressed: onPin),
          UiIconButton(Icons.close_rounded, tooltip: 'Dismiss', size: UiSize.sm, onPressed: onDismiss),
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
    final status = s.needsAttention
        ? UiStatus.warning
        : s.busy
            ? UiStatus.info
            : UiStatus.success;
    final statusText = s.needsAttention
        ? (s.pendingApprovals > 0 ? 'Approval' : 'Question')
        : s.busy
            ? 'Running'
            : 'Idle';
    final hasMirror = (s.lastPrompt?.isNotEmpty ?? false) ||
        (s.activeTool?.isNotEmpty ?? false) ||
        (s.lastResponse?.isNotEmpty ?? false);

    return UiCard(
      onTap: onTap,
      selected: s.busy || s.needsAttention,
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
          const UiGap(UiSpace.xs),
          Text(
            '${s.machineName}  ·  ${s.tabs.length} tab${s.tabs.length == 1 ? '' : 's'}${s.model != null && s.model!.isNotEmpty ? '  ·  ${s.model}' : ''}${s.readOnly ? '  ·  RO' : ''}',
            style: UiTypography.mono(fontSize: 12, color: colors.textMuted),
            overflow: TextOverflow.ellipsis,
          ),
          if (s.processes > 0 || (s.subagents ?? 0) > 0) ...[
            const UiGap(UiSpace.sm),
            Wrap(
              spacing: UiSpace.xs,
              runSpacing: UiSpace.xs,
              children: [
                if (s.processes > 0)
                  UiTag(
                    '${s.processes} command${s.processes == 1 ? '' : 's'} running',
                    icon: Icons.terminal_rounded,
                    status: UiStatus.info,
                  ),
                if ((s.subagents ?? 0) > 0)
                  UiTag(
                    '${s.subagents} subagent${s.subagents == 1 ? '' : 's'}',
                    icon: Icons.hub_outlined,
                    status: UiStatus.accent,
                  ),
              ],
            ),
          ],
          if (hasMirror) ...[
            const UiGap(UiSpace.sm),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(UiSpace.sm),
              decoration: BoxDecoration(
                color: colors.surface,
                borderRadius: UiRadius.all(UiRadius.sm),
                border: Border.all(color: colors.border),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (s.lastPrompt != null && s.lastPrompt!.isNotEmpty)
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(r'$ ', style: UiTypography.mono(fontSize: 11.5, fontWeight: FontWeight.w700, color: colors.accent)),
                        Expanded(
                          child: Text(
                            s.lastPrompt!,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: UiTypography.mono(fontSize: 11.5, color: colors.text),
                          ),
                        ),
                      ],
                    ),
                  if (s.activeTool != null && s.activeTool!.isNotEmpty) ...[
                    if (s.lastPrompt != null && s.lastPrompt!.isNotEmpty) const UiGap(UiSpace.xs),
                    Row(
                      children: [
                        const UiSpinner(size: 11),
                        const UiGap(UiSpace.xs),
                        Expanded(
                          child: Text(
                            s.activeTool!,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: UiTypography.mono(fontSize: 11, color: colors.info),
                          ),
                        ),
                      ],
                    ),
                  ],
                  if (s.lastResponse != null && s.lastResponse!.isNotEmpty) ...[
                    if ((s.lastPrompt?.isNotEmpty ?? false) || (s.activeTool?.isNotEmpty ?? false))
                      const UiGap(UiSpace.xs),
                    Text(
                      s.lastResponse!,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodySmall?.copyWith(color: colors.textMuted, height: 1.4),
                    ),
                  ],
                ],
              ),
            ),
          ],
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
  const _MachineOverview({
    required this.windows,
    required this.fallbackLimits,
    required this.refreshingLimits,
    required this.lastLimitsSync,
    required this.onRefreshLimits,
  });

  final List<WindowSession> windows;
  final Map<String, dynamic> fallbackLimits;
  final bool refreshingLimits;
  final DateTime? lastLimitsSync;
  final VoidCallback onRefreshLimits;

  String _syncLabel() {
    if (refreshingLimits) return 'Syncing…';
    final ts = lastLimitsSync;
    if (ts == null) return 'Tap to sync';
    final hh = ts.hour.toString().padLeft(2, '0');
    final mm = ts.minute.toString().padLeft(2, '0');
    return 'Synced $hh:$mm';
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final tabs = windows.expand((w) => w.tabs);
    int sum(int Function(WindowSession) metric) => windows.fold(0, (a, w) => a + metric(w));
    final runningCount = tabs.where((t) => t.status == 'running').length;
    final runningProcs = sum((w) => w.processes);
    final pendingApprovals = sum((w) => w.pendingApprovals);
    final metrics = <({String label, String value, UiStatus status})>[
      (label: 'Windows', value: '${windows.where((w) => !w.windowId.startsWith('review_')).length}', status: UiStatus.neutral),
      (label: 'Running', value: '$runningCount', status: runningCount > 0 ? UiStatus.info : UiStatus.neutral),
      (label: 'Commands', value: '$runningProcs', status: runningProcs > 0 ? UiStatus.info : UiStatus.neutral),
      (label: 'Subagents', value: windows.any((w) => w.subagents == null) ? '—' : '${sum((w) => w.subagents!)}', status: UiStatus.neutral),
      if (pendingApprovals > 0) (label: 'Approvals', value: '$pendingApprovals', status: UiStatus.warning),
      (label: 'Tokens', value: _compactTokens(sum((w) => w.tokens)), status: UiStatus.neutral),
    ];
    final sessionBars = extractRemainingLimits(windows);
    final limitBars = sessionBars.isNotEmpty ? sessionBars : extractLimitsFromMap(fallbackLimits);

    return Padding(
      padding: const EdgeInsets.only(bottom: UiSpace.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          UiSectionHeader(windows.first.machineName),
          const UiGap(UiSpace.sm),
          Wrap(
            spacing: UiSpace.xs,
            runSpacing: UiSpace.xs,
            children: [
              for (final m in metrics) UiTag('${m.label}  ${m.value}', status: m.status),
            ],
          ),
          const UiGap(UiSpace.md),
          UiCard(
            variant: UiCardVariant.filled,
            padding: const EdgeInsets.all(UiSpace.md),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Text('Remaining limits', style: context.text.labelLarge?.copyWith(color: colors.text)),
                    const Spacer(),
                    Text(
                      _syncLabel(),
                      style: UiTypography.mono(fontSize: 11, color: colors.textMuted),
                    ),
                    const UiGap(UiSpace.xs),
                    if (refreshingLimits)
                      const Padding(
                        padding: EdgeInsets.all(6),
                        child: UiSpinner(size: 14),
                      )
                    else
                      UiIconButton(
                        Icons.sync_rounded,
                        tooltip: 'Refresh CLI limits',
                        size: UiSize.sm,
                        onPressed: onRefreshLimits,
                      ),
                  ],
                ),
                const UiGap(UiSpace.sm),
                if (limitBars.isEmpty)
                  Text(
                    refreshingLimits
                        ? 'Fetching live quota bars from desktop CLI engines…'
                        : 'No CLI limits reported yet. Tap sync to poll Claude, Gemini, Codex, and Grok.',
                    style: context.text.bodySmall?.copyWith(color: colors.textMuted),
                  )
                else
                  for (var i = 0; i < limitBars.length; i++) ...[
                    if (i > 0) const UiGap(UiSpace.sm),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Flexible(
                          child: Text(
                            limitBars[i].fullLabel,
                            style: context.text.bodySmall?.copyWith(color: colors.text),
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        const UiGap(UiSpace.sm),
                        Text(
                          limitBars[i].metaLabel,
                          style: UiTypography.mono(
                            fontSize: 11,
                            fontWeight: FontWeight.w600,
                            color: limitBars[i].remainingPct <= 20
                                ? colors.danger
                                : limitBars[i].remainingPct <= 50
                                    ? colors.warning
                                    : colors.success,
                          ),
                        ),
                      ],
                    ),
                    const UiGap(UiSpace.xs),
                    UiProgressBar(
                      limitBars[i].remainingFraction,
                      height: 6,
                      status: limitBars[i].remainingPct <= 20
                          ? UiStatus.danger
                          : limitBars[i].remainingPct <= 50
                              ? UiStatus.warning
                              : UiStatus.success,
                    ),
                  ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  static String _compactTokens(int n) {
    if (n >= 1000000) return '${(n / 1000000).toStringAsFixed(1)}M';
    if (n >= 1000) return '${(n / 1000).toStringAsFixed(1)}k';
    return '$n';
  }
}
