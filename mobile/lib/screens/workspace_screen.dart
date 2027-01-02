import 'dart:convert';
import 'package:flutter/material.dart';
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

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_onUpdate);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onUpdate);
    widget.controller.unsubscribeWindow();
    _inputCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  void _onUpdate() {
    if (!mounted) return;
    setState(() {});
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_scrollCtrl.hasClients && _scrollCtrl.position.maxScrollExtent > 0) {
        _scrollCtrl.jumpTo(_scrollCtrl.position.maxScrollExtent);
      }
    });
  }

  void _send() {
    final text = _inputCtrl.text.trim();
    if (text.isEmpty && _attached.isEmpty) return;
    widget.controller.sendPrompt(text, images: List.of(_attached));
    _inputCtrl.clear();
    setState(() => _attached.clear());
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

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final c = widget.controller;
    final session = c.sessions.where((s) => s.windowId == widget.initialSession.windowId).firstOrNull ?? widget.initialSession;
    final readOnly = session.readOnly || c.viewingCached;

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
                          : '${c.activeBusy ? 'running' : 'idle'}${c.activeModel.isNotEmpty ? ' · ${c.activeModel}' : ''}${c.activeAgent != null ? ' · @${c.activeAgent}' : ''}',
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
                onPressed: c.cancelActive,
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
          Expanded(
            child: c.items.isEmpty
                ? const UiEmptyState(
                    title: 'Ready for your prompt',
                    message: 'Send a task or question to start working in this workspace.',
                    icon: Icons.chat_bubble_outline_rounded,
                  )
                : ListView.builder(
                    controller: _scrollCtrl,
                    padding: const EdgeInsets.all(UiSpace.md),
                    itemCount: c.items.length,
                    itemBuilder: (_, i) => _ChatItemBubble(
                      item: c.items[i],
                      onDocument: (path) => openMarkdown(context, c, path),
                      onTapTool: () => _openToolOutput(c.items[i]),
                      onStopSubagent: (tid) => c.stopSubagent(tid),
                    ),
                  ),
          ),
          for (final a in c.pendingApprovals)
            _ApprovalBanner(
              card: a,
              readOnly: readOnly,
              onDecision: (d) => c.approve(a.callId, d),
            ),
          for (final q in c.pendingQuestions)
            _QuestionBanner(
              card: q,
              readOnly: readOnly,
              onAnswer: (ans, other) => c.answerQuestion(q.callId, ans, other: other),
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
    required this.onTapTool,
    required this.onDocument,
    required this.onStopSubagent,
  });
  final ChatItem item;
  final VoidCallback onTapTool;
  final ValueChanged<String> onDocument;
  final void Function(String taskId) onStopSubagent;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    if (item.kind == 'user') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs),
        child: UiCard(
          variant: UiCardVariant.filled,
          padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(r'$ ', style: UiTypography.mono(fontWeight: FontWeight.w700, color: colors.accent)),
              Expanded(
                child: Text(item.text, style: context.text.bodyMedium?.copyWith(color: colors.text)),
              ),
            ],
          ),
        ),
      );
    }
    if (item.kind == 'file' && isMarkdown(item.detail ?? '')) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xxs),
        child: UiListTile(
          item.detail!,
          icon: Icons.article_outlined,
          chevron: true,
          onTap: () => onDocument(item.detail!),
        ),
      );
    }
    if (item.kind == 'assistant') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xs, horizontal: UiSpace.xxs),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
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
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 3),
        child: UiCard(
          onTap: item.id != null ? onTapTool : null,
          padding: const EdgeInsets.symmetric(horizontal: UiSpace.md, vertical: UiSpace.sm),
          radius: UiRadius.sm,
          child: Row(
            children: [
              Text(
                item.ok == false ? '✕' : '›',
                style: UiTypography.mono(
                  fontWeight: FontWeight.w700,
                  color: item.ok == false ? colors.danger : colors.accent,
                ),
              ),
              const UiGap(UiSpace.sm),
              Expanded(
                child: Text(
                  '${item.tool ?? 'tool'}${item.detail != null && item.detail!.isNotEmpty ? '  ${item.detail}' : ''}',
                  style: UiTypography.mono(fontSize: 12.5, color: colors.textMuted),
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
