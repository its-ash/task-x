import 'package:flutter/material.dart';
import '../main.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';

class ModelPickerSheet extends StatefulWidget {
  const ModelPickerSheet({super.key, required this.controller});
  final RelayController controller;

  @override
  State<ModelPickerSheet> createState() => _ModelPickerSheetState();
}

class _ModelPickerSheetState extends State<ModelPickerSheet> {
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

    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.72,
      minChildSize: 0.45,
      maxChildSize: 0.92,
      builder: (ctx, scrollCtrl) => Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text(r'$ select --model', style: TextStyle(fontFamily: 'monospace', fontSize: 15, fontWeight: FontWeight.w700, color: TermColors.green)),
                const SizedBox(height: 10),
                TextField(
                  controller: _searchCtrl,
                  onChanged: (v) => setState(() => _query = v),
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 13.5),
                  decoration: const InputDecoration(
                    prefixIcon: Icon(Icons.search_rounded, size: 18, color: TermColors.muted),
                    hintText: 'filter models or providers…',
                    isDense: true,
                  ),
                ),
              ],
            ),
          ),
          const Divider(height: 1),
          Expanded(
            child: groups.isEmpty
                ? Center(
                    child: Text(
                      c.modelGroups.isEmpty ? 'loading models from VS Code…' : 'no matching models',
                      style: const TextStyle(fontFamily: 'monospace', color: TermColors.muted, fontSize: 13),
                    ),
                  )
                : ListView.builder(
                    controller: scrollCtrl,
                    padding: const EdgeInsets.fromLTRB(16, 10, 16, 24),
                    itemCount: groups.length,
                    itemBuilder: (_, gi) {
                      final g = groups[gi];
                      return Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Padding(
                            padding: const EdgeInsets.only(top: 10, bottom: 6),
                            child: Text(
                              g.label.toUpperCase(),
                              style: const TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted),
                            ),
                          ),
                          for (final m in g.models)
                            Builder(builder: (_) {
                              final selected = m.id == c.activeModel && (c.activeModelKind.isEmpty || g.kind == c.activeModelKind);
                              return Container(
                                margin: const EdgeInsets.only(bottom: 6),
                                decoration: BoxDecoration(
                                  color: selected ? const Color(0xFF102818) : TermColors.card,
                                  borderRadius: BorderRadius.circular(10),
                                  border: Border.all(color: selected ? TermColors.green : TermColors.border),
                                ),
                                child: ListTile(
                                  dense: true,
                                  title: Text(
                                    m.id,
                                    style: TextStyle(
                                      fontFamily: 'monospace',
                                      fontSize: 13.5,
                                      fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                                      color: selected ? TermColors.green : TermColors.fg,
                                    ),
                                  ),
                                  subtitle: (m.details.isNotEmpty || m.ctx.isNotEmpty)
                                      ? Text(
                                          [m.details, m.ctx].where((s) => s.isNotEmpty).join(' · '),
                                          style: const TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: TermColors.muted),
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                        )
                                      : null,
                                  trailing: selected ? const Icon(Icons.check_rounded, size: 18, color: TermColors.green) : null,
                                  onTap: () {
                                    c.selectModel(g.kind, m.id);
                                    Navigator.of(ctx).pop();
                                  },
                                ),
                              );
                            }),
                        ],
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
    const efforts = [null, 'low', 'medium', 'high', 'xhigh'];
    const modes = ['auto', 'safe', 'ask'];

    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.72,
      minChildSize: 0.45,
      maxChildSize: 0.92,
      builder: (ctx, scrollCtrl) => ListView(
        controller: scrollCtrl,
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 28),
        children: [
          const Text(r'$ config --session', style: TextStyle(fontFamily: 'monospace', fontSize: 15, fontWeight: FontWeight.w700, color: TermColors.green)),
          const SizedBox(height: 16),

          if (c.usageLimits.isNotEmpty) ...[
            const Text('USAGE & QUOTA', style: TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted)),
            const SizedBox(height: 8),
            for (final entry in c.usageLimits.entries)
              if (entry.value != null)
                Container(
                  margin: const EdgeInsets.only(bottom: 8),
                  padding: const EdgeInsets.all(10),
                  decoration: BoxDecoration(color: TermColors.card, borderRadius: BorderRadius.circular(10), border: Border.all(color: TermColors.border)),
                  child: Text(
                    '${entry.key}: ${entry.value is Map ? (entry.value['label'] ?? entry.value['text'] ?? entry.value.toString()) : entry.value}',
                    style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: TermColors.cyan),
                  ),
                ),
            const SizedBox(height: 10),
          ],

          const Text('EDIT MODE', style: TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted)),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            children: [
              for (final m in modes)
                ChoiceChip(
                  label: Text(m.toUpperCase()),
                  selected: c.activeEditMode == m,
                  onSelected: (_) => c.selectEditMode(m),
                ),
            ],
          ),
          const SizedBox(height: 16),

          const Text('EFFORT', style: TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted)),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            children: [
              for (final e in efforts)
                ChoiceChip(
                  label: Text(e ?? 'default'),
                  selected: c.activeEffort == e,
                  onSelected: (_) => c.selectEffort(e),
                ),
            ],
          ),
          const SizedBox(height: 12),

          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Chrome Mode', style: TextStyle(fontFamily: 'monospace', fontSize: 13.5)),
            subtitle: const Text('Route browser tool calls to your Chrome', style: TextStyle(fontSize: 12, color: TermColors.muted)),
            value: c.activeChrome,
            activeTrackColor: TermColors.green,
            onChanged: (_) => c.toggleChrome(),
          ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Loop Mode', style: TextStyle(fontFamily: 'monospace', fontSize: 13.5)),
            subtitle: const Text('Continue unfinished runs automatically', style: TextStyle(fontSize: 12, color: TermColors.muted)),
            value: c.activeNight,
            activeTrackColor: TermColors.green,
            onChanged: (_) => c.toggleNight(),
          ),
          const SizedBox(height: 14),

          const Text('CUSTOM AGENT (AUTO-RESETS AFTER TASK)', style: TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted)),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            children: [
              ChoiceChip(
                label: const Text('Default'),
                selected: c.activeAgent == null,
                onSelected: (_) => c.selectAgent(null),
              ),
              for (final a in c.agents)
                ChoiceChip(
                  label: Text('@${a.name}'),
                  selected: c.activeAgent == a.name,
                  onSelected: (_) => c.selectAgent(a.name),
                ),
            ],
          ),

          if (c.skills.isNotEmpty) ...[
            const SizedBox(height: 18),
            const Text('INSERT SLASH SKILL', style: TextStyle(fontFamily: 'monospace', fontSize: 11, fontWeight: FontWeight.w700, letterSpacing: 1.1, color: TermColors.muted)),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                for (final s in c.skills.take(30))
                  ActionChip(
                    label: Text('/${s.name}'),
                    onPressed: () {
                      Navigator.of(ctx).pop();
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
    final ctrl = TextEditingController();
    final msg = await showDialog<String>(
      context: ctx,
      builder: (dctx) => AlertDialog(
        title: const Text('Git Commit', style: TextStyle(fontFamily: 'monospace', fontSize: 15)),
        content: TextField(
          controller: ctrl,
          autofocus: true,
          style: const TextStyle(fontFamily: 'monospace', fontSize: 13.5),
          decoration: const InputDecoration(hintText: 'feat: ...'),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(dctx), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(dctx, ctrl.text.trim()), child: const Text('Commit')),
        ],
      ),
    );
    if (msg != null && msg.isNotEmpty) {
      widget.controller.commitChanges(msg);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final files = c.changedFiles;
    final diffText = _selectedPath != null ? c.diffsByPath[_selectedPath!] : null;

    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.78,
      minChildSize: 0.45,
      maxChildSize: 0.94,
      builder: (ctx, scrollCtrl) => Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
            child: Row(
              children: [
                Text(
                  _selectedPath == null ? 'changes (${files.length})' : _selectedPath!,
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 14, fontWeight: FontWeight.w700, color: TermColors.green),
                  overflow: TextOverflow.ellipsis,
                ),
                const Spacer(),
                if (_selectedPath != null)
                  TextButton(onPressed: () => setState(() => _selectedPath = null), child: const Text('Back'))
                else if (files.isNotEmpty) ...[
                  TextButton(onPressed: () => c.keepChanges(), child: const Text('Keep All')),
                  TextButton(
                    onPressed: () => c.revertChanges(),
                    child: const Text('Undo All', style: TextStyle(color: TermColors.red)),
                  ),
                  FilledButton.tonal(
                    onPressed: () => _promptCommit(ctx),
                    child: const Text('Commit'),
                  ),
                ],
              ],
            ),
          ),
          if (c.lastNotice != null && c.lastNotice!.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: Text(c.lastNotice!, style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: TermColors.cyan)),
            ),
          const Divider(height: 1),
          Expanded(
            child: _selectedPath != null
                ? SingleChildScrollView(
                    controller: scrollCtrl,
                    padding: const EdgeInsets.all(14),
                    child: diffText == null
                        ? const Text('loading diff…', style: TextStyle(fontFamily: 'monospace', color: TermColors.muted))
                        : Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              for (final line in diffText.split('\n'))
                                Text(
                                  line,
                                  style: TextStyle(
                                    fontFamily: 'monospace',
                                    fontSize: 12,
                                    color: line.startsWith('+')
                                        ? TermColors.green
                                        : line.startsWith('-')
                                            ? TermColors.red
                                            : TermColors.muted,
                                  ),
                                ),
                            ],
                          ),
                  )
                : files.isEmpty
                    ? const Center(
                        child: Text('no pending file changes', style: TextStyle(fontFamily: 'monospace', color: TermColors.muted)),
                      )
                    : ListView.separated(
                        controller: scrollCtrl,
                        padding: const EdgeInsets.all(14),
                        itemCount: files.length,
                        separatorBuilder: (_, __) => const SizedBox(height: 8),
                        itemBuilder: (_, i) {
                          final f = files[i];
                          return Container(
                            decoration: BoxDecoration(color: TermColors.card, borderRadius: BorderRadius.circular(10), border: Border.all(color: TermColors.border)),
                            child: ListTile(
                              dense: true,
                              title: Text(f.path, style: const TextStyle(fontFamily: 'monospace', fontSize: 13), overflow: TextOverflow.ellipsis),
                              subtitle: Text('+${f.added}  -${f.removed}  (${f.status})', style: const TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: TermColors.muted)),
                              trailing: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  IconButton(
                                    tooltip: 'Keep file',
                                    icon: const Icon(Icons.check_rounded, size: 18, color: TermColors.green),
                                    onPressed: () => c.keepChanges(paths: [f.path]),
                                  ),
                                  IconButton(
                                    tooltip: 'Undo file',
                                    icon: const Icon(Icons.undo_rounded, size: 18, color: TermColors.red),
                                    onPressed: () => c.revertChanges(paths: [f.path]),
                                  ),
                                ],
                              ),
                              onTap: () {
                                setState(() => _selectedPath = f.path);
                                c.requestDiff(f.path);
                              },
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
    final c = widget.controller;
    final runningProcs = c.procs.where((p) => p.status == 'running').length;

    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.78,
      minChildSize: 0.45,
      maxChildSize: 0.94,
      builder: (ctx, scrollCtrl) => Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
            child: Row(
              children: [
                ChoiceChip(label: Text('Terminals (${c.procs.length})'), selected: _tab == 0, onSelected: (_) => setState(() => _tab = 0)),
                const SizedBox(width: 8),
                ChoiceChip(label: Text('Ports (${c.ports.length})'), selected: _tab == 1, onSelected: (_) => setState(() => _tab = 1)),
                const Spacer(),
                if (_tab == 0 && runningProcs > 0)
                  TextButton(
                    onPressed: c.stopAllProcs,
                    child: const Text('Stop All', style: TextStyle(color: TermColors.red)),
                  ),
                IconButton(
                  tooltip: 'Refresh',
                  icon: const Icon(Icons.refresh_rounded, size: 18),
                  onPressed: () {
                    c.requestProcs();
                    c.requestPorts();
                  },
                ),
              ],
            ),
          ),
          const Divider(height: 1),
          Expanded(
            child: _tab == 0
                ? (_selectedProcId != null
                    ? Column(
                        children: [
                          ListTile(
                            dense: true,
                            title: Text('output: $_selectedProcId', style: const TextStyle(fontFamily: 'monospace', fontSize: 13, color: TermColors.green)),
                            trailing: TextButton(onPressed: () => setState(() => _selectedProcId = null), child: const Text('Back')),
                          ),
                          Expanded(
                            child: SingleChildScrollView(
                              controller: scrollCtrl,
                              padding: const EdgeInsets.all(14),
                              child: SelectableText(
                                c.procOutputs[_selectedProcId!] ?? 'loading output…',
                                style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: TermColors.fg),
                              ),
                            ),
                          ),
                        ],
                      )
                    : c.procs.isEmpty
                        ? const Center(child: Text('no terminal commands yet', style: TextStyle(fontFamily: 'monospace', color: TermColors.muted)))
                        : ListView.separated(
                            controller: scrollCtrl,
                            padding: const EdgeInsets.all(14),
                            itemCount: c.procs.length,
                            separatorBuilder: (_, __) => const SizedBox(height: 8),
                            itemBuilder: (_, i) {
                              final p = c.procs[c.procs.length - 1 - i];
                              final running = p.status == 'running';
                              return Container(
                                decoration: BoxDecoration(color: TermColors.card, borderRadius: BorderRadius.circular(10), border: Border.all(color: running ? TermColors.cyan : TermColors.border)),
                                child: ListTile(
                                  dense: true,
                                  title: Text(p.command, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontFamily: 'monospace', fontSize: 12.5)),
                                  subtitle: Text('${p.status}${p.exitCode != null ? ' · exit ${p.exitCode}' : ''}', style: TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: running ? TermColors.cyan : TermColors.muted)),
                                  trailing: running
                                      ? IconButton(
                                          tooltip: 'Stop command',
                                          icon: const Icon(Icons.stop_circle_outlined, color: TermColors.red),
                                          onPressed: () => c.stopProc(p.id),
                                        )
                                      : null,
                                  onTap: () {
                                    setState(() => _selectedProcId = p.id);
                                    c.requestProcOutput(p.id);
                                  },
                                ),
                              );
                            },
                          ))
                : (c.ports.isEmpty
                    ? const Center(child: Text('no open dev ports', style: TextStyle(fontFamily: 'monospace', color: TermColors.muted)))
                    : ListView.separated(
                        controller: scrollCtrl,
                        padding: const EdgeInsets.all(14),
                        itemCount: c.ports.length,
                        separatorBuilder: (_, __) => const SizedBox(height: 8),
                        itemBuilder: (_, i) {
                          final p = c.ports[i];
                          return Container(
                            decoration: BoxDecoration(color: TermColors.card, borderRadius: BorderRadius.circular(10), border: Border.all(color: TermColors.border)),
                            child: ListTile(
                              dense: true,
                              title: Text(':${p.port}  ${p.process}', style: const TextStyle(fontFamily: 'monospace', fontSize: 13.5, color: TermColors.green)),
                              subtitle: Text('pid ${p.pid}  ${p.address}', style: const TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: TermColors.muted)),
                              trailing: IconButton(
                                tooltip: 'Stop port process',
                                icon: const Icon(Icons.stop_circle_outlined, color: TermColors.red),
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
