import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_markdown/flutter_markdown.dart';
import 'package:image_picker/image_picker.dart';
import 'package:theme/theme.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';
import 'markdown_screen.dart';
import 'workspace_sheets.dart';

class WorkspaceScreen extends StatefulWidget {
  const WorkspaceScreen({super.key, required this.controller, required this.initialSession});

  final RelayController controller;
  final WindowSession initialSession;

  @override
  State<WorkspaceScreen> createState() => _WorkspaceScreenState();
}

class _WorkspaceScreenState extends State<WorkspaceScreen> {
  final _inputCtrl = TextEditingController();
  final _scrollCtrl = ScrollController();
  final _picker = ImagePicker();
  final List<AttachedImage> _attached = [];
  bool _atBottom = true;
  Timer? _elapsedTicker;

  @override
  void initState() {
    super.initState();
    _scrollCtrl.addListener(_onScroll);
    widget.controller.addListener(_onUpdate);
    _elapsedTicker = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted && widget.controller.activeBusy) setState(() {});
    });
  }

  @override
  void dispose() {
    _elapsedTicker?.cancel();
    _scrollCtrl.removeListener(_onScroll);
    widget.controller.removeListener(_onUpdate);
    widget.controller.unsubscribeWindow();
    _inputCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  void _onScroll() {
    if (!_scrollCtrl.hasClients) return;
    final dist = _scrollCtrl.position.maxScrollExtent - _scrollCtrl.offset;
    final near = dist < 110;
    if (near != _atBottom && mounted) {
      setState(() => _atBottom = near);
    }
  }

  void _jumpToBottom({bool animated = true}) {
    if (!_scrollCtrl.hasClients) return;
    final target = _scrollCtrl.position.maxScrollExtent;
    if (animated) {
      _scrollCtrl.animateTo(
        target,
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutCubic,
      );
    } else {
      _scrollCtrl.jumpTo(target);
    }
    if (!_atBottom && mounted) setState(() => _atBottom = true);
  }

  void _onUpdate() {
    if (!mounted) return;
    setState(() {});
    if (_atBottom) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _atBottom && _scrollCtrl.hasClients && _scrollCtrl.position.maxScrollExtent > 0) {
          _scrollCtrl.jumpTo(_scrollCtrl.position.maxScrollExtent);
        }
      });
    }
  }

  void _send() {
    final text = _inputCtrl.text.trim();
    if (text.isEmpty && _attached.isEmpty) return;
    HapticFeedback.lightImpact();
    widget.controller.sendPrompt(text, images: List.of(_attached));
    _inputCtrl.clear();
    setState(() {
      _attached.clear();
      _atBottom = true;
    });
  }

  Future<void> _pickImage() async {
    if (_attached.length >= 4) return;
    final picked = await _picker.pickImage(source: ImageSource.gallery, maxWidth: 1600, imageQuality: 82);
    if (picked == null) return;
    final bytes = await picked.readAsBytes();
    final lower = picked.name.toLowerCase();
    final mediaType = lower.endsWith('.png')
        ? 'image/png'
        : lower.endsWith('.webp')
            ? 'image/webp'
            : lower.endsWith('.gif')
                ? 'image/gif'
                : 'image/jpeg';
    if (!mounted) return;
    setState(() {
      _attached.add(AttachedImage(mediaType: mediaType, data: base64Encode(bytes), name: picked.name));
    });
  }

  void _copyText(String text, String label) {
    Clipboard.setData(ClipboardData(text: text));
    HapticFeedback.selectionClick();
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text('$label copied'),
        duration: const Duration(milliseconds: 1300),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  void _openModelPicker(bool readOnly) {
    if (readOnly || widget.controller.activeBusy || widget.controller.viewingCached) return;
    widget.controller.requestModels();
    UiSheet.show<void>(
      context,
      title: 'Select Model',
      scrollable: false,
      padding: const EdgeInsets.fromLTRB(UiSpace.lg, 0, UiSpace.lg, UiSpace.md),
      child: ModelPickerSheet(controller: widget.controller),
    );
  }

  void _openControls(bool readOnly) {
    if (readOnly || widget.controller.viewingCached) return;
    UiSheet.show<void>(
      context,
      title: 'Session Controls',
      scrollable: false,
      padding: const EdgeInsets.fromLTRB(UiSpace.lg, 0, UiSpace.lg, UiSpace.md),
      child: ControlsSheet(
        controller: widget.controller,
        onInsertSkill: (skill) {
          _inputCtrl.text = '$skill${_inputCtrl.text}';
          _inputCtrl.selection = TextSelection.fromPosition(TextPosition(offset: _inputCtrl.text.length));
        },
      ),
    );
  }

  void _openChanges() {
    if (widget.controller.viewingCached) return;
    UiSheet.show<void>(
      context,
      title: 'Changes & Diffs',
      scrollable: false,
      padding: const EdgeInsets.fromLTRB(UiSpace.lg, 0, UiSpace.lg, UiSpace.md),
      child: ChangesSheet(controller: widget.controller),
    );
  }

  void _openTerminals() {
    if (widget.controller.viewingCached) return;
    UiSheet.show<void>(
      context,
      title: 'Terminals & Ports',
      scrollable: false,
      padding: const EdgeInsets.fromLTRB(UiSpace.lg, 0, UiSpace.lg, UiSpace.md),
      child: TerminalsPortsSheet(controller: widget.controller),
    );
  }

  void _openToolOutput(ChatItem item) {
    final id = item.id;
    if (id == null || id.isEmpty || widget.controller.viewingCached) return;
    widget.controller.requestToolOutput(id);
    UiSheet.show<void>(
      context,
      title: item.tool ?? 'Tool Output',
      child: _ToolOutputSheet(controller: widget.controller, id: id),
    );
  }

  String _formatElapsed(DateTime? since) {
    if (since == null) return '';
    final secs = DateTime.now().difference(since).inSeconds.clamp(0, 86400);
    final m = (secs ~/ 60).toString().padLeft(2, '0');
    final s = (secs % 60).toString().padLeft(2, '0');
    return '$m:$s';
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final c = widget.controller;
    final session = c.sessions.where((s) => s.windowId == widget.initialSession.windowId).firstOrNull ?? widget.initialSession;
    final readOnly = session.readOnly || c.viewingCached;
    final runningProcs = c.procs.where((p) => p.status == 'running').toList();
    final showLiveBar = !c.viewingCached && (c.activeBusy || runningProcs.isNotEmpty || session.processes > 0);
    final runningTool = c.activeBusy ? c.items.reversed.where((i) => i.isRunningTool).firstOrNull : null;
    final lastAssistantIndex = c.items.lastIndexWhere((i) => i.kind == 'assistant');

    return UiScaffold(
      padding: EdgeInsets.zero,
      dismissKeyboard: false,
      appBar: UiAppBar(
        titleWidget: GestureDetector(
          onTap: () => _openModelPicker(readOnly),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('~/${session.workspaceName}', style: context.text.titleMedium),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Flexible(
                    child: Text(
                      c.viewingCached
                          ? 'cached (read-only)'
                          : '${c.activeBusy ? 'live · running' : 'live · idle'}${c.activeModel.isNotEmpty ? ' · ${c.activeModel}' : ''}${c.activeAgent != null ? ' · @${c.activeAgent}' : ''}',
                      style: UiTypography.mono(
                        fontSize: 11.5,
                        color: c.activeBusy ? colors.info : colors.accent,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (!readOnly && !c.activeBusy)
                    Icon(Icons.expand_more_rounded, size: 16, color: colors.accent),
                ],
              ),
            ],
          ),
        ),
        actions: [
          if (!c.viewingCached) ...[
            UiIconButton(
              Icons.difference_outlined,
              tooltip: 'Changes & Diffs',
              badge: c.changedFiles.isEmpty ? null : c.changedFiles.length,
              onPressed: _openChanges,
            ),
            UiIconButton(
              Icons.terminal_rounded,
              tooltip: 'Terminals & Ports',
              badge: runningProcs.isNotEmpty
                  ? runningProcs.length
                  : (session.processes > 0 ? session.processes : null),
              onPressed: _openTerminals,
            ),
            if (!readOnly)
              UiIconButton(
                Icons.tune_rounded,
                tooltip: 'Controls, Agents & Skills',
                onPressed: () => _openControls(readOnly),
              ),
            if (c.activeBusy)
              UiIconButton(
                Icons.stop_circle_rounded,
                tooltip: 'Stop task',
                status: UiStatus.danger,
                onPressed: () {
                  HapticFeedback.mediumImpact();
                  c.cancelActive();
                },
              ),
            if (!readOnly)
              UiIconButton(
                Icons.add_box_outlined,
                tooltip: 'New chat tab',
                onPressed: c.newTab,
              ),
          ],
        ],
      ),
      body: Column(
        children: [
          if (c.activeTabs.length > 1)
            Container(
              width: double.infinity,
              padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
              decoration: BoxDecoration(
                color: colors.surface,
                border: Border(bottom: BorderSide(color: colors.border)),
              ),
              child: UiChoiceChips<String>(
                scrollable: true,
                size: UiSize.sm,
                options: [
                  for (final t in c.activeTabs) UiChoice(t.id, t.title),
                ],
                value: (c.activeTabId != null && c.activeTabId!.isNotEmpty)
                    ? c.activeTabId!
                    : (c.activeTabs.where((t) => t.active).firstOrNull?.id ?? c.activeTabs.first.id),
                onChanged: (id) => c.switchTab(id),
              ),
            ),
          if (showLiveBar)
            _LiveActivityStrip(
              busy: c.activeBusy,
              elapsed: _formatElapsed(c.busySince),
              activeTool: runningTool != null
                  ? '${runningTool.tool ?? 'tool'}${runningTool.detail?.isNotEmpty == true ? ' · ${runningTool.detail}' : ''}'
                  : session.activeTool,
              runningProcCount: runningProcs.isNotEmpty ? runningProcs.length : session.processes,
              runningProcPreview: runningProcs.firstOrNull?.command,
              onTapProcs: _openTerminals,
            ),
          Expanded(
            child: Stack(
              children: [
                c.items.isEmpty
                    ? const UiEmptyState(
                        title: 'Live desktop mirror ready',
                        message: 'Prompts typed on desktop or from here, streaming responses, and tool runs appear live.',
                        icon: Icons.chat_bubble_outline_rounded,
                      )
                    : ListView.builder(
                        controller: _scrollCtrl,
                        padding: const EdgeInsets.fromLTRB(UiSpace.md, UiSpace.md, UiSpace.md, UiSpace.xl),
                        itemCount: c.items.length,
                        itemBuilder: (_, i) => _ChatItemBubble(
                          item: c.items[i],
                          busy: c.activeBusy,
                          isStreaming: c.activeBusy && i == lastAssistantIndex,
                          onDocument: (path) => openMarkdown(context, c, path),
                          onTapTool: () => _openToolOutput(c.items[i]),
                          onTapFile: _openChanges,
                          onCopy: (txt, lbl) => _copyText(txt, lbl),
                          onStopSubagent: (tid) => c.stopSubagent(tid),
                        ),
                      ),
                if (!_atBottom && c.items.isNotEmpty)
                  Positioned(
                    right: UiSpace.md,
                    bottom: UiSpace.md,
                    child: Material(
                      color: Colors.transparent,
                      child: InkWell(
                        onTap: () => _jumpToBottom(),
                        borderRadius: UiRadius.all(999),
                        child: Container(
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                          decoration: BoxDecoration(
                            color: colors.surface,
                            borderRadius: UiRadius.all(999),
                            border: Border.all(color: c.activeBusy ? colors.info : colors.border),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              if (c.activeBusy) ...[
                                const UiSpinner(size: 11),
                                const UiGap(UiSpace.xs),
                              ],
                              Text(
                                c.activeBusy ? 'Jump to live' : 'Bottom',
                                style: UiTypography.mono(fontSize: 11.5, fontWeight: FontWeight.w600, color: colors.text),
                              ),
                              const UiGap(UiSpace.xxs),
                              Icon(Icons.arrow_downward_rounded, size: 14, color: colors.accent),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
          for (final a in c.pendingApprovals)
            _ApprovalBanner(
              card: a,
              readOnly: readOnly,
              onDecision: (d) {
                HapticFeedback.mediumImpact();
                c.approve(a.callId, d);
              },
            ),
          for (final q in c.pendingQuestions)
            _QuestionBanner(
              card: q,
              readOnly: readOnly,
              onAnswer: (ans, other) {
                HapticFeedback.lightImpact();
                c.answerQuestion(q.callId, ans, other: other);
              },
            ),
          if (!readOnly)
            Container(
              padding: const EdgeInsets.fromLTRB(UiSpace.md, UiSpace.sm, UiSpace.md, UiSpace.md),
              decoration: BoxDecoration(
                color: colors.surface,
                border: Border(top: BorderSide(color: colors.border)),
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (_attached.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.only(bottom: UiSpace.sm),
                      child: Wrap(
                        spacing: UiSpace.xs,
                        runSpacing: UiSpace.xs,
                        children: [
                          for (var i = 0; i < _attached.length; i++)
                            UiTag(
                              _attached[i].name,
                              icon: Icons.image_outlined,
                              status: UiStatus.info,
                              onRemove: () => setState(() => _attached.removeAt(i)),
                            ),
                        ],
                      ),
                    ),
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: [
                      UiIconButton(
                        Icons.add_photo_alternate_outlined,
                        tooltip: 'Attach image',
                        onPressed: _pickImage,
                      ),
                      const UiGap(UiSpace.xs),
                      Expanded(
                        child: UiTextField(
                          controller: _inputCtrl,
                          minLines: 1,
                          maxLines: 4,
                          hint: c.activeBusy ? 'Steer running agent…' : 'Ask or tell Cortex what to build…',
                          textInputAction: TextInputAction.send,
                          onSubmitted: (_) => _send(),
                        ),
                      ),
                      const UiGap(UiSpace.sm),
                      UiIconButton(
                        c.activeBusy ? Icons.send_time_extension_rounded : Icons.arrow_upward_rounded,
                        tooltip: 'Send',
                        variant: UiButtonVariant.primary,
                        circular: true,
                        onPressed: _send,
                      ),
                    ],
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

class _LiveActivityStrip extends StatelessWidget {
  const _LiveActivityStrip({
    required this.busy,
    required this.elapsed,
    required this.activeTool,
    required this.runningProcCount,
    required this.runningProcPreview,
    required this.onTapProcs,
  });

  final bool busy;
  final String elapsed;
  final String? activeTool;
  final int runningProcCount;
  final String? runningProcPreview;
  final VoidCallback onTapProcs;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final detail = activeTool?.isNotEmpty == true
        ? activeTool!
        : (runningProcPreview?.isNotEmpty == true
            ? runningProcPreview!
            : (busy ? 'Generating response on desktop…' : 'Background process active'));
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.xs + 2),
      decoration: BoxDecoration(
        color: colors.surface,
        border: Border(bottom: BorderSide(color: colors.border)),
      ),
      child: Row(
        children: [
          const UiSpinner(size: 13),
          const UiGap(UiSpace.sm),
          Expanded(
            child: Text(
              detail,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: UiTypography.mono(fontSize: 11.5, color: colors.info),
            ),
          ),
          if (elapsed.isNotEmpty) ...[
            const UiGap(UiSpace.sm),
            Text(elapsed, style: UiTypography.mono(fontSize: 11, color: colors.textMuted)),
          ],
          if (runningProcCount > 0) ...[
            const UiGap(UiSpace.sm),
            GestureDetector(
              onTap: onTapProcs,
              child: UiTag(
                '$runningProcCount cmd${runningProcCount == 1 ? '' : 's'}',
                icon: Icons.terminal_rounded,
                status: UiStatus.info,
              ),
            ),
          ],
        ],
      ),
    );
  }
}

class _ToolOutputSheet extends StatefulWidget {
  const _ToolOutputSheet({required this.controller, required this.id});
  final RelayController controller;
  final String id;

  @override
  State<_ToolOutputSheet> createState() => _ToolOutputSheetState();
}

class _ToolOutputSheetState extends State<_ToolOutputSheet> {
  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_refresh);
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
    final text = widget.controller.toolOutputs[widget.id];
    if (text == null) {
      return const Padding(
        padding: EdgeInsets.all(UiSpace.xl),
        child: Center(child: UiSpinner()),
      );
    }
    return SelectableText(
      text,
      style: UiTypography.mono(fontSize: 12, color: context.colors.text),
    );
  }
}

class _ChatItemBubble extends StatelessWidget {
  const _ChatItemBubble({
    required this.item,
    required this.busy,
    required this.isStreaming,
    required this.onTapTool,
    required this.onTapFile,
    required this.onDocument,
    required this.onCopy,
    required this.onStopSubagent,
  });
  final ChatItem item;
  final bool busy;
  final bool isStreaming;
  final VoidCallback onTapTool;
  final VoidCallback onTapFile;
  final ValueChanged<String> onDocument;
  final void Function(String text, String label) onCopy;
  final void Function(String taskId) onStopSubagent;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    if (item.kind == 'user') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs + 2),
        child: UiCard(
          variant: UiCardVariant.filled,
          padding: const EdgeInsets.fromLTRB(UiSpace.md, UiSpace.sm, UiSpace.sm, UiSpace.sm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Text('PROMPT', style: UiTypography.mono(fontSize: 10.5, fontWeight: FontWeight.w700, color: colors.accent)),
                  const Spacer(),
                  if (item.text.isNotEmpty)
                    InkWell(
                      onTap: () => onCopy(item.text, 'Prompt'),
                      borderRadius: UiRadius.all(6),
                      child: Padding(
                        padding: const EdgeInsets.all(4),
                        child: Icon(Icons.copy_rounded, size: 14, color: colors.textMuted),
                      ),
                    ),
                ],
              ),
              const UiGap(UiSpace.xxs),
              SelectableText(
                item.text,
                style: context.text.bodyMedium?.copyWith(color: colors.text, height: 1.45),
              ),
            ],
          ),
        ),
      );
    }
    if (item.kind == 'steer') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs),
        child: UiCard(
          padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.xs + 2),
          child: Row(
            children: [
              Icon(Icons.turn_right_rounded, size: 15, color: colors.info),
              const UiGap(UiSpace.xs),
              Expanded(
                child: Text(
                  'Steer: ${item.text}',
                  style: context.text.bodySmall?.copyWith(color: colors.text),
                ),
              ),
            ],
          ),
        ),
      );
    }
    if (item.kind == 'file') {
      final path = item.detail ?? '';
      if (path.isEmpty) return const SizedBox.shrink();
      final diffMeta = (item.added > 0 || item.removed > 0) ? '+${item.added}  -${item.removed}' : null;
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 3),
        child: UiCard(
          onTap: isMarkdown(path) ? () => onDocument(path) : onTapFile,
          padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
          radius: UiRadius.sm,
          child: Row(
            children: [
              Icon(
                isMarkdown(path) ? Icons.article_outlined : Icons.edit_document,
                size: 15,
                color: colors.accent,
              ),
              const UiGap(UiSpace.sm),
              Expanded(
                child: Text(
                  path,
                  style: UiTypography.mono(fontSize: 12, color: colors.text),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (diffMeta != null) ...[
                const UiGap(UiSpace.sm),
                Text(diffMeta, style: UiTypography.mono(fontSize: 11, color: colors.success)),
              ],
              const UiGap(UiSpace.xs),
              Icon(Icons.chevron_right_rounded, size: 15, color: colors.textSubtle),
            ],
          ),
        ),
      );
    }
    if (item.kind == 'assistant') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs + 2, horizontal: UiSpace.xxs),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Text(
                  'CORTEX',
                  style: UiTypography.mono(fontSize: 10.5, fontWeight: FontWeight.w700, color: colors.textMuted),
                ),
                if (isStreaming) ...[
                  const UiGap(UiSpace.sm),
                  const UiStatusPill('Streaming', status: UiStatus.info, pulse: true),
                ],
                const Spacer(),
                if (item.text.trim().isNotEmpty)
                  InkWell(
                    onTap: () => onCopy(item.text, 'Response'),
                    borderRadius: UiRadius.all(6),
                    child: Padding(
                      padding: const EdgeInsets.all(4),
                      child: Icon(Icons.copy_rounded, size: 14, color: colors.textMuted),
                    ),
                  ),
              ],
            ),
            const UiGap(UiSpace.xs),
            MarkdownBody(
              onTapLink: (_, href, _) {
                if (href != null && isMarkdown(href)) onDocument(href);
              },
              sizedImageBuilder: (_) => const Icon(Icons.image_not_supported_outlined),
              data: item.text,
              selectable: true,
              styleSheet: MarkdownStyleSheet.fromTheme(Theme.of(context)).copyWith(
                p: context.text.bodyMedium?.copyWith(color: colors.text, height: 1.55),
                code: UiTypography.mono(fontSize: 12.5, color: colors.accent),
                codeblockDecoration: BoxDecoration(
                  color: colors.surface,
                  borderRadius: UiRadius.all(UiRadius.sm),
                  border: Border.all(color: colors.border),
                ),
              ),
            ),
            for (final path in markdownMentions(item.text))
              Padding(
                padding: const EdgeInsets.only(top: UiSpace.xs),
                child: UiButton(
                  path,
                  icon: Icons.article_outlined,
                  variant: UiButtonVariant.secondary,
                  size: UiSize.sm,
                  onPressed: () => onDocument(path),
                ),
              ),
          ],
        ),
      );
    }
    if (item.kind == 'tool') {
      final running = busy && item.isRunningTool;
      final stopped = !busy && item.isRunningTool;
      final failed = item.ok == false;
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 3),
        child: UiCard(
          onTap: item.id != null ? onTapTool : null,
          selected: running,
          padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
          radius: UiRadius.sm,
          child: Row(
            children: [
              if (running)
                const UiSpinner(size: 13)
              else
                Icon(
                  stopped ? Icons.remove_rounded : (failed ? Icons.close_rounded : Icons.check_rounded),
                  size: 15,
                  color: stopped ? colors.textMuted : (failed ? colors.danger : colors.success),
                ),
              const UiGap(UiSpace.sm),
              Expanded(
                child: Text(
                  '${item.tool ?? 'tool'}${item.detail != null && item.detail!.isNotEmpty ? '  ${item.detail}' : ''}',
                  style: UiTypography.mono(
                    fontSize: 12,
                    color: running ? colors.text : colors.textMuted,
                  ),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (item.id != null)
                Icon(Icons.open_in_full_rounded, size: 13, color: colors.textSubtle),
            ],
          ),
        ),
      );
    }
    if (item.kind == 'summary') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs),
        child: UiCard(
          variant: UiCardVariant.filled,
          padding: const EdgeInsets.all(UiSpace.sm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Icon(
                    item.ok == false ? Icons.error_outline_rounded : Icons.task_alt_rounded,
                    size: 15,
                    color: item.ok == false ? colors.danger : colors.success,
                  ),
                  const UiGap(UiSpace.xs),
                  Expanded(
                    child: Text(
                      item.title ?? (item.ok == false ? 'Task ended with error' : 'Task completed'),
                      style: context.text.labelLarge?.copyWith(color: colors.text),
                    ),
                  ),
                ],
              ),
              if (item.stats.isNotEmpty) ...[
                const UiGap(UiSpace.xs),
                Wrap(
                  spacing: UiSpace.xs,
                  runSpacing: UiSpace.xs,
                  children: [for (final s in item.stats) UiTag(s, status: UiStatus.neutral)],
                ),
              ],
            ],
          ),
        ),
      );
    }
    if (item.kind == 'lane') {
      final running = item.status == 'running';
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs),
        child: UiCard(
          selected: running,
          padding: const EdgeInsets.all(UiSpace.md),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      'Subagent · ${item.agent ?? item.role ?? 'worker'}',
                      style: context.text.titleSmall?.copyWith(color: colors.text),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  UiStatusPill(
                    item.status ?? 'done',
                    status: running ? UiStatus.info : UiStatus.success,
                    pulse: running,
                  ),
                  if (running && item.taskId != null) ...[
                    const UiGap(UiSpace.xs),
                    UiIconButton(
                      Icons.stop_circle_outlined,
                      tooltip: 'Stop subagent',
                      size: UiSize.sm,
                      status: UiStatus.danger,
                      onPressed: () => onStopSubagent(item.taskId!),
                    ),
                  ],
                ],
              ),
              if (item.steps.isNotEmpty) ...[
                const UiGap(UiSpace.xs),
                for (final st in item.steps.take(4))
                  Text(
                    '  › $st',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: UiTypography.mono(fontSize: 11.5, color: colors.textMuted),
                  ),
              ],
            ],
          ),
        ),
      );
    }
    if (item.kind == 'error') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs),
        child: UiAlert(item.text, status: UiStatus.danger),
      );
    }
    final label = [item.title, item.text, item.detail].where((s) => s != null && s.isNotEmpty).join(' · ');
    if (label.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: UiSpace.xs),
      child: Text('// $label', style: UiTypography.mono(fontSize: 12, color: colors.textMuted)),
    );
  }
}

