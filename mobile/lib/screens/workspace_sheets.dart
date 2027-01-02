import 'package:flutter/material.dart';
import 'package:theme/theme.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';
import 'markdown_screen.dart';

class ModelPickerSheet extends StatefulWidget {
  const ModelPickerSheet({super.key, required this.controller});
  final RelayController controller;

  @override
  State<ModelPickerSheet> createState() => _ModelPickerSheetState();
}

class _ModelPickerSheetState extends State<ModelPickerSheet> {
  String _scope = 'global';
  final _searchCtrl = TextEditingController();
  String _query = '';

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_refresh);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_refresh);
    _searchCtrl.dispose();
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final q = _query.trim().toLowerCase();
    final groups = c.modelGroups
        .map((g) {
          final filtered = q.isEmpty
              ? g.models
              : g.models.where((m) => m.id.toLowerCase().contains(q) || m.details.toLowerCase().contains(q) || g.label.toLowerCase().contains(q)).toList();
          return ModelGroup(kind: g.kind, label: g.label, models: filtered, loading: g.loading);
        })
        .where((g) => g.models.isNotEmpty || (q.isEmpty && g.loading))
        .toList();

    return SizedBox(
      height: MediaQuery.sizeOf(context).height * 0.68,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          UiSegmentedControl<String>(
            const [
              UiSegment('global', label: 'All new'),
              UiSegment('chat', label: 'This chat'),
              UiSegment('workspace', label: 'Workspace'),
            ],
            value: _scope,
            expand: true,
            size: UiSize.sm,
            onChanged: (v) => setState(() => _scope = v),
          ),
          const UiGap(UiSpace.sm),
          UiSearchField(
            controller: _searchCtrl,
            hint: 'Filter models or providers…',
            onChanged: (v) => setState(() => _query = v),
            onClear: () => setState(() => _query = ''),
          ),
          const UiGap(UiSpace.sm),
          const UiDivider(),
          Expanded(
            child: groups.isEmpty
                ? UiEmptyState(
                    title: c.modelGroups.isEmpty ? 'Loading models…' : 'No matching models',
                    icon: Icons.smart_toy_outlined,
                    compact: true,
                  )
                : ListView.builder(
                    padding: const EdgeInsets.only(top: UiSpace.sm, bottom: UiSpace.lg),
                    itemCount: groups.length,
                    itemBuilder: (ctx, gi) {
                      final g = groups[gi];
                      return Padding(
                        padding: const EdgeInsets.only(bottom: UiSpace.md),
                        child: UiListGroup(
                          header: g.label,
                          children: [
                            for (final m in g.models)
                              UiListTile(
                                m.id,
                                subtitle: [m.details, m.ctx].where((s) => s.isNotEmpty).join(' · '),
                                selected: m.id == c.activeModel && (c.activeModelKind.isEmpty || g.kind == c.activeModelKind),
                                onTap: () {
                                  c.selectModel(g.kind, m.id, scope: _scope);
                                  Navigator.of(context).pop();
                                },
                              ),
                          ],
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }
}

class ControlsSheet extends StatefulWidget {
  const ControlsSheet({super.key, required this.controller, required this.onInsertSkill});
  final RelayController controller;
  final void Function(String skill) onInsertSkill;

  @override
  State<ControlsSheet> createState() => _ControlsSheetState();
}

class _ControlsSheetState extends State<ControlsSheet> {
  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_refresh);
    widget.controller.requestSkills();
    widget.controller.requestModels();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final colors = context.colors;
    final mapBars = extractLimitsFromMap(c.usageLimits);
    final limitBars = mapBars.isNotEmpty ? mapBars : extractRemainingLimits(c.sessions);
    return SizedBox(
      height: MediaQuery.sizeOf(context).height * 0.68,
      child: ListView(
        padding: const EdgeInsets.only(bottom: UiSpace.lg),
        children: [
          Row(
            children: [
              const Expanded(child: UiSectionHeader('Remaining limits')),
              if (c.refreshingLimits)
                const Padding(padding: EdgeInsets.all(6), child: UiSpinner(size: 14))
              else
                UiIconButton(
                  Icons.sync_rounded,
                  tooltip: 'Sync limits',
                  size: UiSize.sm,
                  onPressed: () => c.refreshLimits(force: true),
                ),
            ],
          ),
          const UiGap(UiSpace.sm),
          if (limitBars.isEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: UiSpace.md),
              child: Text(
                c.refreshingLimits ? 'Syncing CLI limits from desktop…' : 'Tap sync to fetch remaining CLI quotas.',
                style: context.text.bodySmall?.copyWith(color: colors.textMuted),
              ),
            )
          else ...[
            UiCard(
              variant: UiCardVariant.filled,
              padding: const EdgeInsets.all(UiSpace.md),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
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
            const UiGap(UiSpace.md),
          ],
          const UiSectionHeader('Edit mode'),
          const UiGap(UiSpace.sm),
          UiSegmentedControl<String>(
            const [
              UiSegment('auto', label: 'Auto'),
              UiSegment('safe', label: 'Safe'),
              UiSegment('ask', label: 'Ask'),
            ],
            value: c.activeEditMode,
            expand: true,
            onChanged: c.selectEditMode,
          ),
          const UiGap(UiSpace.lg),
          const UiSectionHeader('Reasoning effort'),
          const UiGap(UiSpace.sm),
          UiChoiceChips<String>(
            options: const [
              UiChoice('default', 'Default'),
              UiChoice('low', 'Low'),
              UiChoice('medium', 'Medium'),
              UiChoice('high', 'High'),
              UiChoice('xhigh', 'XHigh'),
            ],
            value: c.activeEffort ?? 'default',
            onChanged: (v) => c.selectEffort(v == 'default' ? null : v),
          ),
          const UiGap(UiSpace.lg),
          UiListGroup(
            header: 'Automation',
            children: [
              UiSwitchTile(
                'Chrome Mode',
                subtitle: 'Route browser tool calls to your Chrome',
                icon: Icons.public_rounded,
                value: c.activeChrome,
                onChanged: (_) => c.toggleChrome(),
              ),
              UiSwitchTile(
                'Loop Mode',
                subtitle: 'Continue unfinished runs automatically',
                icon: Icons.all_inclusive_rounded,
                value: c.activeNight,
                onChanged: (_) => c.toggleNight(),
              ),
            ],
          ),
          const UiGap(UiSpace.lg),
          const UiSectionHeader('Custom agent'),
          const UiGap(UiSpace.sm),
          UiChoiceChips<String>(
            options: [
              const UiChoice('', 'Default'),
              for (final a in c.agents) UiChoice(a.name, '@${a.name}'),
            ],
            value: c.activeAgent ?? '',
            onChanged: (v) => c.selectAgent(v.isEmpty ? null : v),
          ),
          if (c.skills.isNotEmpty) ...[
            const UiGap(UiSpace.lg),
            const UiSectionHeader('Insert slash skill'),
            const UiGap(UiSpace.sm),
            Wrap(
              spacing: UiSpace.sm,
              runSpacing: UiSpace.xs,
              children: [
                for (final s in c.skills.take(30))
                  UiButton(
                    '/${s.name}',
                    size: UiSize.sm,
                    variant: UiButtonVariant.secondary,
                    onPressed: () {
                      Navigator.of(context).pop();
                      widget.onInsertSkill('/${s.name} ');
                    },
                  ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}

class ChangesSheet extends StatefulWidget {
  const ChangesSheet({super.key, required this.controller});
  final RelayController controller;

  @override
  State<ChangesSheet> createState() => _ChangesSheetState();
}

class _ChangesSheetState extends State<ChangesSheet> {
  String? _selectedPath;

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_refresh);
    widget.controller.requestChanges();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  Future<void> _promptCommit(BuildContext ctx) async {
    final msg = await UiDialog.prompt(
      ctx,
      title: 'Git Commit',
      hint: 'feat: ...',
      confirmLabel: 'Commit',
    );
    if (msg != null && msg.trim().isNotEmpty) {
      widget.controller.commitChanges(msg.trim());
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final c = widget.controller;
    final files = c.changedFiles;
    final diffText = _selectedPath != null ? c.diffsByPath[_selectedPath!] : null;

    return SizedBox(
      height: MediaQuery.sizeOf(context).height * 0.7,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  _selectedPath == null ? '${files.length} changed file${files.length == 1 ? '' : 's'}' : _selectedPath!,
                  style: UiTypography.mono(fontSize: 13, fontWeight: FontWeight.w600, color: colors.accent),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (_selectedPath != null)
                UiButton('Back', size: UiSize.sm, variant: UiButtonVariant.ghost, onPressed: () => setState(() => _selectedPath = null))
              else if (files.isNotEmpty) ...[
                UiButton('Keep All', size: UiSize.sm, variant: UiButtonVariant.ghost, onPressed: () => c.keepChanges()),
                const UiGap(UiSpace.xxs),
                UiButton('Undo All', size: UiSize.sm, variant: UiButtonVariant.ghost, status: UiStatus.danger, onPressed: () => c.revertChanges()),
                const UiGap(UiSpace.xs),
                UiButton('Commit', size: UiSize.sm, onPressed: () => _promptCommit(context)),
              ],
            ],
          ),
          if (c.lastNotice != null && c.lastNotice!.isNotEmpty) ...[
            const UiGap(UiSpace.xs),
            UiAlert(c.lastNotice!, status: UiStatus.info),
          ],
          const UiGap(UiSpace.sm),
          const UiDivider(),
          Expanded(
            child: _selectedPath != null
                ? SingleChildScrollView(
                    padding: const EdgeInsets.symmetric(vertical: UiSpace.sm),
                    child: diffText == null
                        ? const Padding(padding: EdgeInsets.all(UiSpace.xl), child: Center(child: UiSpinner()))
                        : Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              for (final line in diffText.split('\n'))
                                Text(
                                  line,
                                  style: UiTypography.mono(
                                    fontSize: 12,
                                    color: line.startsWith('+')
                                        ? colors.success
                                        : line.startsWith('-')
                                            ? colors.danger
                                            : colors.textMuted,
                                  ),
                                ),
                            ],
                          ),
                  )
                : files.isEmpty
                    ? const UiEmptyState(
                        title: 'No pending file changes',
                        icon: Icons.check_circle_outline_rounded,
                        compact: true,
                      )
                    : ListView.separated(
                        padding: const EdgeInsets.symmetric(vertical: UiSpace.sm),
                        itemCount: files.length,
                        separatorBuilder: (_, _) => const UiGap(UiSpace.xs),
                        itemBuilder: (_, i) {
                          final f = files[i];
                          return UiCard(
                            padding: EdgeInsets.zero,
                            child: UiListTile(
                              f.path,
                              subtitle: '+${f.added}  -${f.removed}  (${f.status})',
                              onTap: () {
                                setState(() => _selectedPath = f.path);
                                c.requestDiff(f.path);
                              },
                              trailing: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  if (isMarkdown(f.path))
                                    UiIconButton(
                                      Icons.article_outlined,
                                      tooltip: 'Open Markdown',
                                      size: UiSize.sm,
                                      onPressed: () => openMarkdown(context, c, f.path),
                                    ),
                                  UiIconButton(
                                    Icons.check_rounded,
                                    tooltip: 'Keep file',
                                    size: UiSize.sm,
                                    status: UiStatus.success,
                                    onPressed: () => c.keepChanges(paths: [f.path]),
                                  ),
                                  UiIconButton(
                                    Icons.undo_rounded,
                                    tooltip: 'Undo file',
                                    size: UiSize.sm,
                                    status: UiStatus.danger,
                                    onPressed: () => c.revertChanges(paths: [f.path]),
                                  ),
                                ],
                              ),
                            ),
                          );
                        },
                      ),
          ),
        ],
      ),
    );
  }
}

class TerminalsPortsSheet extends StatefulWidget {
  const TerminalsPortsSheet({super.key, required this.controller});
  final RelayController controller;

  @override
  State<TerminalsPortsSheet> createState() => _TerminalsPortsSheetState();
}

class _TerminalsPortsSheetState extends State<TerminalsPortsSheet> {
  int _tab = 0;
  String? _selectedProcId;

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_refresh);
    widget.controller.requestProcs();
    widget.controller.requestPorts();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final c = widget.controller;
    final runningProcs = c.procs.where((p) => p.status == 'running').length;

    return SizedBox(
      height: MediaQuery.sizeOf(context).height * 0.7,
      child: Column(
        children: [
          Row(
            children: [
              Expanded(
                child: UiSegmentedControl<int>(
                  [
                    UiSegment(0, label: 'Terminals (${c.procs.length})'),
                    UiSegment(1, label: 'Ports (${c.ports.length})'),
                  ],
                  value: _tab,
                  size: UiSize.sm,
                  onChanged: (v) => setState(() => _tab = v),
                ),
              ),
              if (_tab == 0 && runningProcs > 0) ...[
                const UiGap(UiSpace.xs),
                UiButton('Stop All', size: UiSize.sm, variant: UiButtonVariant.danger, onPressed: c.stopAllProcs),
              ],
              const UiGap(UiSpace.xs),
              UiIconButton(
                Icons.refresh_rounded,
                tooltip: 'Refresh',
                size: UiSize.sm,
                onPressed: () {
                  c.requestProcs();
                  c.requestPorts();
                },
              ),
            ],
          ),
          const UiGap(UiSpace.sm),
          const UiDivider(),
          Expanded(
            child: _tab == 0
                ? (_selectedProcId != null
                    ? Column(
                        children: [
                          UiListTile(
                            'output: $_selectedProcId',
                            trailing: UiButton('Back', size: UiSize.sm, variant: UiButtonVariant.ghost, onPressed: () => setState(() => _selectedProcId = null)),
                          ),
                          Expanded(
                            child: SingleChildScrollView(
                              padding: const EdgeInsets.all(UiSpace.sm),
                              child: SelectableText(
                                c.procOutputs[_selectedProcId!] ?? 'Loading output…',
                                style: UiTypography.mono(fontSize: 12, color: colors.text),
                              ),
                            ),
                          ),
                        ],
                      )
                    : c.procs.isEmpty
                        ? const UiEmptyState(title: 'No terminal commands yet', icon: Icons.terminal_rounded, compact: true)
                        : ListView.separated(
                            padding: const EdgeInsets.symmetric(vertical: UiSpace.sm),
                            itemCount: c.procs.length,
                            separatorBuilder: (_, _) => const UiGap(UiSpace.xs),
                            itemBuilder: (_, i) {
                              final p = c.procs[c.procs.length - 1 - i];
                              final running = p.status == 'running';
                              return UiCard(
                                selected: running,
                                padding: EdgeInsets.zero,
                                child: UiListTile(
                                  p.command,
                                  subtitle: '${p.status}${p.exitCode != null ? ' · exit ${p.exitCode}' : ''}',
                                  onTap: () {
                                    setState(() => _selectedProcId = p.id);
                                    c.requestProcOutput(p.id);
                                  },
                                  trailing: running
                                      ? UiIconButton(
                                          Icons.stop_circle_outlined,
                                          tooltip: 'Stop command',
                                          size: UiSize.sm,
                                          status: UiStatus.danger,
                                          onPressed: () => c.stopProc(p.id),
                                        )
                                      : null,
                                ),
                              );
                            },
                          ))
                : (c.ports.isEmpty
                    ? const UiEmptyState(title: 'No open dev ports', icon: Icons.lan_outlined, compact: true)
                    : ListView.separated(
                        padding: const EdgeInsets.symmetric(vertical: UiSpace.sm),
                        itemCount: c.ports.length,
                        separatorBuilder: (_, _) => const UiGap(UiSpace.xs),
                        itemBuilder: (_, i) {
                          final p = c.ports[i];
                          return UiCard(
                            padding: EdgeInsets.zero,
                            child: UiListTile(
                              ':${p.port}  ${p.process}',
                              subtitle: 'pid ${p.pid}  ${p.address}',
                              trailing: UiIconButton(
                                Icons.stop_circle_outlined,
                                tooltip: 'Stop port process',
                                size: UiSize.sm,
                                status: UiStatus.danger,
                                onPressed: () => c.stopPort(p.pid),
                              ),
                            ),
                          );
                        },
                      )),
          ),
        ],
      ),
    );
  }
}