class _ApprovalBanner extends StatelessWidget {
  const _ApprovalBanner({required this.card, required this.readOnly, required this.onDecision});
  final ApprovalCard card;
  final bool readOnly;
  final void Function(String decision) onDecision;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return Padding(
      padding: const EdgeInsets.fromLTRB(UiSpace.md, UiSpace.xs, UiSpace.md, UiSpace.xs),
      child: UiCard(
        padding: const EdgeInsets.all(UiSpace.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                const UiStatusPill('Approval needed', status: UiStatus.warning, dot: true),
                const UiGap(UiSpace.sm),
                Expanded(
                  child: Text(
                    card.tool,
                    style: UiTypography.mono(fontWeight: FontWeight.w600, color: colors.text),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
            if (card.detail.isNotEmpty) ...[
              const UiGap(UiSpace.xs),
              Text(card.detail, style: UiTypography.mono(fontSize: 12, color: colors.textMuted)),
            ],
            if (card.preview.isNotEmpty) ...[
              const UiGap(UiSpace.sm),
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(UiSpace.sm),
                decoration: BoxDecoration(
                  color: colors.surface,
                  borderRadius: UiRadius.all(UiRadius.sm),
                  border: Border.all(color: colors.border),
                ),
                child: Text(
                  card.preview,
                  maxLines: 5,
                  overflow: TextOverflow.ellipsis,
                  style: UiTypography.mono(fontSize: 11.5, color: colors.text),
                ),
              ),
            ],
            if (!readOnly) ...[
              const UiGap(UiSpace.sm),
              Wrap(
                spacing: UiSpace.sm,
                runSpacing: UiSpace.xs,
                children: [
                  UiButton('Allow', size: UiSize.sm, onPressed: () => onDecision('allow')),
                  UiButton('Allow Session', size: UiSize.sm, variant: UiButtonVariant.secondary, onPressed: () => onDecision('allowSession')),
                  UiButton('Deny', size: UiSize.sm, variant: UiButtonVariant.danger, onPressed: () => onDecision('deny')),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _QuestionBanner extends StatefulWidget {
  const _QuestionBanner({required this.card, required this.readOnly, required this.onAnswer});
  final QuestionCard card;
  final bool readOnly;
  final void Function(List<List<String>> answers, List<String>? other) onAnswer;

  @override
  State<_QuestionBanner> createState() => _QuestionBannerState();
}

class _QuestionBannerState extends State<_QuestionBanner> {
  final _replyCtrl = TextEditingController();

  @override
  void dispose() {
    _replyCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final first = widget.card.questions.isNotEmpty ? widget.card.questions.first : null;
    if (first == null) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.fromLTRB(UiSpace.md, UiSpace.xs, UiSpace.md, UiSpace.xs),
      child: UiCard(
        padding: const EdgeInsets.all(UiSpace.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const UiStatusPill('Question', status: UiStatus.info, dot: true),
            const UiGap(UiSpace.xs),
            Text(first.question, style: context.text.titleSmall),
            if (!widget.readOnly && first.options.isNotEmpty) ...[
              const UiGap(UiSpace.sm),
              Wrap(
                spacing: UiSpace.sm,
                runSpacing: UiSpace.xs,
                children: [
                  for (final opt in first.options)
                    UiButton(
                      opt,
                      size: UiSize.sm,
                      variant: UiButtonVariant.outline,
                      onPressed: () => widget.onAnswer([[opt]], null),
                    ),
                ],
              ),
            ],
            if (!widget.readOnly) ...[
              const UiGap(UiSpace.sm),
              Row(
                children: [
                  Expanded(
                    child: UiTextField(
                      controller: _replyCtrl,
                      hint: 'Type a custom reply…',
                      size: UiSize.sm,
                    ),
                  ),
                  const UiGap(UiSpace.sm),
                  UiButton(
                    'Send',
                    size: UiSize.sm,
                    onPressed: () {
                      final txt = _replyCtrl.text.trim();
                      if (txt.isNotEmpty) widget.onAnswer([[]], [txt]);
                    },
                  ),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }
}
